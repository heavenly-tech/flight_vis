//! Pilot distress alerts: POST /api/me/distress and club ops acknowledge/resolve.

use super::auth;
use super::csrf::{cookie_post_allowed, exact_json_content_type};
use super::db::now_ms;
use super::db_distress_pg::{
    DistressStoreError, DistressUpsertInput, DISTRESS_MESSAGE_MAX, DISTRESS_RAISE_MAX_TRACK,
    DISTRESS_UPDATE_MAX_TRACK,
};
use super::db_push_pg::PushInsertError;
use super::distress_text::{
    parse_aircraft_registration, parse_aircraft_type_code, parse_app_version,
    parse_ops_contact_email, parse_push_payload_type, parse_resolve_note, strip_crlf_strict,
};
use super::emergency_numbers::{
    distress_backup_disclaimer_es, emergency_numbers_to_json, parse_emergency_numbers_json,
    EmergencyNumber,
};
use super::routes::{bearer_token, club_db, resolve_flight_owner_actor, viewer};
use super::ClubDb;
use crate::club::visibility::Viewer;
use crate::{AppState, ClientIp};
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;

const DISTRESS_RATE_BURST: usize = 20;
const DISTRESS_RATE_WINDOW_SECS: u64 = 1;
const DISTRESS_RAISE_ACCOUNT_BURST: usize = 5;
const DISTRESS_RAISE_ACCOUNT_WINDOW_SECS: u64 = 3600;
const DISTRESS_NOTIFY_BURST: usize = 8;
const DISTRESS_NOTIFY_WINDOW_SECS: u64 = 3600;

fn distress_notify_allowed(state: &AppState, account_id: &str, kind: &str) -> bool {
    let key = format!("distress-notify-{kind}:{account_id}");
    state
        .distress_throttle
        .check_up_to_window(
            &key,
            crate::now_secs(),
            DISTRESS_NOTIFY_BURST,
            DISTRESS_NOTIFY_WINDOW_SECS,
        )
        .is_ok()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DistressFixBody {
    t: i64,
    lat: f64,
    lon: f64,
    #[serde(rename = "altM")]
    alt_m: Option<f64>,
    #[serde(rename = "speedKt")]
    speed_kt: Option<f64>,
    #[serde(rename = "courseDeg")]
    course_deg: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DistressAircraftBody {
    registration: Option<String>,
    #[serde(rename = "type")]
    type_code: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DistressBody {
    action: String,
    alert_uuid: String,
    #[serde(default)]
    club_id: Option<String>,
    #[serde(default)]
    flight_id: Option<String>,
    #[serde(default)]
    aircraft: Option<DistressAircraftBody>,
    fix: DistressFixBody,
    #[serde(default)]
    track: Vec<[serde_json::Value; 4]>,
    #[serde(default)]
    battery_pct: Option<i16>,
    #[serde(default)]
    app_version: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

fn normalize_uuid(raw: &str) -> Option<String> {
    let t = raw.trim().to_ascii_lowercase();
    if t.len() != 36 {
        return None;
    }
    let Ok(id) = uuid::Uuid::parse_str(&t) else {
        return None;
    };
    Some(id.hyphenated().to_string())
}

fn finite_coords(lat: f64, lon: f64) -> bool {
    lat.is_finite()
        && lon.is_finite()
        && (-90.0..=90.0).contains(&lat)
        && (-180.0..=180.0).contains(&lon)
}

#[allow(clippy::type_complexity)]
fn parse_track(
    raw: &[[serde_json::Value; 4]],
    max_pts: usize,
) -> Result<Vec<(i64, f64, f64, Option<f64>)>, ()> {
    if raw.len() > max_pts {
        return Err(());
    }
    let mut out = Vec::with_capacity(raw.len());
    for row in raw {
        let t_ms = row[0].as_i64().ok_or(())?;
        let lat = row[1].as_f64().filter(|v| v.is_finite()).ok_or(())?;
        let lon = row[2].as_f64().filter(|v| v.is_finite()).ok_or(())?;
        let alt = row[3].as_f64().filter(|v| v.is_finite());
        if !finite_coords(lat, lon) {
            return Err(());
        }
        out.push((t_ms, lat, lon, alt));
    }
    Ok(out)
}

#[allow(clippy::result_large_err)]
async fn resolve_account_id(
    state: &AppState,
    db: &ClubDb,
    headers: &HeaderMap,
) -> Result<String, Response> {
    let now = now_ms();
    if headers.contains_key(header::AUTHORIZATION) {
        let pid = resolve_flight_owner_actor(state, db, headers, None, false)
            .await
            .map_err(|(s, j)| (s, j).into_response())?;
        let Some(ident) = db.pilot_identity(&pid).await else {
            return Err(unauthorized());
        };
        let Some(aid) = ident.account_id else {
            return Err(unauthorized());
        };
        return Ok(aid);
    }
    if let Err(status) = cookie_post_allowed(headers) {
        return Err((status, Json(json!({ "error": "forbidden" }))).into_response());
    }
    let Some(sess) = auth::parse_account_session_cookie(headers) else {
        let v = viewer(state, headers).await;
        if let Viewer::Pilot { id, .. } = v {
            let ident = db.pilot_identity(&id).await;
            if let Some(i) = ident {
                if let Some(aid) = i.account_id {
                    return Ok(aid);
                }
            }
        }
        return Err(unauthorized());
    };
    let Some((acct, _)) = db.account_from_session(&sess, now).await else {
        return Err(unauthorized());
    };
    Ok(acct.id)
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": "forbidden" })),
    )
        .into_response()
}

fn emergency_response(nums: &[EmergencyNumber]) -> serde_json::Value {
    json!({
        "emergencyNumbers": emergency_numbers_to_json(nums),
        "backupDisclaimer": distress_backup_disclaimer_es(nums),
    })
}

/// True when the club has ops email contacts and/or Web Push subscribers for ops fan-out.
async fn club_distress_has_recipients(
    db: &ClubDb,
    club_id: &str,
    push: Option<&super::web_push::WebPushService>,
) -> bool {
    if !db.club_ops_contact_emails(club_id).await.is_empty() {
        return true;
    }
    push.is_some() && !db.push_subscriptions_for_club_ops(club_id).await.is_empty()
}

/// New `raise` actions must target a club with configured delivery paths (H-11).
async fn reject_new_raise_without_delivery(
    db: &ClubDb,
    state: &AppState,
    account_id: &str,
    alert_uuid: &str,
    club_id: &Option<String>,
) -> Option<Response> {
    if db
        .distress_by_uuid_for_account(account_id, alert_uuid)
        .await
        .is_some()
    {
        return None;
    }
    let Some(cid) = club_id.as_deref() else {
        return Some(
            (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "raise_no_club" })),
            )
                .into_response(),
        );
    };
    if !club_distress_has_recipients(db, cid, state.web_push.as_ref()).await {
        return Some(
            (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "raise_no_recipients" })),
            )
                .into_response(),
        );
    }
    None
}

fn distress_raise_hourly_limit(
    state: &AppState,
    account_id: &str,
    now_secs: u64,
) -> Option<Response> {
    if let Err(retry) = state.distress_throttle.check_up_to_window(
        &format!("distress-raise:{account_id}"),
        now_secs,
        DISTRESS_RAISE_ACCOUNT_BURST,
        DISTRESS_RAISE_ACCOUNT_WINDOW_SECS,
    ) {
        return Some(
            (
                StatusCode::TOO_MANY_REQUESTS,
                [(header::RETRY_AFTER, retry.to_string())],
                Json(json!({ "error": "rate_limited" })),
            )
                .into_response(),
        );
    }
    None
}

fn finish_raise_rejection(
    state: &AppState,
    account_id: &str,
    now_secs: u64,
    response: Response,
) -> Response {
    if let Some(rl) = distress_raise_hourly_limit(state, account_id, now_secs) {
        return rl;
    }
    response
}

async fn emergency_extras_for_validated_club(
    db: &ClubDb,
    club_id: Option<&str>,
) -> serde_json::Value {
    let nums = match club_id {
        Some(c) => db.club_emergency_numbers(c).await,
        None => super::emergency_numbers::default_emergency_numbers(),
    };
    emergency_response(&nums)
}

async fn emergency_extras_for_stored_alert(
    db: &ClubDb,
    account_id: &str,
    alert_uuid: &str,
) -> serde_json::Value {
    let club_id = db
        .distress_by_uuid_for_account(account_id, alert_uuid)
        .await
        .and_then(|r| r.club_id);
    emergency_extras_for_validated_club(db, club_id.as_deref()).await
}

async fn post_me_distress(
    State(state): State<AppState>,
    headers: HeaderMap,
    client_ip: ClientIp,
    body: Bytes,
) -> impl IntoResponse {
    if body.len() > 256 * 1024 {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(json!({ "error": "too_large" })),
        )
            .into_response();
    }
    if let Err(status) = exact_json_content_type(&headers) {
        return (status, Json(json!({ "error": "invalid" }))).into_response();
    }
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "forbidden" })),
        )
            .into_response();
    };

    let account_id = match resolve_account_id(&state, db, &headers).await {
        Ok(a) => a,
        Err(r) => return r,
    };

    let now_secs = crate::now_secs();
    let rate_key = format!("distress:{account_id}");
    if let Err(retry) = state.distress_throttle.check_up_to_window(
        &rate_key,
        now_secs,
        DISTRESS_RATE_BURST,
        DISTRESS_RATE_WINDOW_SECS,
    ) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, retry.to_string())],
            Json(json!({ "error": "rate_limited" })),
        )
            .into_response();
    } else if bearer_token(&headers).is_none() {
        let ip_key = format!("distress-ip:{}", client_ip.0);
        if let Err(retry) = state.distress_throttle.check_up_to_window(
            &ip_key,
            now_secs,
            DISTRESS_RATE_BURST,
            DISTRESS_RATE_WINDOW_SECS,
        ) {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                [(header::RETRY_AFTER, retry.to_string())],
                Json(json!({ "error": "rate_limited" })),
            )
                .into_response();
        }
    }

    let parsed: DistressBody = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid" }))).into_response();
        }
    };

    let action = parsed.action.trim().to_ascii_lowercase();
    if !matches!(action.as_str(), "raise" | "update" | "cancel") {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid" }))).into_response();
    }

    let Some(alert_uuid) = normalize_uuid(&parsed.alert_uuid) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid" }))).into_response();
    };

    if !finite_coords(parsed.fix.lat, parsed.fix.lon) {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid" }))).into_response();
    }

    if let Some(msg) = parsed.message.as_deref() {
        if msg.chars().count() > DISTRESS_MESSAGE_MAX {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid" }))).into_response();
        }
    }

    if let Some(b) = parsed.battery_pct {
        if !(0..=100).contains(&b) {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid" }))).into_response();
        }
    }

    if action == "cancel" {
        let emerg_extra = emergency_extras_for_stored_alert(db, &account_id, &alert_uuid).await;
        return match db.distress_cancel(&account_id, &alert_uuid).await {
            Ok(change) => {
                if change.transitioned && distress_notify_allowed(&state, &account_id, "cancel") {
                    let _ = notify_distress_cancel(&state, db, &change.id, "cancelled").await;
                }
                let alert_id = change.id;
                let status = change.status;
                (
                    StatusCode::OK,
                    Json(
                        json!({
                            "alertId": alert_id,
                            "status": status,
                            "created": false,
                        })
                        .as_object()
                        .unwrap()
                        .clone()
                        .into_iter()
                        .chain(emerg_extra.as_object().unwrap().clone())
                        .fold(json!({}), |mut acc, (k, v)| {
                            acc[k] = v;
                            acc
                        }),
                    ),
                )
                    .into_response()
            }
            Err(DistressStoreError::NotFound) => {
                (StatusCode::NOT_FOUND, Json(json!({ "error": "not_found" }))).into_response()
            }
            Err(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "invalid" })),
            )
                .into_response(),
        };
    }

    let max_track = if action == "raise" {
        DISTRESS_RAISE_MAX_TRACK
    } else {
        DISTRESS_UPDATE_MAX_TRACK
    };
    let track = match parse_track(&parsed.track, max_track) {
        Ok(t) => t,
        Err(()) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid" }))).into_response();
        }
    };

    let aircraft_registration = match parsed
        .aircraft
        .as_ref()
        .and_then(|a| a.registration.as_deref())
    {
        None => None,
        Some(r) if r.trim().is_empty() => None,
        Some(r) => match parse_aircraft_registration(Some(r)) {
            Some(v) => Some(v),
            None => {
                return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid" })))
                    .into_response();
            }
        },
    };
    let aircraft_type = match parsed
        .aircraft
        .as_ref()
        .and_then(|a| a.type_code.as_deref())
    {
        None => None,
        Some(t) if t.trim().is_empty() => None,
        Some(t) => match parse_aircraft_type_code(Some(t)) {
            Some(v) => Some(v),
            None => {
                return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid" })))
                    .into_response();
            }
        },
    };
    let app_version = match parsed.app_version.as_deref() {
        None | Some("") => "unknown".to_string(),
        Some(v) => match parse_app_version(Some(v)) {
            Some(av) => av,
            None => {
                return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid" })))
                    .into_response();
            }
        },
    };

    let club_id = if let Some(ref cid) = parsed.club_id {
        let c = cid.trim();
        if c.is_empty() {
            None
        } else if db.account_has_active_club_membership(&account_id, c).await {
            Some(c.to_string())
        } else if action == "raise" {
            return finish_raise_rejection(
                &state,
                &account_id,
                now_secs,
                (
                    StatusCode::FORBIDDEN,
                    Json(json!({ "error": "raise_no_membership" })),
                )
                    .into_response(),
            );
        } else {
            return (StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))).into_response();
        }
    } else {
        None
    };

    let emerg_extra = if action == "raise" {
        emergency_extras_for_validated_club(db, club_id.as_deref()).await
    } else {
        emergency_extras_for_stored_alert(db, &account_id, &alert_uuid).await
    };

    if action == "raise" {
        if let Some(resp) =
            reject_new_raise_without_delivery(db, &state, &account_id, &alert_uuid, &club_id).await
        {
            return finish_raise_rejection(&state, &account_id, now_secs, resp);
        }
        if let Some(rl) = distress_raise_hourly_limit(&state, &account_id, now_secs) {
            return rl;
        }
    }

    let input = DistressUpsertInput {
        account_id: account_id.clone(),
        club_id: club_id.clone(),
        alert_uuid: alert_uuid.clone(),
        flight_id: parsed.flight_id.clone(),
        aircraft_registration,
        aircraft_type,
        last_t_ms: parsed.fix.t,
        last_lat: parsed.fix.lat,
        last_lon: parsed.fix.lon,
        last_alt_m: parsed.fix.alt_m,
        last_speed_kt: parsed.fix.speed_kt,
        last_course_deg: parsed.fix.course_deg,
        battery_pct: parsed.battery_pct,
        app_version,
        message: parsed.message.clone(),
        track,
    };

    if action == "raise" {
        match db.distress_raise(&input).await {
            Ok((alert_id, created)) => {
                if created && distress_notify_allowed(&state, &account_id, "raise") {
                    let _ = notify_distress_raise(&state, db, &alert_id).await;
                }
                let status = StatusCode::from_u16(if created { 201 } else { 200 }).unwrap();
                let mut resp = json!({
                    "alertId": alert_id,
                    "status": "active",
                    "created": created,
                });
                if let Some(obj) = resp.as_object_mut() {
                    if let Some(em) = emerg_extra.as_object() {
                        for (k, v) in em {
                            obj.insert(k.clone(), v.clone());
                        }
                    }
                }
                (status, Json(resp)).into_response()
            }
            Err(DistressStoreError::UuidConflict) => (
                StatusCode::CONFLICT,
                Json(json!({ "error": "uuid_conflict" })),
            )
                .into_response(),
            Err(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "invalid" })),
            )
                .into_response(),
        }
    } else {
        match db.distress_update(&input).await {
            Ok((alert_id, status)) => {
                let mut resp = json!({
                    "alertId": alert_id,
                    "status": status,
                    "created": false,
                });
                if let Some(obj) = resp.as_object_mut() {
                    if let Some(em) = emerg_extra.as_object() {
                        for (k, v) in em {
                            obj.insert(k.clone(), v.clone());
                        }
                    }
                }
                (StatusCode::OK, Json(resp)).into_response()
            }
            Err(DistressStoreError::NotFound) => {
                (StatusCode::NOT_FOUND, Json(json!({ "error": "not_found" }))).into_response()
            }
            Err(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "invalid" })),
            )
                .into_response(),
        }
    }
}

#[derive(Deserialize)]
struct ResolveBody {
    #[serde(default)]
    note: Option<String>,
}

async fn require_ops_pilot(
    state: &AppState,
    db: &ClubDb,
    headers: &HeaderMap,
) -> Result<(String, String), (StatusCode, Json<serde_json::Value>)> {
    let v = viewer(state, headers).await;
    let Viewer::Pilot { id, .. } = v else {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "forbidden" })),
        ));
    };
    let Some(club_id) = db.pilot_club_id_opt(&id).await.ok().flatten() else {
        return Err((StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))));
    };
    if db
        .require_club_checkin_approver(&id, &club_id)
        .await
        .is_err()
    {
        return Err((StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))));
    }
    Ok((club_id, id))
}

async fn post_distress_acknowledge(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(alert_id): Path<String>,
) -> impl IntoResponse {
    if let Err(status) = cookie_post_allowed(&headers) {
        return (status, Json(json!({ "error": "csrf" }))).into_response();
    }
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "forbidden" })),
        )
            .into_response();
    };
    let (cid, pilot_id) = match require_ops_pilot(&state, db, &headers).await {
        Ok(v) => v,
        Err(e) => return (e.0, e.1).into_response(),
    };
    let Some(alert) = db.distress_alert_by_id(&alert_id).await else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "not_found" }))).into_response();
    };
    if alert.club_id.as_deref() != Some(cid.as_str()) {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))).into_response();
    }
    match db.distress_acknowledge(&alert_id, &pilot_id).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "invalid" })),
        )
            .into_response(),
    }
}

async fn post_distress_resolve(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(alert_id): Path<String>,
    body: Bytes,
) -> impl IntoResponse {
    if let Err(status) = cookie_post_allowed(&headers) {
        return (status, Json(json!({ "error": "csrf" }))).into_response();
    }
    if let Err(status) = exact_json_content_type(&headers) {
        return (status, Json(json!({ "error": "invalid" }))).into_response();
    }
    let note: Option<String> = match serde_json::from_slice::<ResolveBody>(&body) {
        Ok(b) => match parse_resolve_note(b.note.as_deref()) {
            Ok(n) => n,
            Err(()) => {
                return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid" })))
                    .into_response();
            }
        },
        Err(_) => None,
    };
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "forbidden" })),
        )
            .into_response();
    };
    let (cid, pilot_id) = match require_ops_pilot(&state, db, &headers).await {
        Ok(v) => v,
        Err(e) => return (e.0, e.1).into_response(),
    };
    let Some(alert) = db.distress_alert_by_id(&alert_id).await else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "not_found" }))).into_response();
    };
    if alert.club_id.as_deref() != Some(cid.as_str()) {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))).into_response();
    }
    let account_id = db
        .pilot_identity(&pilot_id)
        .await
        .and_then(|i| i.account_id)
        .unwrap_or_default();
    match db
        .distress_resolve(&alert_id, &pilot_id, note.as_deref())
        .await
    {
        Ok(change) => {
            if change.transitioned
                && !account_id.is_empty()
                && distress_notify_allowed(&state, &account_id, "resolve")
            {
                let _ = notify_distress_cancel(&state, db, &alert_id, "resolved").await;
            }
            Json(json!({ "ok": true, "status": change.status })).into_response()
        }
        Err(DistressStoreError::Terminal) => {
            (StatusCode::CONFLICT, Json(json!({ "error": "not_found" }))).into_response()
        }
        Err(DistressStoreError::NotFound) => {
            (StatusCode::NOT_FOUND, Json(json!({ "error": "not_found" }))).into_response()
        }
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "invalid" })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpsContactsBody {
    ops_contact_emails: Vec<String>,
}

#[derive(Deserialize)]
struct EmergencyNumbersBody {
    #[serde(rename = "emergencyNumbers")]
    emergency_numbers: serde_json::Value,
}

async fn patch_admin_ops_contacts(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    if let Err(status) = cookie_post_allowed(&headers) {
        return (status, Json(json!({ "error": "csrf" }))).into_response();
    }
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "forbidden" })),
        )
            .into_response();
    };
    let v = viewer(&state, &headers).await;
    let club_id = match super::routes::require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    let parsed: OpsContactsBody = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid" }))).into_response();
        }
    };
    let mut emails = Vec::new();
    for e in parsed.ops_contact_emails {
        if let Some(t) = parse_ops_contact_email(&e) {
            emails.push(t);
        }
    }
    if emails.len() > 20 {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid" }))).into_response();
    }
    if db
        .set_club_ops_contact_emails(&club_id, &emails)
        .await
        .is_err()
    {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "invalid" })),
        )
            .into_response();
    }
    Json(json!({ "ok": true, "opsContactEmails": emails })).into_response()
}

async fn patch_admin_emergency_numbers(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    if let Err(status) = cookie_post_allowed(&headers) {
        return (status, Json(json!({ "error": "csrf" }))).into_response();
    }
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "forbidden" })),
        )
            .into_response();
    };
    let v = viewer(&state, &headers).await;
    let club_id = match super::routes::require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    let parsed: EmergencyNumbersBody = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid" }))).into_response();
        }
    };
    let numbers = match parse_emergency_numbers_json(&parsed.emergency_numbers) {
        Ok(n) => n,
        Err(()) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid" }))).into_response();
        }
    };
    if db
        .set_club_emergency_numbers(&club_id, &numbers)
        .await
        .is_err()
    {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "invalid" })),
        )
            .into_response();
    }
    Json(json!({
        "ok": true,
        "emergencyNumbers": emergency_numbers_to_json(&numbers),
        "backupDisclaimer": distress_backup_disclaimer_es(&numbers),
    }))
    .into_response()
}

pub async fn notify_distress_raise(
    state: &AppState,
    db: &ClubDb,
    alert_id: &str,
) -> Result<(), ()> {
    let Some(alert) = db.distress_alert_by_id(alert_id).await else {
        return Ok(());
    };
    let Some(club_id) = alert.club_id.as_deref() else {
        eprintln!("warn: distress alert {alert_id} has no club; skipping ops notify");
        return Ok(());
    };
    let tag = format!("distress-{alert_id}");
    let push_payload = json!({
        "type": parse_push_payload_type("distress").expect("distress"),
        "alertId": alert_id,
        "status": "active",
        "tag": tag,
    });
    super::web_push::fanout_club_push(
        db,
        state.web_push.as_ref(),
        club_id,
        super::web_push::PushSendOptions::distress_raise(tag),
        &push_payload,
    )
    .await;
    let contacts = db.club_ops_contact_emails(club_id).await;
    if contacts.is_empty() {
        eprintln!("warn: distress alert {alert_id} club {club_id} has no ops contacts");
        return Ok(());
    }
    send_distress_ops_email(state, db, &alert, club_id, &contacts, "raised").await
}

pub async fn notify_distress_cancel(
    state: &AppState,
    db: &ClubDb,
    alert_id: &str,
    kind: &str,
) -> Result<(), ()> {
    let Some(alert) = db.distress_alert_by_id(alert_id).await else {
        return Ok(());
    };
    if alert.status == "cancelled" && kind == "resolved" {
        return Ok(());
    }
    let Some(club_id) = alert.club_id.as_deref() else {
        return Ok(());
    };
    let contacts = db.club_ops_contact_emails(club_id).await;
    if contacts.is_empty() {
        return Ok(());
    }
    let tag = format!("distress-{alert_id}");
    let push_payload = json!({
        "type": parse_push_payload_type("distress").expect("distress"),
        "alertId": alert_id,
        "status": kind,
        "tag": tag,
    });
    super::web_push::fanout_club_push(
        db,
        state.web_push.as_ref(),
        club_id,
        super::web_push::PushSendOptions::distress_cancel(tag),
        &push_payload,
    )
    .await;
    if contacts.is_empty() {
        return Ok(());
    }
    send_distress_ops_email(state, db, &alert, club_id, &contacts, kind).await
}

async fn send_distress_ops_email(
    state: &AppState,
    db: &ClubDb,
    alert: &super::db_distress_pg::DistressAlertRow,
    club_id: &str,
    contacts: &[String],
    kind: &str,
) -> Result<(), ()> {
    let _slug = db.club_slug(club_id).await.unwrap_or_default();
    let numbers = db.club_emergency_numbers(club_id).await;
    let disclaimer = distress_backup_disclaimer_es(&numbers);
    let map_url = strip_crlf_strict(&format!(
        "{}/club-admin-map.html",
        state.mailer.public_url.trim_end_matches('/')
    ))
    .unwrap_or_else(|| "/club-admin-map.html".into());
    let reg = alert
        .aircraft_registration
        .as_deref()
        .and_then(strip_crlf_strict)
        .unwrap_or_else(|| "aeronave".into());
    let subject = match kind {
        "raised" => format!("Alerta de auxilio — {reg}"),
        "resolved" => "Alerta de auxilio resuelta".to_string(),
        _ => "Alerta de auxilio cancelada".to_string(),
    };
    let subject = strip_crlf_strict(&subject).unwrap_or_else(|| "Alerta de auxilio".into());
    let pilot_line = reg;
    let kind_line = strip_crlf_strict(kind).unwrap_or_else(|| "unknown".into());
    let body = format!(
        "{disclaimer}\n\nEstado: {kind_line}\nMatrícula: {pilot_line}\nÚltima posición: {lat:.5}, {lon:.5} (t={t})\nMapa en vivo del club: {map_url}\n",
        disclaimer = disclaimer,
        kind_line = kind_line,
        pilot_line = pilot_line,
        lat = alert.last_lat,
        lon = alert.last_lon,
        t = alert.last_t_ms,
        map_url = map_url,
    );
    for to in contacts {
        if let Err(e) = state.mailer.send_plain(to, &subject, &body).await {
            eprintln!("mail: distress notify failed for {to}: {e}");
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct PushSubscribeBody {
    endpoint: String,
    keys: PushSubscribeKeys,
}

#[derive(Deserialize)]
struct PushSubscribeKeys {
    p256dh: String,
    auth: String,
}

async fn require_ops_account(
    state: &AppState,
    db: &ClubDb,
    headers: &HeaderMap,
) -> Result<(String, String), (StatusCode, Json<serde_json::Value>)> {
    let (club_id, pilot_id) = require_ops_pilot(state, db, headers).await?;
    let Some(ident) = db.pilot_identity(&pilot_id).await else {
        return Err((StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))));
    };
    let Some(account_id) = ident.account_id else {
        return Err((StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))));
    };
    Ok((club_id, account_id))
}

async fn get_admin_push_vapid_key(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "forbidden" })),
        )
            .into_response();
    };
    if require_ops_pilot(&state, db, &headers).await.is_err() {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))).into_response();
    }
    let Some(push) = state.web_push.as_ref() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "unavailable" })),
        )
            .into_response();
    };
    Json(json!({
        "publicKey": push.public_key_b64(),
    }))
    .into_response()
}

async fn put_admin_push_subscribe(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    if body.len() > super::web_push::MAX_PUSH_SUBSCRIBE_BODY {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(json!({ "error": "too_large" })),
        )
            .into_response();
    }
    if let Err(status) = cookie_post_allowed(&headers) {
        return (status, Json(json!({ "error": "csrf" }))).into_response();
    }
    if exact_json_content_type(&headers).is_err() {
        return (
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Json(json!({ "error": "invalid" })),
        )
            .into_response();
    }
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "forbidden" })),
        )
            .into_response();
    };
    let (club_id, account_id) = match require_ops_account(&state, db, &headers).await {
        Ok(v) => v,
        Err(e) => return (e.0, e.1).into_response(),
    };
    let parsed: PushSubscribeBody = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid" }))).into_response();
        }
    };
    if !super::web_push::WebPushService::endpoint_allowed(&parsed.endpoint) {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid" }))).into_response();
    }
    match db
        .insert_push_subscription(
            &account_id,
            &club_id,
            &parsed.endpoint,
            &parsed.keys.p256dh,
            &parsed.keys.auth,
        )
        .await
    {
        Ok(id) => Json(json!({ "ok": true, "id": id })).into_response(),
        Err(PushInsertError::Limit) => {
            (StatusCode::BAD_REQUEST, Json(json!({ "error": "limit" }))).into_response()
        }
        Err(PushInsertError::EndpointOwned) => (
            StatusCode::CONFLICT,
            Json(json!({ "error": "endpoint_conflict" })),
        )
            .into_response(),
        Err(PushInsertError::InvalidKeys) => {
            (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid" }))).into_response()
        }
        Err(PushInsertError::Db(_)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "invalid" })),
        )
            .into_response(),
    }
}

async fn delete_admin_push_subscribe(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    if let Err(status) = cookie_post_allowed(&headers) {
        return (status, Json(json!({ "error": "csrf" }))).into_response();
    }
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "forbidden" })),
        )
            .into_response();
    };
    let (_, account_id) = match require_ops_account(&state, db, &headers).await {
        Ok(v) => v,
        Err(e) => return (e.0, e.1).into_response(),
    };
    #[derive(Deserialize)]
    struct UnsubBody {
        endpoint: String,
    }
    let parsed: UnsubBody = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid" }))).into_response();
        }
    };
    let _ = db
        .delete_push_subscription(&account_id, &parsed.endpoint)
        .await;
    Json(json!({ "ok": true })).into_response()
}

async fn post_admin_push_test(
    State(state): State<AppState>,
    headers: HeaderMap,
    ip: ClientIp,
) -> impl IntoResponse {
    if let Err(status) = cookie_post_allowed(&headers) {
        return (status, Json(json!({ "error": "csrf" }))).into_response();
    }
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "forbidden" })),
        )
            .into_response();
    };
    let (club_id, account_id) = match require_ops_account(&state, db, &headers).await {
        Ok(v) => v,
        Err(e) => return (e.0, e.1).into_response(),
    };
    let rate_key = format!("push-test:{account_id}");
    let now_secs = crate::now_secs();
    if let Err(retry) = state.distress_throttle.check_up_to_window(
        &rate_key,
        now_secs,
        DISTRESS_RATE_BURST,
        DISTRESS_RATE_WINDOW_SECS,
    ) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({ "error": "rate_limit", "retryAfterMs": retry })),
        )
            .into_response();
    }
    let _ = ip;
    let Some(push) = state.web_push.as_ref() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "unavailable" })),
        )
            .into_response();
    };
    let sent = super::db_push_pg::fanout_account_test_push(db, push, &account_id, &club_id).await;
    Json(json!({ "ok": true, "sent": sent })).into_response()
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/me/distress",
            post(post_me_distress).layer(DefaultBodyLimit::max(256 * 1024)),
        )
        .route(
            "/api/admin/distress-alerts/{id}/acknowledge",
            post(post_distress_acknowledge),
        )
        .route(
            "/api/admin/distress-alerts/{id}/resolve",
            post(post_distress_resolve),
        )
        .route(
            "/api/admin/club/ops-contacts",
            axum::routing::patch(patch_admin_ops_contacts),
        )
        .route(
            "/api/admin/club/emergency-numbers",
            axum::routing::patch(patch_admin_emergency_numbers),
        )
        .route(
            "/api/admin/push/vapid-public-key",
            get(get_admin_push_vapid_key),
        )
        .route(
            "/api/admin/push/subscribe",
            post(put_admin_push_subscribe).layer(DefaultBodyLimit::max(
                super::web_push::MAX_PUSH_SUBSCRIBE_BODY,
            )),
        )
        .route(
            "/api/admin/push/unsubscribe",
            delete(delete_admin_push_subscribe),
        )
        .route("/api/admin/push/test", post(post_admin_push_test))
}
