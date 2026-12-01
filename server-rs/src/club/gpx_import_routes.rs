//! `POST /api/me/flights/import` — account-scoped GPX import into the pilot flight library.

use super::db::now_ms;
use super::db_gpx_import::{GpxImportError, GpxImportLease};
use super::gpx_parse::{
    gpx_content_hash, parse_gpx_document, GpxParseError, GPX_IMPORT_MAX_BYTES,
    GPX_IMPORT_MAX_POINTS,
};
use super::routes::{club_db, resolve_flight_owner_actor};
use super::{auth::parse_account_session_cookie, ClubDb};
use crate::{now_secs, AppState, LOGIN_WINDOW_SECS};
use axum::{
    body::Bytes,
    extract::{ConnectInfo, DefaultBodyLimit, State},
    http::{header, HeaderMap, StatusCode},
    response::IntoResponse,
    routing::post,
    Json, Router,
};
use serde_json::json;
use std::net::SocketAddr;
use uuid::Uuid;

pub const GPX_IMPORT_MAX_PER_ACCOUNT: usize = 60;
pub const GPX_IMPORT_MAX_PER_IP: usize = 120;
const HEADER_FLIGHT_UUID: &str = "x-flight-uuid";
const HEADER_CLUB_ID: &str = "x-club-id";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/me/flights/import", post(import_my_flight_gpx))
        .layer(DefaultBodyLimit::max(GPX_IMPORT_MAX_BYTES))
}

fn is_valid_uuid_v4(raw: &str) -> bool {
    matches!(
        Uuid::parse_str(raw),
        Ok(id) if id.get_version() == Some(uuid::Version::Random)
    )
}

fn exact_gpx_content_type(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct == "application/gpx+xml" || ct.starts_with("application/gpx+xml;"))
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
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    if !exact_gpx_content_type(&headers) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_gpx" })),
        )
            .into_response();
    }
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };

    let now = now_secs();
    let ip_key = addr.ip().to_string();
    if let Err(retry) = state.gpx_import_ip_throttle.check_up_to_window(
        &ip_key,
        now,
        GPX_IMPORT_MAX_PER_IP,
        LOGIN_WINDOW_SECS,
    ) {
        let (st, hdrs, body) = gpx_throttle429(retry);
        return (st, hdrs, body).into_response();
    }

    let cookie_csrf = !headers.contains_key(header::AUTHORIZATION);
    let (account_id, default_pilot_id) =
        match resolve_import_account(&state, db, &headers, cookie_csrf).await {
            Ok(v) => v,
            Err(r) => return r.into_response(),
        };

    if let Err(retry) = state.gpx_import_account_throttle.check_up_to_window(
        &account_id,
        now,
        GPX_IMPORT_MAX_PER_ACCOUNT,
        LOGIN_WINDOW_SECS,
    ) {
        let (st, hdrs, body) = gpx_throttle429(retry);
        return (st, hdrs, body).into_response();
    }

    let client_uuid = headers
        .get(HEADER_FLIGHT_UUID)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !is_valid_uuid_v4(client_uuid) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_gpx" })),
        )
            .into_response();
    }

    if body.len() > GPX_IMPORT_MAX_BYTES {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(json!({ "error": "too_large" })),
        )
            .into_response();
    }

    let content_hash = gpx_content_hash(&body);
    let parsed = match parse_gpx_document(&body) {
        Ok(p) => p,
        Err(GpxParseError::TooManyPoints) => {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                Json(json!({ "error": "too_large" })),
            )
                .into_response();
        }
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "invalid_gpx" })),
            )
                .into_response();
        }
    };
    if parsed.fixes.len() > GPX_IMPORT_MAX_POINTS {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(json!({ "error": "too_large" })),
        )
            .into_response();
    }

    let club_id_hdr = headers
        .get(HEADER_CLUB_ID)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let (pilot_id, club_id, aircraft_id) = if let Some(club_id) = club_id_hdr {
        let Some(row) = db.active_club_pilot_for_account(&account_id, club_id).await else {
            return (StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))).into_response();
        };
        let tail = parsed.track_name.as_deref().unwrap_or("IMPORT01");
        let aircraft_id = if let Some(ref aid) = parsed.aircraft_id {
            db.aircraft_id_in_club(club_id, aid).await.ok().flatten()
        } else {
            None
        };
        let aircraft_id = if let Some(aid) = aircraft_id {
            Some(aid)
        } else {
            match super::db::normalize_free_tail(tail) {
                Ok(norm) => db.aircraft_id_for_tail(club_id, &norm).await.ok().flatten(),
                Err(_) => None,
            }
        };
        let Some(aircraft_id) = aircraft_id else {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "invalid_gpx" })),
            )
                .into_response();
        };
        (row.id, Some(club_id.to_string()), Some(aircraft_id))
    } else {
        (default_pilot_id, None, None)
    };

    let import_now = now_ms();
    let mut lease = match db
        .claim_gpx_import_slot(&account_id, client_uuid, &content_hash, import_now)
        .await
    {
        Ok(l) => l,
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "db error" })),
            )
                .into_response();
        }
    };

    if matches!(lease, GpxImportLease::Busy) {
        if let Ok(Some(fid)) = db
            .wait_gpx_import_flight_id(&account_id, client_uuid, &content_hash)
            .await
        {
            return (
                StatusCode::OK,
                Json(json!({ "flightId": fid, "created": false })),
            )
                .into_response();
        }
        lease = match db
            .claim_gpx_import_slot(&account_id, client_uuid, &content_hash, import_now)
            .await
        {
            Ok(l) => l,
            Err(_) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": "db error" })),
                )
                    .into_response();
            }
        };
    }

    match lease {
        GpxImportLease::HashConflict => {
            return (
                StatusCode::CONFLICT,
                Json(json!({ "error": "uuid_conflict" })),
            )
                .into_response();
        }
        GpxImportLease::Retry { flight_id } => {
            return (
                StatusCode::OK,
                Json(json!({ "flightId": flight_id, "created": false })),
            )
                .into_response();
        }
        GpxImportLease::New => {}
        GpxImportLease::Busy => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "db error" })),
            )
                .into_response();
        }
    }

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

    let flight_id = if let (Some(club_id), Some(aircraft_id)) = (club_id, aircraft_id) {
        match db
            .insert_imported_flight_club(
                &pilot_id,
                &account_id,
                &device_id,
                &club_id,
                &aircraft_id,
                &parsed,
            )
            .await
        {
            Ok(fid) => fid,
            Err(GpxImportError::InvalidTail) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "invalid_gpx" })),
                )
                    .into_response();
            }
            Err(_) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": "db error" })),
                )
                    .into_response();
            }
        }
    } else {
        let tail = parsed.track_name.as_deref().unwrap_or("IMPORT01");
        match db
            .insert_imported_flight_personal(&pilot_id, &account_id, &device_id, tail, &parsed)
            .await
        {
            Ok(fid) => fid,
            Err(GpxImportError::InvalidTail) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "invalid_gpx" })),
                )
                    .into_response();
            }
            Err(_) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": "db error" })),
                )
                    .into_response();
            }
        }
    };

    if db
        .finish_gpx_import(&account_id, client_uuid, &flight_id)
        .await
        .is_err()
    {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response();
    }

    (
        StatusCode::CREATED,
        Json(json!({ "flightId": flight_id, "created": true })),
    )
        .into_response()
}
