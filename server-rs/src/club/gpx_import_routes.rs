//! `POST /api/me/flights/import` — account-scoped GPX import into the pilot flight library.

use super::db::{normalize_free_tail, now_ms};
use super::db_gpx_import::{GpxImportCommit, GpxImportError, GpxImportResult};
use super::gpx_parse::{
    gpx_content_hash, parse_gpx_document, GpxParseError, GPX_IMPORT_MAX_BYTES,
    GPX_IMPORT_MAX_POINTS,
};
use super::routes::{club_db, resolve_flight_owner_actor};
use super::{auth::parse_account_session_cookie, ClubDb};
use crate::{now_secs, AppState, ClientIp, LOGIN_WINDOW_SECS};
use axum::RequestExt;
use axum::{
    body::{to_bytes, Body, HttpBody},
    extract::{DefaultBodyLimit, State},
    http::{header, HeaderMap, Request, StatusCode},
    response::IntoResponse,
    routing::post,
    Json, Router,
};
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

pub const GPX_IMPORT_MAX_PER_ACCOUNT: usize = 60;
pub const GPX_IMPORT_MAX_PER_IP: usize = 120;

/// Process-wide imports reading or holding a GPX body at once.
///
/// Peak per import is roughly the 50 MiB body plus parsed fixes (about 35 to
/// 45 MiB for 500k points) while parsing; the handler drops the body as soon as
/// parsing succeeds. Two concurrent imports stay under about 200 MiB of import
/// data, within the 512 MiB container (see `gpx_parse` memory tests).
pub const GPX_IMPORT_MAX_INFLIGHT: usize = 2;

/// One in-flight import per account, so one client cannot occupy every slot.
pub const GPX_IMPORT_MAX_INFLIGHT_PER_ACCOUNT: usize = 1;

/// Seconds a client should wait before retrying a capacity rejection.
/// Slots free when the current import finishes, which is much shorter than the
/// rate-limit window.
pub const GPX_IMPORT_BUSY_RETRY_AFTER_SECS: u64 = 1;

struct GpxImportInflightInner {
    global: AtomicUsize,
    accounts: Mutex<HashMap<String, usize>>,
}

/// Non-blocking in-flight cap for `POST /api/me/flights/import`.
///
/// `try_acquire` returns immediately. It does not queue waiters, so a full
/// limit never holds the request body or the socket.
#[derive(Clone)]
pub(crate) struct GpxImportInflight {
    inner: Arc<GpxImportInflightInner>,
}

pub(crate) struct GpxImportPermit {
    inner: Arc<GpxImportInflightInner>,
    account_id: String,
}

impl Default for GpxImportInflight {
    fn default() -> Self {
        Self {
            inner: Arc::new(GpxImportInflightInner {
                global: AtomicUsize::new(0),
                accounts: Mutex::new(HashMap::new()),
            }),
        }
    }
}

fn release_account(accounts: &mut HashMap<String, usize>, account_id: &str) {
    let next = accounts
        .get(account_id)
        .copied()
        .unwrap_or(0)
        .saturating_sub(1);
    if next == 0 {
        accounts.remove(account_id);
    } else {
        accounts.insert(account_id.to_string(), next);
    }
}

/// Releases a global slot, and the account slot once one has been reserved,
/// unless disarmed after the permit takes ownership. Covers a panic between
/// the global increment and the permit being returned.
struct InflightRollback {
    inner: Arc<GpxImportInflightInner>,
    account_id: Option<String>,
    armed: bool,
}

impl Drop for InflightRollback {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        self.inner.global.fetch_sub(1, Ordering::SeqCst);
        let Some(account_id) = self.account_id.as_deref() else {
            return;
        };
        let mut accounts = self
            .inner
            .accounts
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        release_account(&mut accounts, account_id);
    }
}

impl GpxImportInflight {
    /// Admit one import for `account_id`, or return `None` if the global or
    /// per-account cap is already full.
    pub(crate) fn try_acquire(&self, account_id: &str) -> Option<GpxImportPermit> {
        loop {
            let current = self.inner.global.load(Ordering::SeqCst);
            if current >= GPX_IMPORT_MAX_INFLIGHT {
                return None;
            }
            if self
                .inner
                .global
                .compare_exchange(current, current + 1, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                break;
            }
        }

        let mut rollback = InflightRollback {
            inner: Arc::clone(&self.inner),
            account_id: None,
            armed: true,
        };
        let account_id = account_id.to_string();
        {
            let mut accounts = rollback
                .inner
                .accounts
                .lock()
                .unwrap_or_else(|err| err.into_inner());
            let count = accounts.get(&account_id).copied().unwrap_or(0);
            if count >= GPX_IMPORT_MAX_INFLIGHT_PER_ACCOUNT {
                return None;
            }
            accounts.insert(account_id.clone(), count + 1);
            rollback.account_id = Some(account_id);
        }

        let account_id = rollback.account_id.clone()?;
        let permit = GpxImportPermit {
            inner: Arc::clone(&rollback.inner),
            account_id,
        };
        rollback.armed = false;
        Some(permit)
    }

    #[cfg(test)]
    pub(crate) fn inflight(&self) -> usize {
        self.inner.global.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub(crate) fn account_entries(&self) -> usize {
        self.inner
            .accounts
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .len()
    }
}

impl Drop for GpxImportPermit {
    fn drop(&mut self) {
        self.inner.global.fetch_sub(1, Ordering::SeqCst);
        let mut accounts = self
            .inner
            .accounts
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        release_account(&mut accounts, &self.account_id);
    }
}

#[cfg(test)]
static GPX_IMPORT_MAX_PER_IP_TEST_OVERRIDE: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
pub(crate) fn set_gpx_import_max_per_ip_for_tests(max: usize) {
    GPX_IMPORT_MAX_PER_IP_TEST_OVERRIDE.store(max, Ordering::Relaxed);
}

fn gpx_import_max_per_ip() -> usize {
    #[cfg(test)]
    {
        let override_max = GPX_IMPORT_MAX_PER_IP_TEST_OVERRIDE.load(Ordering::Relaxed);
        if override_max != 0 {
            return override_max;
        }
    }
    GPX_IMPORT_MAX_PER_IP
}

const HEADER_FLIGHT_UUID: &str = "x-flight-uuid";
const HEADER_FLIGHT_TAIL: &str = "x-flight-tail";
const HEADER_CLUB_ID: &str = "x-club-id";
const UNAUTH_IP_KEY_PREFIX: &str = "unauth:";
const AUTH_IP_KEY_PREFIX: &str = "auth:";

pub(crate) fn normalize_client_uuid(raw: &str) -> Option<String> {
    let id = Uuid::parse_str(raw.trim()).ok()?;
    if id.get_version() != Some(uuid::Version::Random) {
        return None;
    }
    Some(id.to_string().to_ascii_lowercase())
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/me/flights/import", post(import_my_flight_gpx))
        // Same 50 MiB cap as `to_bytes` below. The handler applies this limit
        // only after auth, the flight uuid, and the rate limits; `disable()`
        // would leave the framework limit unbounded.
        .layer(DefaultBodyLimit::max(GPX_IMPORT_MAX_BYTES))
}

fn exact_gpx_content_type(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct == "application/gpx+xml" || ct.starts_with("application/gpx+xml;"))
}

fn too_large() -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::PAYLOAD_TOO_LARGE,
        Json(json!({ "error": "too_large" })),
    )
}

/// `Content-Length` above [`GPX_IMPORT_MAX_BYTES`], including a digit string that does not fit in `u64`.
fn content_length_over_cap(headers: &HeaderMap) -> bool {
    headers.get_all(header::CONTENT_LENGTH).iter().any(|value| {
        let Ok(text) = value.to_str() else {
            return false;
        };
        let text = text.trim();
        if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        match text.parse::<u64>() {
            Ok(len) => len > GPX_IMPORT_MAX_BYTES as u64,
            Err(_) => true,
        }
    })
}

fn known_body_over_cap(body: &Body) -> bool {
    body.size_hint()
        .exact()
        .is_some_and(|n| n > GPX_IMPORT_MAX_BYTES as u64)
}

async fn resolve_import_account(
    state: &AppState,
    db: &ClubDb,
    headers: &HeaderMap,
    cookie_csrf: bool,
) -> Result<(String, String), (StatusCode, Json<serde_json::Value>)> {
    let now = now_ms();
    if headers.contains_key(header::AUTHORIZATION) {
        let pilot_id = resolve_flight_owner_actor(state, db, headers, None, false).await?;
        let ident = db.pilot_identity(&pilot_id).await.ok_or((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        ))?;
        let account_id = ident.account_id.ok_or((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        ))?;
        return Ok((account_id, pilot_id));
    }

    if cookie_csrf {
        if let Err(status) = super::csrf::cookie_post_allowed(headers) {
            return Err((status, Json(json!({ "error": "csrf" }))));
        }
    }

    let Some(sess) = parse_account_session_cookie(headers) else {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        ));
    };
    let Some((acct, _mem)) = db.account_from_session(&sess, now).await else {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        ));
    };
    let pilot_id = if let Some(pid) = db.personal_pilot_id_for_account(&acct.id).await {
        pid
    } else {
        db.ensure_personal_pilot(&acct.id, now).await.map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "db error" })),
            )
        })?
    };
    Ok((acct.id, pilot_id))
}

fn import_busy() -> (StatusCode, HeaderMap, Json<serde_json::Value>) {
    let mut hdrs = HeaderMap::new();
    hdrs.insert(
        header::RETRY_AFTER,
        GPX_IMPORT_BUSY_RETRY_AFTER_SECS
            .to_string()
            .parse()
            .unwrap(),
    );
    // 503, not 429. This API uses 429 only for the time-window rate limit
    // (`rate_limited`). A full in-flight cap is temporary capacity, same class
    // as the existing 503 responses, and clients should retry after the short
    // `Retry-After` rather than backing off for the rate-limit window.
    (
        StatusCode::SERVICE_UNAVAILABLE,
        hdrs,
        Json(json!({ "error": "busy" })),
    )
}

fn gpx_throttle429(retry_after: u64) -> (StatusCode, HeaderMap, Json<serde_json::Value>) {
    let mut hdrs = HeaderMap::new();
    hdrs.insert(
        header::RETRY_AFTER,
        retry_after.to_string().parse().unwrap(),
    );
    (
        StatusCode::TOO_MANY_REQUESTS,
        hdrs,
        Json(json!({ "error": "rate_limited" })),
    )
}

async fn import_my_flight_gpx(
    State(state): State<AppState>,
    client_ip: ClientIp,
    request: Request<Body>,
) -> impl IntoResponse {
    // Header checks and throttles run before any body poll. `Content-Length` and a
    // known exact size are rejected here; chunked bodies are capped while streaming.
    let headers = request.headers().clone();
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };

    let now = now_secs();
    let cookie_csrf = !headers.contains_key(header::AUTHORIZATION);
    let (account_id, default_pilot_id) =
        match resolve_import_account(&state, db, &headers, cookie_csrf).await {
            Ok(v) => v,
            Err(r) => {
                let unauth_key = format!("{UNAUTH_IP_KEY_PREFIX}{}", client_ip.0);
                if let Err(retry) = state.gpx_import_ip_throttle.check_up_to_window(
                    &unauth_key,
                    now,
                    gpx_import_max_per_ip(),
                    LOGIN_WINDOW_SECS,
                ) {
                    let (st, hdrs, body) = gpx_throttle429(retry);
                    return (st, hdrs, body).into_response();
                }
                return r.into_response();
            }
        };

    let client_uuid = headers
        .get(HEADER_FLIGHT_UUID)
        .and_then(|v| v.to_str().ok())
        .and_then(normalize_client_uuid)
        .unwrap_or_default();
    if client_uuid.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_gpx" })),
        )
            .into_response();
    }

    if !exact_gpx_content_type(&headers) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_gpx" })),
        )
            .into_response();
    }

    let auth_ip_key = format!("{AUTH_IP_KEY_PREFIX}{}", client_ip.0);
    if let Err(retry) = state.gpx_import_ip_throttle.check_up_to_window(
        &auth_ip_key,
        now,
        gpx_import_max_per_ip(),
        LOGIN_WINDOW_SECS,
    ) {
        let (st, hdrs, body) = gpx_throttle429(retry);
        return (st, hdrs, body).into_response();
    }

    if let Err(retry) = state.gpx_import_account_throttle.check_up_to_window(
        &account_id,
        now,
        GPX_IMPORT_MAX_PER_ACCOUNT,
        LOGIN_WINDOW_SECS,
    ) {
        let (st, hdrs, body) = gpx_throttle429(retry);
        return (st, hdrs, body).into_response();
    }

    if content_length_over_cap(&headers) || known_body_over_cap(request.body()) {
        return too_large().into_response();
    }

    // After auth, the flight uuid, content type, rate limits, and the
    // Content-Length gate. `try_acquire` does not wait, and the permit drops
    // on every return below, including parse errors and a client disconnect.
    let Some(_permit) = state.gpx_import_inflight.try_acquire(&account_id) else {
        return import_busy().into_response();
    };

    // `DefaultBodyLimit::max(GPX_IMPORT_MAX_BYTES)` on this route. `to_bytes`
    // applies the same cap again so a chunked body with no `Content-Length`
    // still stops at 50 MiB.
    let body = request.into_limited_body();
    let body = match to_bytes(body, GPX_IMPORT_MAX_BYTES).await {
        Ok(b) => b,
        Err(_) => return too_large().into_response(),
    };

    let content_hash = gpx_content_hash(&body);
    let parsed = match parse_gpx_document(&body) {
        Ok(p) => p,
        Err(GpxParseError::TooManyPoints) => return too_large().into_response(),
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "invalid_gpx" })),
            )
                .into_response();
        }
    };
    drop(body);
    if parsed.fixes.len() > GPX_IMPORT_MAX_POINTS {
        return too_large().into_response();
    }

    let club_id_hdr = headers
        .get(HEADER_CLUB_ID)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let explicit_tail = match headers.get(HEADER_FLIGHT_TAIL) {
        Some(value) => match value.to_str() {
            Ok(raw) => {
                let t = raw.trim();
                if t.is_empty() {
                    None
                } else {
                    Some(t.to_string())
                }
            }
            Err(_) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "invalid_tail" })),
                )
                    .into_response();
            }
        },
        None => parsed.fv_aircraft_id.clone(),
    };

    let validated_tail = match explicit_tail.as_deref() {
        Some(raw) => match normalize_free_tail(raw) {
            Ok(norm) => Some(norm),
            Err(_) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "invalid_tail" })),
                )
                    .into_response();
            }
        },
        None => None,
    };

    let library_title = parsed.track_name.as_deref();

    let (pilot_id, club_id, aircraft_id, personal_tail) = if let Some(club_id) = club_id_hdr {
        let Some(row) = db.active_club_pilot_for_account(&account_id, club_id).await else {
            return (StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))).into_response();
        };
        let aircraft_id = if let Some(ref hint) = explicit_tail {
            if let Ok(Some(aid)) = db.aircraft_id_in_club(club_id, hint).await {
                Some(aid)
            } else if let Some(ref norm) = validated_tail {
                db.aircraft_id_for_tail(club_id, norm).await.ok().flatten()
            } else {
                None
            }
        } else {
            None
        };
        let Some(aircraft_id) = aircraft_id else {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "invalid_gpx" })),
            )
                .into_response();
        };
        (row.id, Some(club_id.to_string()), Some(aircraft_id), None)
    } else {
        (default_pilot_id, None, None, validated_tail)
    };

    let device_id = match db.ensure_gpx_import_device(&pilot_id).await {
        Ok(d) => d,
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "db error" })),
            )
                .into_response();
        }
    };

    let import_now = now_ms();
    let commit = GpxImportCommit {
        account_id: &account_id,
        client_uuid: &client_uuid,
        content_hash: &content_hash,
        pilot_id: &pilot_id,
        device_id: &device_id,
        parsed: &parsed,
        club_id: club_id.as_deref(),
        aircraft_id: aircraft_id.as_deref(),
        personal_tail: personal_tail.as_deref(),
        library_title,
        now_ms: import_now,
    };

    let mut attempts = 0usize;
    loop {
        match db.import_gpx_flight_atomic(&commit).await {
            Ok(GpxImportResult::Created {
                flight_id,
                duplicates_dropped,
            }) => {
                return (
                    StatusCode::CREATED,
                    Json(json!({
                        "flightId": flight_id,
                        "created": true,
                        "duplicatesDropped": duplicates_dropped,
                    })),
                )
                    .into_response();
            }
            Ok(GpxImportResult::Retry { flight_id }) => {
                return (
                    StatusCode::OK,
                    Json(json!({ "flightId": flight_id, "created": false })),
                )
                    .into_response();
            }
            Ok(GpxImportResult::HashConflict) => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({ "error": "uuid_conflict" })),
                )
                    .into_response();
            }
            Err(GpxImportError::Busy) => {
                attempts += 1;
                if attempts > 40 {
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({ "error": "db error" })),
                    )
                        .into_response();
                }
                if let Ok(Some(fid)) = db
                    .wait_gpx_import_flight_id(&account_id, &client_uuid, &content_hash)
                    .await
                {
                    return (
                        StatusCode::OK,
                        Json(json!({ "flightId": fid, "created": false })),
                    )
                        .into_response();
                }
                continue;
            }
            Err(GpxImportError::InvalidTail) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "invalid_tail" })),
                )
                    .into_response();
            }
            Err(GpxImportError::Db(_)) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": "db error" })),
                )
                    .into_response();
            }
        }
    }
}
