use crate::club::{
    access_request::AccessRequestError,
    auth::{self, parse_session_cookie},
    db::{
        now_ms, AdminPendingCounts, ApprovePilotCheckout, CheckinReject, CheckoutError, ClubDb,
        DeleteError, DeviceRegisterError, EndError, PatchError, RegisterError, StartFlightError,
        MAX_DEVICES_PER_PILOT,
    },
    map::TailLivePosition,
    trail::{
        parse_nearby_public_radius_km, ClubNearbyPublicSettings, FlightTrailError, TrailMinutes,
        DEFAULT_TRAIL_MINUTES,
    },
    visibility::{FlightVisibility, PilotStatus, Viewer},
};
use crate::{AppState, ClientIp, SHARE_LOOKUP_MAX_ATTEMPTS};
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        Html, IntoResponse, Json,
    },
    routing::{get, post},
    Router,
};
use futures_util::stream;
use serde::Deserialize;
use serde_json::json;
use std::{collections::HashMap, convert::Infallible, time::Duration};

#[allow(unused_imports)]
use axum::routing::patch;
use tokio_stream::StreamExt as _;

pub(crate) fn club_db(state: &AppState) -> Option<&ClubDb> {
    state.club.as_ref()
}

pub(crate) fn is_secure(headers: &HeaderMap) -> bool {
    let forwarded = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok());
    crate::auth::is_secure_request(forwarded)
}

pub(crate) async fn session_pilot(
    db: &ClubDb,
    headers: &HeaderMap,
    now: i64,
) -> Option<crate::club::db::PilotRow> {
    if let Some(acct_sess) = auth::parse_account_session_cookie(headers) {
        if let Some((_, Some(mem_id))) = db.account_from_session(&acct_sess, now).await {
            if let Some(pilot) = db.pilot_for_active_membership(&mem_id).await {
                return Some(pilot);
            }
        }
    }
    let session = parse_session_cookie(headers)?;
    db.pilot_from_session(&session, now).await
}

pub(crate) async fn viewer(state: &AppState, headers: &HeaderMap) -> Viewer {
    let now = now_ms();
    if let Some(db) = club_db(state) {
        if let Some(acct_sess) = auth::parse_account_session_cookie(headers) {
            if let Some((_, Some(mem_id))) = db.account_from_session(&acct_sess, now).await {
                if let Some(pilot) = db.pilot_for_active_membership(&mem_id).await {
                    if db.club_operational(&pilot.club_id).await.is_ok() {
                        return db.viewer_from_pilot_row(&pilot).await;
                    }
                }
            }
        }
    }
    let session = parse_session_cookie(headers);
    match state.club.as_ref() {
        Some(db) => db.viewer_from_session(session.as_deref(), now).await,
        None => Viewer::Anonymous,
    }
}

fn require_approved(viewer: &Viewer) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
    match viewer {
        Viewer::Pilot {
            status: PilotStatus::Approved,
            ..
        } => Ok(()),
        Viewer::Pilot {
            status: PilotStatus::Pending,
            ..
        } => Err((
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "pending approval" })),
        )),
        Viewer::Anonymous => Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        )),
    }
}

pub(crate) async fn require_club_admin_scope(
    db: &ClubDb,
    viewer: &Viewer,
) -> Result<String, (StatusCode, Json<serde_json::Value>)> {
    require_approved(viewer)?;
    let Viewer::Pilot { id, .. } = viewer else {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin only" })),
        ));
    };
    let club_id = match db.pilot_club_id_opt(id).await {
        Ok(Some(cid)) => cid,
        Ok(None) => {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "admin only" })),
            ));
        }
        Err(_) => {
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "db error" })),
            ));
        }
    };
    if db.require_club_admin(id, &club_id).await.is_err() {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin only" })),
        ));
    }
    Ok(club_id)
}

async fn admin_may_act_on_pilot(
    db: &ClubDb,
    admin_id: &str,
    target_pilot_id: &str,
) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
    let admin_club = match db.pilot_club_id_opt(admin_id).await {
        Ok(Some(cid)) => cid,
        Ok(None) => {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "admin only" })),
            ));
        }
        Err(_) => {
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "db error" })),
            ));
        }
    };
    if db
        .require_club_checkin_approver(admin_id, &admin_club)
        .await
        .is_err()
    {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin only" })),
        ));
    }
    let target_club = match db.pilot_club_id_opt(target_pilot_id).await {
        Ok(Some(cid)) => cid,
        Ok(None) => {
            return Err((StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))));
        }
        Err(_) => {
            return Err((StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))));
        }
    };
    if target_club != admin_club {
        return Err((StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))));
    }
    Ok(())
}

#[derive(Deserialize)]
struct RegisterBody {
    name: String,
    email: String,
    password: String,
    #[serde(default)]
    license_no: String,
    #[serde(default)]
    slug: Option<String>,
    #[serde(default)]
    website: Option<String>,
}

async fn register(
    State(state): State<AppState>,
    client_ip: ClientIp,
    Json(body): Json<RegisterBody>,
) -> impl IntoResponse {
    if body
        .website
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "register failed" })),
        )
            .into_response();
    }
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if !state
        .device_register_throttle
        .allow_up_to(&client_ip.0, now_secs, 20)
    {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({ "error": "rate limited" })),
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
    let club_id = if let Some(slug) = body.slug.as_deref().filter(|s| !s.is_empty()) {
        let Some(row) = db.club_public_row_by_slug(slug).await else {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "register failed" })),
            )
                .into_response();
        };
        match ClubDb::register_gate(&row) {
            crate::club::db_club_lifecycle::ClubRegisterGate::Suspended => {
                return (
                    StatusCode::FORBIDDEN,
                    Json(json!({ "error": "club suspended" })),
                )
                    .into_response();
            }
            crate::club::db_club_lifecycle::ClubRegisterGate::Closed => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "register failed" })),
                )
                    .into_response();
            }
            crate::club::db_club_lifecycle::ClubRegisterGate::Open => row.id,
        }
    } else {
        match db.default_club_id().await {
            Ok(id) => {
                if let Some(row) = db.club_public_row(&id).await {
                    if !ClubDb::is_public_verified(&row) {
                        return (
                            StatusCode::BAD_REQUEST,
                            Json(json!({ "error": "register failed" })),
                        )
                            .into_response();
                    }
                    if row.suspended_at.is_some() {
                        return (
                            StatusCode::FORBIDDEN,
                            Json(json!({ "error": "club suspended" })),
                        )
                            .into_response();
                    }
                }
                id
            }
            Err(_) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "register failed" })),
                )
                    .into_response();
            }
        }
    };
    let now = now_ms();
    match db
        .register(
            &club_id,
            body.name.trim(),
            body.email.trim(),
            body.license_no.trim(),
            &body.password,
        )
        .await
    {
        Ok(id) => {
            if let Ok(token) = db
                .issue_magic_email_verify(&id, body.email.trim(), now)
                .await
            {
                let url = format!(
                    "{}/api/club/auth/magic?token={token}",
                    state.mailer.public_url.trim_end_matches('/')
                );
                state
                    .mailer
                    .send_localized(
                        body.email.trim(),
                        "es",
                        "magicLink",
                        &[("minutes", "15"), ("url", &url)],
                    )
                    .await;
            }
            (
                StatusCode::CREATED,
                Json(json!({ "ok": true, "pilotId": id, "emailVerificationSent": true })),
            )
                .into_response()
        }
        Err(RegisterError::EmailExists) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "register failed" })),
        )
            .into_response(),
        Err(RegisterError::WeakPassword) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "weak password" })),
        )
            .into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "register failed" })),
        )
            .into_response(),
    }
}

#[derive(Deserialize, Default)]
struct LoginBody {
    email: String,
    password: String,
    #[serde(default)]
    next: Option<String>,
    #[serde(rename = "installId", default)]
    install_id: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    model: Option<String>,
}

struct ClubLoginFields {
    email: String,
    password: String,
    next: String,
    install_id: Option<String>,
    label: Option<String>,
    model: Option<String>,
}

fn club_wants_json(headers: &HeaderMap) -> bool {
    let accept = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    crate::auth::wants_json(accept, content_type)
}

fn club_login_is_form_content(content_type: &str) -> bool {
    crate::auth::media_type_is_form_urlencoded(content_type)
        || crate::auth::media_type_is_text_plain(content_type)
}

fn club_login_fail_location(next: &str) -> String {
    let safe = crate::auth::safe_next(next);
    format!(
        "/login?{}",
        serde_urlencoded::to_string([("e", "1"), ("mode", "password"), ("next", safe.as_str())])
            .unwrap_or_else(|_| "e=1&mode=password".to_string())
    )
}

fn club_login_fields(headers: &HeaderMap, body: &[u8]) -> ClubLoginFields {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if crate::auth::media_type_is_json(content_type) {
        let body: LoginBody = serde_json::from_slice(body).unwrap_or_default();
        return ClubLoginFields {
            email: body.email,
            password: body.password,
            next: crate::auth::safe_next(body.next.as_deref().unwrap_or("/club-pilot.html")),
            install_id: body.install_id,
            label: body.label,
            model: body.model,
        };
    }
    let parsed: HashMap<String, String> = if club_login_is_form_content(content_type) {
        serde_urlencoded::from_bytes(body).unwrap_or_default()
    } else {
        HashMap::new()
    };
    ClubLoginFields {
        email: parsed.get("email").cloned().unwrap_or_default(),
        password: parsed.get("password").cloned().unwrap_or_default(),
        next: crate::auth::safe_next(
            parsed
                .get("next")
                .map(String::as_str)
                .unwrap_or("/club-pilot.html"),
        ),
        install_id: None,
        label: None,
        model: None,
    }
}

fn club_login_redirect(location: &str) -> impl IntoResponse {
    (
        StatusCode::SEE_OTHER,
        [(header::LOCATION, location.to_string())],
    )
}

async fn club_login(
    State(state): State<AppState>,
    headers: HeaderMap,
    client_ip: ClientIp,
    body: Bytes,
) -> impl IntoResponse {
    let json = club_wants_json(&headers);
    if let Err(status) = super::csrf::cookie_post_allowed(&headers) {
        if json {
            return (status, Json(json!({ "error": "csrf" }))).into_response();
        }
        return status.into_response();
    }
    let fields = club_login_fields(&headers, &body);
    let fail = |next: &str| club_login_redirect(&club_login_fail_location(next));
    let Some(db) = club_db(&state) else {
        if json {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "error": "club disabled" })),
            )
                .into_response();
        }
        return fail(&fields.next).into_response();
    };
    let club_id = db.default_club_id().await.unwrap_or_default();
    let now = now_ms();
    match db
        .login_password(
            &club_id,
            fields.email.trim(),
            &fields.password,
            now,
            &client_ip.0,
        )
        .await
    {
        Ok((session_id, pilot)) => {
            if let Some(install_id) = fields.install_id.as_deref().filter(|s| !s.is_empty()) {
                let label = fields
                    .label
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Dispositivo");
                let _ = db
                    .register_device_for_install(
                        &pilot.id,
                        label,
                        fields.model.as_deref(),
                        install_id,
                    )
                    .await;
            }
            let cookie = auth::set_session_cookie(&session_id, is_secure(&headers));
            if json {
                (
                    StatusCode::OK,
                    [(header::SET_COOKIE, cookie)],
                    Json(json!({
                        "ok": true,
                        "pilot": {
                            "id": pilot.id,
                            "name": pilot.name,
                            "email": pilot.email,
                            "status": pilot.status,
                            "role": pilot.role,
                        }
                    })),
                )
                    .into_response()
            } else {
                (
                    StatusCode::SEE_OTHER,
                    [
                        (header::SET_COOKIE, cookie),
                        (header::LOCATION, fields.next.clone()),
                    ],
                )
                    .into_response()
            }
        }
        Err(crate::club::db::LoginError::Throttled) => {
            if json {
                return (
                    StatusCode::TOO_MANY_REQUESTS,
                    Json(json!({ "error": "too many attempts" })),
                )
                    .into_response();
            }
            fail(&fields.next).into_response()
        }
        Err(crate::club::db::LoginError::ClubUnavailable) => {
            if json {
                return (
                    StatusCode::FORBIDDEN,
                    Json(json!({ "error": "club unavailable" })),
                )
                    .into_response();
            }
            fail(&fields.next).into_response()
        }
        Err(_) => {
            if json {
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(json!({ "error": "unauthorized" })),
                )
                    .into_response();
            }
            fail(&fields.next).into_response()
        }
    }
}

#[derive(Deserialize, Default)]
struct LogoutBody {
    #[serde(rename = "installId", default)]
    install_id: Option<String>,
}

async fn club_logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Option<Json<LogoutBody>>,
) -> impl IntoResponse {
    if let Err(status) = super::csrf::cookie_post_allowed(&headers) {
        return (status, Json(json!({ "error": "csrf" }))).into_response();
    }
    if let (Some(db), Some(session)) = (club_db(&state), parse_session_cookie(&headers)) {
        let now = now_ms();
        if let Some(pilot) = db.pilot_from_session(&session, now).await {
            if let Some(Json(body)) = body {
                if let Some(install_id) = body.install_id.as_deref().filter(|s| !s.is_empty()) {
                    let _ = db.revoke_device_by_install(&pilot.id, install_id).await;
                }
            }
        }
        let _ = db.logout(&session).await;
    }
    let cookie = auth::clear_session_cookie(is_secure(&headers));
    (
        StatusCode::OK,
        [(header::SET_COOKIE, cookie)],
        Json(json!({ "ok": true })),
    )
        .into_response()
}

async fn club_me(State(state): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return Json(json!({ "pilot": null, "email_verified": false })).into_response();
    };
    let now = now_ms();
    let pilot = session_pilot(db, &headers, now).await;
    match pilot {
        Some(p) => {
            if db.club_operational(&p.club_id).await.is_err() {
                return (
                    StatusCode::FORBIDDEN,
                    Json(json!({ "error": "club unavailable" })),
                )
                    .into_response();
            }
            let email_verified = db.pilot_email_verified(&p.id).await;
            let club_default = db
                .club_default_locale(&p.club_id)
                .await
                .unwrap_or_else(|_| "es".to_string());
            let club_trail_default = db
                .club_trail_minutes_default(&p.club_id)
                .await
                .map(TrailMinutes::as_i16)
                .unwrap_or(DEFAULT_TRAIL_MINUTES);
            let club_nearby_public = db
                .club_nearby_public_settings(&p.club_id)
                .await
                .unwrap_or_default();
            let club_slug = db.club_slug(&p.club_id).await.unwrap_or_default();
            let club_name = db.club_name(&p.club_id).await.unwrap_or_default();
            Json(json!({
                "pilot": {
                    "id": p.id,
                    "name": p.name,
                    "email": p.email,
                    "status": p.status,
                    "role": p.role,
                    "licenseNo": p.license_no,
                    "locale": p.locale,
                },
                "email_verified": email_verified,
                "clubDefaultLocale": club_default,
                "clubTrailMinutesDefault": club_trail_default,
                "clubShowNearbyPublic": club_nearby_public.show_nearby_public,
                "clubNearbyPublicRadiusKm": club_nearby_public.nearby_public_radius_km,
                "clubSlug": club_slug,
                "clubName": club_name,
            }))
        }
        .into_response(),
        None => Json(json!({ "pilot": null, "email_verified": false })).into_response(),
    }
}

#[derive(serde::Deserialize)]
struct LocaleBody {
    locale: String,
}

fn accept_locale(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(axum::http::header::ACCEPT_LANGUAGE)
        .and_then(|v| v.to_str().ok())
}

async fn club_i18n_context(State(state): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let accept = accept_locale(&headers);
    let cat = crate::i18n::require_global();
    let available_locales: Vec<_> = cat
        .locale_labels()
        .map(|(id, label, bcp47)| json!({ "id": id, "label": label, "bcp47": bcp47 }))
        .collect();
    let Some(db) = club_db(&state) else {
        let stored = auth::parse_fv_locale_cookie(&headers);
        let resolved = cat.resolve_locale(None, None, accept, stored.as_deref());
        return Json(json!({
            "userLocale": null,
            "clubDefaultLocale": null,
            "resolvedLocale": resolved,
            "availableLocales": available_locales,
        }))
        .into_response();
    };
    let now = now_ms();
    let (user_locale, club_default) = db.user_club_locale_context(&headers, now).await;
    let stored = auth::parse_fv_locale_cookie(&headers);
    let resolved = cat.resolve_locale(
        user_locale.as_deref(),
        club_default.as_deref(),
        accept,
        stored.as_deref(),
    );
    Json(json!({
        "userLocale": user_locale,
        "clubDefaultLocale": club_default,
        "resolvedLocale": resolved,
        "availableLocales": available_locales,
    }))
    .into_response()
}

async fn patch_me_locale(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<LocaleBody>,
) -> impl IntoResponse {
    if let Err(status) = super::csrf::cookie_post_allowed(&headers) {
        return (status, Json(json!({ "error": "csrf" }))).into_response();
    }
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let now = now_ms();
    if let Some(acct_sess) = auth::parse_account_session_cookie(&headers) {
        if let Some((account, _)) = db.account_from_session(&acct_sess, now).await {
            return match db.set_account_locale(&account.id, &body.locale).await {
                Ok(()) => Json(json!({ "locale": body.locale })).into_response(),
                Err(_) => (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "invalid locale" })),
                )
                    .into_response(),
            };
        }
    }
    let session = parse_session_cookie(&headers);
    let Some(session) = session else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        )
            .into_response();
    };
    let Some(pilot) = db.pilot_from_session(&session, now).await else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        )
            .into_response();
    };
    match db.set_pilot_locale(&pilot.id, &body.locale).await {
        Ok(()) => Json(json!({ "locale": body.locale })).into_response(),
        Err(_) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid locale" })),
        )
            .into_response(),
    }
}

async fn post_admin_club_slug(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> impl IntoResponse {
    if let Err(status) = super::slug_admin::require_exact_json_content_type(&headers) {
        return (status, Json(json!({ "error": "json required" }))).into_response();
    }
    if let Err(status) = super::csrf::cookie_post_allowed(&headers) {
        return (status, Json(json!({ "error": "csrf" }))).into_response();
    }
    let Ok(body) = super::slug_admin::parse_slug_body(&body) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid slug" })),
        )
            .into_response();
    };
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let v = viewer(&state, &headers).await;
    let Ok(club_id) = require_club_admin_scope(db, &v).await else {
        return match v {
            Viewer::Anonymous => (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "unauthorized" })),
            )
                .into_response(),
            _ => (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "admin only" })),
            )
                .into_response(),
        };
    };
    let Viewer::Pilot { id, .. } = v else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin only" })),
        )
            .into_response();
    };
    super::slug_admin::rename_club_slug_for_id(&state, &club_id, &body, Some(&id)).await
}

#[derive(Deserialize)]
struct DeleteClubBody {
    slug: String,
}

async fn delete_admin_club(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    if let Err(status) = super::slug_admin::require_exact_json_content_type(&headers) {
        return (status, Json(json!({ "error": "json required" }))).into_response();
    }
    if let Err(status) = super::csrf::cookie_post_allowed(&headers) {
        return (status, Json(json!({ "error": "csrf" }))).into_response();
    }
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let v = viewer(&state, &headers).await;
    let Viewer::Pilot {
        id: actor_pilot_id,
        status: PilotStatus::Approved,
        ..
    } = v
    else {
        return match v {
            Viewer::Anonymous => (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "unauthorized" })),
            )
                .into_response(),
            _ => (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "admin only" })),
            )
                .into_response(),
        };
    };
    let club_id = match db.pilot_club_id_opt(&actor_pilot_id).await {
        Ok(Some(cid)) => cid,
        Ok(None) => {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "admin only" })),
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
    };
    if db
        .require_active_club_admin_role(&actor_pilot_id, &club_id)
        .await
        .is_err()
    {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin only" })),
        )
            .into_response();
    }
    let Ok(parsed) = serde_json::from_slice::<DeleteClubBody>(&body) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid json" })),
        )
            .into_response();
    };

    let now = now_ms();
    let actor_account_id = db.pilot_account_id(&actor_pilot_id).await;
    let acct_sess = auth::parse_account_session_cookie(&headers);
    let acting_account = match acct_sess.as_deref() {
        Some(sess) => match db.account_from_session(sess, now).await {
            Some((acct, _)) if actor_account_id.as_deref() == Some(acct.id.as_str()) => {
                Some((sess.to_string(), acct.id))
            }
            _ => None,
        },
        None => None,
    };

    match db
        .delete_club(&club_id, &parsed.slug, actor_account_id.as_deref(), now)
        .await
    {
        Ok(()) => {}
        Err(crate::club::db_club_lifecycle::ClubDeleteError::SlugMismatch) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "slug mismatch" })),
            )
                .into_response();
        }
        Err(crate::club::db_club_lifecycle::ClubDeleteError::NotFound) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "club not found" })),
            )
                .into_response();
        }
        Err(crate::club::db_club_lifecycle::ClubDeleteError::Db) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "db error" })),
            )
                .into_response();
        }
    }

    let secure = is_secure(&headers);

    if let Some((sess, account_id)) = acting_account {
        if let Some(next_mem) = db.next_operational_membership(&account_id).await {
            if let Ok(next_pilot) = db.set_active_membership(&sess, &next_mem.id, now).await {
                let next_slug = next_mem.club_slug.unwrap_or_default();
                let mut resp = (
                    StatusCode::OK,
                    Json(json!({
                        "ok": true,
                        "redirect": "/account-clubs.html",
                        "clubId": next_pilot.club_id,
                        "slug": next_slug,
                    })),
                )
                    .into_response();
                if let Ok(ps) = db.create_pilot_session(&next_pilot.id, now).await {
                    let cookie = auth::set_session_cookie(&ps, secure);
                    resp.headers_mut()
                        .append(header::SET_COOKIE, cookie.parse().expect("cookie"));
                } else {
                    let clear_club = auth::clear_session_cookie(secure);
                    resp.headers_mut()
                        .append(header::SET_COOKIE, clear_club.parse().expect("cookie"));
                }
                return resp;
            }
        }
    }

    let clear_club = auth::clear_session_cookie(secure);
    let mut resp = (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "redirect": "/account-clubs.html",
        })),
    )
        .into_response();
    resp.headers_mut()
        .append(header::SET_COOKIE, clear_club.parse().expect("cookie"));
    resp
}

async fn patch_admin_club_locale(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<LocaleBody>,
) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let v = viewer(&state, &headers).await;
    let club_id = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    match db.set_club_default_locale(&club_id, &body.locale).await {
        Ok(()) => Json(json!({ "locale": body.locale })).into_response(),
        Err(_) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid locale" })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct BaseAerodromeBody {
    icao: String,
    lat: f64,
    lon: f64,
}

async fn get_admin_club_base(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let v = viewer(&state, &headers).await;
    let club_id = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    match db.club_base_aerodrome(&club_id).await {
        Ok(base) => {
            Json(json!({ "icao": base.icao, "lat": base.lat, "lon": base.lon })).into_response()
        }
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response(),
    }
}

async fn patch_admin_club_base(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<BaseAerodromeBody>,
) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let v = viewer(&state, &headers).await;
    let club_id = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    let (icao, lat, lon) = match crate::club::db_kiosk_pg::validate_base_aerodrome(
        Some(&body.icao),
        Some(body.lat),
        Some(body.lon),
    ) {
        Ok(v) => v,
        Err(e) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response();
        }
    };
    match db.set_club_base_aerodrome(&club_id, &icao, lat, lon).await {
        Ok(base) => {
            Json(json!({ "icao": base.icao, "lat": base.lat, "lon": base.lon })).into_response()
        }
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response(),
    }
}

async fn get_admin_club_trail(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let v = viewer(&state, &headers).await;
    let club_id = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    match db.club_trail_minutes_default(&club_id).await {
        Ok(val) => Json(json!({ "trailMinutes": val.as_i16() })).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response(),
    }
}

async fn patch_admin_club_trail(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    if let Err(status) = super::csrf::cookie_post_allowed(&headers) {
        return (status, Json(json!({ "error": "csrf" }))).into_response();
    }
    if let Err(status) = super::csrf::exact_json_content_type(&headers) {
        return (status, Json(json!({ "error": "unsupported media type" }))).into_response();
    }
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let v = viewer(&state, &headers).await;
    let club_id = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    let parsed: serde_json::Value = match serde_json::from_slice::<serde_json::Value>(&body) {
        Ok(val) => val,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "invalid json" })),
            )
                .into_response();
        }
    };
    let Some(raw_tm) = parsed.get("trailMinutes") else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid trailMinutes" })),
        )
            .into_response();
    };
    let trail_minutes = match TrailMinutes::from_json_value(raw_tm) {
        Ok(val) => val,
        Err(msg) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response();
        }
    };
    match db
        .set_club_trail_minutes_default(&club_id, trail_minutes)
        .await
    {
        Ok(val) => Json(json!({ "trailMinutes": val.as_i16() })).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response(),
    }
}

async fn get_admin_club_nearby_public(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let v = viewer(&state, &headers).await;
    let club_id = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    match db.club_nearby_public_settings(&club_id).await {
        Ok(ClubNearbyPublicSettings {
            show_nearby_public,
            nearby_public_radius_km,
        }) => Json(json!({
            "showNearbyPublic": show_nearby_public,
            "nearbyPublicRadiusKm": nearby_public_radius_km,
        }))
        .into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response(),
    }
}

async fn patch_admin_club_nearby_public(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    if let Err(status) = super::csrf::cookie_post_allowed(&headers) {
        return (status, Json(json!({ "error": "csrf" }))).into_response();
    }
    if let Err(status) = super::csrf::exact_json_content_type(&headers) {
        return (status, Json(json!({ "error": "unsupported media type" }))).into_response();
    }
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let v = viewer(&state, &headers).await;
    let club_id = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    let parsed: serde_json::Value = match serde_json::from_slice::<serde_json::Value>(&body) {
        Ok(val) if val.is_object() => val,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "invalid json" })),
            )
                .into_response();
        }
    };
    let show_nearby_public = match parsed.get("showNearbyPublic") {
        None => None,
        Some(v) => match v.as_bool() {
            Some(b) => Some(b),
            None => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "invalid showNearbyPublic" })),
                )
                    .into_response();
            }
        },
    };
    let radius_km = match parsed.get("nearbyPublicRadiusKm") {
        None => None,
        Some(v) => match parse_nearby_public_radius_km(v) {
            Ok(km) => Some(km),
            Err(msg) => {
                return (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response();
            }
        },
    };
    if show_nearby_public.is_none() && radius_km.is_none() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "missing settings" })),
        )
            .into_response();
    }
    match db
        .set_club_nearby_public_settings(&club_id, show_nearby_public, radius_km)
        .await
    {
        Ok(ClubNearbyPublicSettings {
            show_nearby_public,
            nearby_public_radius_km,
        }) => Json(json!({
            "showNearbyPublic": show_nearby_public,
            "nearbyPublicRadiusKm": nearby_public_radius_km,
        }))
        .into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response(),
    }
}

async fn me_tails(State(state): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Viewer::Pilot {
        id,
        status: PilotStatus::Approved,
        ..
    } = v
    else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        )
            .into_response();
    };
    let Some(db) = club_db(&state) else {
        return Json(json!({ "tails": [] })).into_response();
    };
    match db.me_tails(&id, now_ms()).await {
        Ok(tails) => Json(json!({ "tails": tails })).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct StartFlightBody {
    tail: String,
    #[serde(default)]
    visibility: Option<String>,
    #[serde(default)]
    show_pilot_name_public: Option<bool>,
    #[serde(rename = "trailMinutes", default)]
    trail_minutes: Option<serde_json::Value>,
    #[serde(default)]
    mode: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FlightModeParam {
    Auto,
    Club,
    Personal,
}

fn parse_mode_param(raw: Option<&str>) -> Result<FlightModeParam, &'static str> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(FlightModeParam::Auto),
        Some("club") => Ok(FlightModeParam::Club),
        Some("personal") => Ok(FlightModeParam::Personal),
        Some(_) => Err("invalid mode"),
    }
}

const EMAIL_NOT_VERIFIED_ERROR: &str = "email_not_verified";
const EMAIL_NOT_VERIFIED_PUBLIC_MESSAGE: &str = "Verify your email to share flights publicly.";

fn parse_visibility(raw: Option<&str>) -> Result<FlightVisibility, &'static str> {
    match raw {
        None => Ok(FlightVisibility::default_start()),
        Some(s) => FlightVisibility::parse(s).ok_or("invalid visibility"),
    }
}

/// Shared gate for every server path that sets or transitions a flight's visibility to `public`.
/// Rejects unverified pilots and guests with HTTP 403 `email_not_verified`.
pub(crate) async fn ensure_can_set_public_visibility(
    db: &ClubDb,
    pilot_id: &str,
) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
    if db.pilot_email_verified(pilot_id).await {
        return Ok(());
    }
    Err((
        StatusCode::FORBIDDEN,
        Json(json!({
            "error": EMAIL_NOT_VERIFIED_ERROR,
            "message": EMAIL_NOT_VERIFIED_PUBLIC_MESSAGE,
        })),
    ))
}

/// Clamp an implicit start-flight default that resolves to `Public` down to `Club` when the
/// acting pilot/guest is not permitted to publish publicly, rather than failing the flight start.
pub(crate) fn clamp_default_start_visibility(
    default_vis: FlightVisibility,
    can_set_public: bool,
) -> FlightVisibility {
    if default_vis == FlightVisibility::Public && !can_set_public {
        FlightVisibility::Club
    } else {
        default_vis
    }
}

async fn resolve_start_visibility(
    db: &ClubDb,
    pilot_id: &str,
    raw_visibility: Option<&str>,
    is_personal: bool,
) -> Result<FlightVisibility, (StatusCode, Json<serde_json::Value>)> {
    match raw_visibility {
        Some(s) => {
            let vis = parse_visibility(Some(s))
                .map_err(|msg| (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))))?;
            if is_personal && vis == FlightVisibility::Club {
                return Err((
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "club_visibility_requires_club" })),
                ));
            }
            if vis == FlightVisibility::Public {
                ensure_can_set_public_visibility(db, pilot_id).await?;
            }
            Ok(vis)
        }
        None => {
            if is_personal {
                Ok(FlightVisibility::Private)
            } else {
                let default_vis = FlightVisibility::default_start();
                if default_vis == FlightVisibility::Public {
                    let can_public = ensure_can_set_public_visibility(db, pilot_id).await.is_ok();
                    Ok(clamp_default_start_visibility(default_vis, can_public))
                } else {
                    Ok(default_vis)
                }
            }
        }
    }
}

pub(crate) fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let token = value.strip_prefix("Bearer ")?.trim();
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

/// Explicit actor resolution for owner-only flight mutation/listing endpoints that support
/// both club pilots and club-less (personal) pilots. Kept separate from `viewer()` so
/// club/admin/kiosk endpoints never implicitly resolve a personal pilot.
pub(crate) async fn resolve_flight_owner_actor(
    state: &AppState,
    db: &ClubDb,
    headers: &HeaderMap,
    target_flight_id: Option<&str>,
    enforce_cookie_csrf: bool,
) -> Result<String, (StatusCode, Json<serde_json::Value>)> {
    let now = now_ms();
    if headers.contains_key(header::AUTHORIZATION) {
        let Some(token) = bearer_token(headers) else {
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "unauthorized" })),
            ));
        };
        let Some(device_id) = db.resolve_device_token(&token).await else {
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "unauthorized" })),
            ));
        };
        let Some(dev_pilot_id) = db.device_pilot_id(&device_id).await else {
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "unauthorized" })),
            ));
        };
        let Some(ident) = db.pilot_identity(&dev_pilot_id).await else {
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "unauthorized" })),
            ));
        };
        if ident.account_suspended {
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "unauthorized" })),
            ));
        }
        // If a session cookie is also attached, ensure it belongs to the same pilot or account.
        if let Some(acct_sess) = auth::parse_account_session_cookie(headers) {
            if let Some((acct, _)) = db.account_from_session(&acct_sess, now).await {
                if ident.account_id.as_deref() != Some(acct.id.as_str()) {
                    return Err((StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))));
                }
            }
        } else if let Viewer::Pilot { id: cookie_pid, .. } = viewer(state, headers).await {
            if cookie_pid != dev_pilot_id {
                return Err((StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))));
            }
        }
        return Ok(dev_pilot_id);
    }

    if enforce_cookie_csrf {
        if let Err(status) = super::csrf::cookie_post_allowed(headers) {
            return Err((status, Json(json!({ "error": "csrf" }))));
        }
    }

    let acct_session = match auth::parse_account_session_cookie(headers) {
        Some(sess) => db.account_from_session(&sess, now).await,
        None => None,
    };

    if let Viewer::Pilot { id, .. } = viewer(state, headers).await {
        // A club member with an active club session may still manage a personal flight
        // they started in personal mode.
        if let (Some(fid), Some((acct, _))) = (target_flight_id, acct_session.as_ref()) {
            if let Some(personal_pid) = db.personal_pilot_id_for_account(&acct.id).await {
                if db
                    .get_flight(fid)
                    .await
                    .is_some_and(|f| f.pilot_id == personal_pid)
                {
                    return Ok(personal_pid);
                }
            }
        }
        return Ok(id);
    }

    if let Some((acct, active_mem)) = acct_session {
        let personal_pid = db.personal_pilot_id_for_account(&acct.id).await;
        if active_mem.is_none() {
            if let Some(pid) = personal_pid {
                return Ok(pid);
            }
            if target_flight_id.is_some() {
                return Err((StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))));
            }
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "unauthorized" })),
            ));
        }
        // Active club membership exists but is unavailable; only permit managing an existing
        // personal flight already owned by this account's personal pilot.
        if let (Some(fid), Some(pid)) = (target_flight_id, personal_pid) {
            if db.get_flight(fid).await.is_some_and(|f| f.pilot_id == pid) {
                return Ok(pid);
            }
        }
    }

    Err((
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": "unauthorized" })),
    ))
}

pub async fn post_club_flight_start(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    let parsed: StartFlightBody = match serde_json::from_slice(&body) {
        Ok(p) => p,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "Invalid JSON" })),
            )
                .into_response();
        }
    };
    let requested_mode = match parse_mode_param(parsed.mode.as_deref()) {
        Ok(m) => m,
        Err(msg) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response();
        }
    };
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let now = now_ms();
    let v = viewer(&state, &headers).await;
    let acct_session = match auth::parse_account_session_cookie(&headers) {
        Some(sess) => db.account_from_session(&sess, now).await,
        None => None,
    };
    let token = match bearer_token(&headers) {
        Some(t) => t,
        None => {
            if matches!(v, Viewer::Pilot { .. }) || acct_session.is_some() {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "device token required", "reason": "no_device" })),
                )
                    .into_response();
            }
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "unauthorized", "reason": "no_device" })),
            )
                .into_response();
        }
    };
    let device_id = match db.resolve_device_token(&token).await {
        Some(id) => id,
        None => {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "invalid device token", "reason": "invalid_device" })),
            )
                .into_response();
        }
    };
    let Some(dev_pilot_id) = db.device_pilot_id(&device_id).await else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid device token", "reason": "invalid_device" })),
        )
            .into_response();
    };
    let Some(dev_ident) = db.pilot_identity(&dev_pilot_id).await else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid device token", "reason": "invalid_device" })),
        )
            .into_response();
    };
    if dev_ident.account_suspended {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid device token", "reason": "invalid_device" })),
        )
            .into_response();
    }
    enum StartTarget {
        Club {
            pilot_id: String,
        },
        Personal {
            pilot_id: String,
            account_id: String,
        },
    }

    let target = match requested_mode {
        FlightModeParam::Personal => {
            if let Some((acct, _)) = &acct_session {
                let Ok(personal_pid) = db.ensure_personal_pilot(&acct.id, now).await else {
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({ "error": "db error" })),
                    )
                        .into_response();
                };
                StartTarget::Personal {
                    pilot_id: personal_pid,
                    account_id: acct.id.clone(),
                }
            } else if dev_ident.is_personal() && matches!(v, Viewer::Anonymous) {
                StartTarget::Personal {
                    pilot_id: dev_ident.id.clone(),
                    account_id: dev_ident.account_id.clone().unwrap_or_default(),
                }
            } else {
                // Either a club session cookie or a non-personal (club/guest) device token was
                // presented for mode=personal; deny with device mismatch rather than 401.
                return (
                    StatusCode::FORBIDDEN,
                    Json(json!({ "error": "device mismatch" })),
                )
                    .into_response();
            }
        }
        FlightModeParam::Club => {
            if let Viewer::Pilot { id: pilot_id, .. } = v {
                StartTarget::Club { pilot_id }
            } else if acct_session.as_ref().is_some_and(|(_, m)| m.is_some()) {
                return (
                    StatusCode::FORBIDDEN,
                    Json(json!({ "error": "club unavailable" })),
                )
                    .into_response();
            } else if acct_session.is_some() || dev_ident.is_personal() {
                return (
                    StatusCode::FORBIDDEN,
                    Json(json!({ "error": "device mismatch" })),
                )
                    .into_response();
            } else {
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(json!({ "error": "unauthorized", "reason": "no_device" })),
                )
                    .into_response();
            }
        }
        FlightModeParam::Auto => {
            if let Viewer::Pilot { id: pilot_id, .. } = v {
                StartTarget::Club { pilot_id }
            } else if let Some((acct, active_mem)) = &acct_session {
                if active_mem.is_some() {
                    return (
                        StatusCode::FORBIDDEN,
                        Json(json!({ "error": "club unavailable" })),
                    )
                        .into_response();
                }
                let Ok(personal_pid) = db.ensure_personal_pilot(&acct.id, now).await else {
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({ "error": "db error" })),
                    )
                        .into_response();
                };
                StartTarget::Personal {
                    pilot_id: personal_pid,
                    account_id: acct.id.clone(),
                }
            } else if dev_ident.is_personal() {
                StartTarget::Personal {
                    pilot_id: dev_ident.id.clone(),
                    account_id: dev_ident.account_id.clone().unwrap_or_default(),
                }
            } else {
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(json!({ "error": "unauthorized", "reason": "no_device" })),
                )
                    .into_response();
            }
        }
    };

    if let Some(raw_vis) = parsed.visibility.as_deref() {
        if let Err(msg) = parse_visibility(Some(raw_vis)) {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response();
        }
    }
    let trail_minutes = match parsed.trail_minutes.as_ref() {
        None => None,
        Some(raw) => match TrailMinutes::from_optional_json_value(raw) {
            Ok(tm) => tm,
            Err(msg) => {
                return (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response();
            }
        },
    };
    let target_pilot_id = match &target {
        StartTarget::Personal { pilot_id, .. } | StartTarget::Club { pilot_id } => {
            pilot_id.as_str()
        }
    };
    // Device-ownership check runs before the verified-email gate (no cross-pilot/cross-mode oracle).
    if dev_pilot_id != target_pilot_id {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "device mismatch" })),
        )
            .into_response();
    }
    let show_name = parsed.show_pilot_name_public.unwrap_or(false);

    let (visibility, start_res) = match target {
        StartTarget::Personal {
            pilot_id,
            account_id,
        } => {
            let visibility =
                match resolve_start_visibility(db, &pilot_id, parsed.visibility.as_deref(), true)
                    .await
                {
                    Ok(v) => v,
                    Err(err) => return err.into_response(),
                };
            let res = db
                .start_personal_flight_atomic(
                    &pilot_id,
                    &account_id,
                    &device_id,
                    &parsed.tail,
                    visibility,
                    show_name,
                    trail_minutes,
                    now,
                )
                .await;
            (visibility, res)
        }
        StartTarget::Club { pilot_id } => {
            if let Some(club_id) = db
                .club_id_for_start_flight(&pilot_id, &device_id, parsed.tail.trim(), now)
                .await
            {
                if db.club_operational(&club_id).await.is_err() {
                    return (
                        StatusCode::FORBIDDEN,
                        Json(json!({ "error": "club unavailable" })),
                    )
                        .into_response();
                }
            }
            let visibility =
                match resolve_start_visibility(db, &pilot_id, parsed.visibility.as_deref(), false)
                    .await
                {
                    Ok(v) => v,
                    Err(err) => return err.into_response(),
                };
            let res = db
                .start_flight_with_trail(
                    &pilot_id,
                    &device_id,
                    parsed.tail.trim(),
                    visibility,
                    show_name,
                    trail_minutes,
                    now,
                )
                .await;
            (visibility, res)
        }
    };

    match start_res {
        Ok(flight_id) => {
            let club_default = match db.club_id_for_flight(&flight_id).await {
                Some(cid) => db
                    .club_trail_minutes_default(&cid)
                    .await
                    .map(TrailMinutes::as_i16)
                    .unwrap_or(DEFAULT_TRAIL_MINUTES),
                None => DEFAULT_TRAIL_MINUTES,
            };
            let raw_override = trail_minutes.map(TrailMinutes::as_i16);
            let effective = TrailMinutes::effective(raw_override, club_default);
            Json(json!({
                "id": flight_id,
                "visibility": visibility.as_str(),
                "showPilotNamePublic": show_name,
                "trailMinutes": raw_override,
                "effectiveTrailMinutes": effective.as_i16(),
            }))
            .into_response()
        }
        Err(StartFlightError::NotCleared { tail, type_code }) => (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": format!("not cleared for {tail} / {type_code}") })),
        )
            .into_response(),
        Err(StartFlightError::NoTail) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "unknown or inactive tail" })),
        )
            .into_response(),
        Err(StartFlightError::InvalidTail) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid tail" })),
        )
            .into_response(),
        Err(StartFlightError::ClubVisibilityRequiresClub) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "club_visibility_requires_club" })),
        )
            .into_response(),
        Err(StartFlightError::AlreadyActive) => (
            StatusCode::CONFLICT,
            Json(json!({ "error": "active flight exists" })),
        )
            .into_response(),
        Err(StartFlightError::DeviceMismatch) => (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "device mismatch" })),
        )
            .into_response(),
        Err(StartFlightError::NoCheckin) => (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "check-in required" })),
        )
            .into_response(),
    }
}

#[derive(Deserialize, Default)]
pub struct PatchFlightBody {
    visibility: Option<String>,
    show_pilot_name_public: Option<bool>,
}

pub async fn patch_club_flight_by_id(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(flight_id): Path<String>,
    Json(body): Json<PatchFlightBody>,
) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let id = match resolve_flight_owner_actor(&state, db, &headers, Some(&flight_id), false).await {
        Ok(pid) => pid,
        Err(e) => return e.into_response(),
    };
    let visibility = match &body.visibility {
        None => None,
        Some(s) => match parse_visibility(Some(s.as_str())) {
            Ok(v) => Some(v),
            Err(msg) => {
                return (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response();
            }
        },
    };
    let Some(existing) = db.get_flight(&flight_id).await else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response();
    };
    if existing.pilot_id != id {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response();
    }
    if visibility == Some(FlightVisibility::Club) && existing.club_id.is_none() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "club_visibility_requires_club" })),
        )
            .into_response();
    }
    if visibility == Some(FlightVisibility::Public)
        && FlightVisibility::parse(&existing.visibility) != Some(FlightVisibility::Public)
    {
        if let Err(err) = ensure_can_set_public_visibility(db, &id).await {
            return err.into_response();
        }
    }
    match db
        .patch_flight(&id, &flight_id, visibility, body.show_pilot_name_public)
        .await
    {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(PatchError::NotFound | PatchError::Forbidden) => {
            (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response()
        }
        Err(PatchError::ClubVisibilityRequiresClub) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "club_visibility_requires_club" })),
        )
            .into_response(),
    }
}

async fn end_club_flight(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(flight_id): Path<String>,
) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let id = match resolve_flight_owner_actor(&state, db, &headers, Some(&flight_id), false).await {
        Ok(pid) => pid,
        Err(e) => return e.into_response(),
    };
    match db.end_flight(&id, &flight_id, now_ms()).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(EndError::NotFound | EndError::Forbidden) => {
            (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response()
        }
        Err(EndError::NotActive) => {
            (StatusCode::CONFLICT, Json(json!({ "error": "not active" }))).into_response()
        }
    }
}

async fn patch_club_flight_trail(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(flight_id): Path<String>,
    body: Bytes,
) -> impl IntoResponse {
    if let Err(status) = super::csrf::exact_json_content_type(&headers) {
        return (status, Json(json!({ "error": "unsupported media type" }))).into_response();
    }
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };

    // Accept either device Bearer token (Android app) or club/account session cookie (web).
    // When authenticated via cookie alone, enforce same-origin/CSRF checks.
    let pilot_id =
        match resolve_flight_owner_actor(&state, db, &headers, Some(&flight_id), true).await {
            Ok(pid) => pid,
            Err(e) => return e.into_response(),
        };

    let parsed: serde_json::Value = match serde_json::from_slice::<serde_json::Value>(&body) {
        Ok(val) => val,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "invalid json" })),
            )
                .into_response();
        }
    };
    let Some(raw_tm) = parsed.get("trailMinutes") else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid trailMinutes" })),
        )
            .into_response();
    };
    let trail_override = match TrailMinutes::from_optional_json_value(raw_tm) {
        Ok(tm) => tm,
        Err(msg) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response();
        }
    };

    match db
        .set_flight_trail_minutes(&pilot_id, &flight_id, trail_override)
        .await
    {
        Ok((override_val, effective)) => Json(json!({
            "ok": true,
            "flightId": flight_id,
            "trailMinutes": override_val.map(TrailMinutes::as_i16),
            "effectiveTrailMinutes": effective.as_i16(),
        }))
        .into_response(),
        Err(FlightTrailError::NotFound | FlightTrailError::Forbidden) => {
            (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response()
        }
        Err(FlightTrailError::NotActive) => {
            (StatusCode::CONFLICT, Json(json!({ "error": "not active" }))).into_response()
        }
        Err(FlightTrailError::Db) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response(),
    }
}

async fn club_map(State(state): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    if require_approved(&v).is_err() {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        )
            .into_response();
    }
    let Some(db) = club_db(&state) else {
        return Json(json!({ "aircraft": [] })).into_response();
    };
    if let Viewer::Pilot { id, .. } = &v {
        match db.pilot_club_id_opt(id).await {
            Ok(Some(club_id)) => {
                if db.club_operational(&club_id).await.is_err() {
                    return (
                        StatusCode::FORBIDDEN,
                        Json(json!({ "error": "club unavailable" })),
                    )
                        .into_response();
                }
            }
            Ok(None) => {
                return (StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" })))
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
    }
    let mut positions: Vec<TailLivePosition> = db.club_map_for_viewer(&v).await;
    let club_id = match &v {
        Viewer::Pilot { id, .. } => db.pilot_club_id_opt(id).await.ok().flatten(),
        _ => None,
    };
    if let Some(cid) = club_id {
        let alerts = super::distress_feed::distress_map_alerts_for_club(db, &cid).await;
        super::distress_feed::attach_distress_to_aircraft(&mut positions, &alerts);
        return Json(json!({
            "aircraft": positions,
            "distressAlerts": super::distress_feed::distress_alerts_json(&alerts),
        }))
        .into_response();
    }
    Json(json!({ "aircraft": positions, "distressAlerts": [] })).into_response()
}

#[derive(Deserialize)]
struct PublicMapQuery {
    #[serde(default)]
    club: Option<String>,
}

async fn resolve_public_map_club(
    db: &ClubDb,
    slug: Option<&str>,
) -> Result<crate::club::db_club_lifecycle::ClubPublicRow, (StatusCode, Json<serde_json::Value>)> {
    let club_id = if let Some(slug) = slug.filter(|s| !s.is_empty()) {
        let Some(club_id) = db.club_id_for_slug_any(slug).await else {
            return Err((StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))));
        };
        club_id
    } else {
        db.default_club_id()
            .await
            .map_err(|_| (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))))?
    };
    let Some(row) = db.club_public_row(&club_id).await else {
        return Err((StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))));
    };
    if row.suspended_at.is_some() {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "club suspended" })),
        ));
    }
    if !ClubDb::is_public_verified(&row) {
        return Err((StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))));
    }
    Ok(row)
}

async fn public_map(
    State(state): State<AppState>,
    method: axum::http::Method,
    uri: axum::http::Uri,
    axum::extract::Query(q): axum::extract::Query<PublicMapQuery>,
) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return Json(json!({ "aircraft": [], "clubName": null, "base": null })).into_response();
    };
    if let Some(resp) = crate::club::slug_redirect::maybe_club_slug_redirect(
        db,
        method.as_str(),
        uri.path(),
        uri.query(),
    )
    .await
    {
        return resp;
    }
    let club_row = match resolve_public_map_club(db, q.club.as_deref()).await {
        Ok(row) => row,
        Err(e) => return e.into_response(),
    };
    let aircraft = db.public_map(&club_row.id).await;
    let base = db.club_base_aerodrome(&club_row.id).await.ok();
    Json(json!({
        "aircraft": aircraft,
        "club": q.club,
        "clubName": club_row.name,
        "base": base,
    }))
    .into_response()
}

async fn admin_map(State(state): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return Json(json!({ "aircraft": [] })).into_response();
    };
    let admin_id = match &v {
        Viewer::Pilot { id, .. } => id.clone(),
        _ => {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "admin only" })),
            )
                .into_response();
        }
    };
    let club_id = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    let mut aircraft = db.admin_map(&admin_id).await;
    let alerts = super::distress_feed::distress_map_alerts_for_club(db, &club_id).await;
    super::distress_feed::attach_distress_to_aircraft(&mut aircraft, &alerts);
    Json(json!({
        "aircraft": aircraft,
        "distressAlerts": super::distress_feed::distress_alerts_json(&alerts),
    }))
    .into_response()
}

async fn admin_map_trails(State(state): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return Json(json!({ "trails": [] })).into_response();
    };
    let admin_id = match &v {
        Viewer::Pilot { id, .. } => id.clone(),
        _ => {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "admin only" })),
            )
                .into_response();
        }
    };
    if require_club_admin_scope(db, &v).await.is_err() {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin only" })),
        )
            .into_response();
    }
    let positions = db.admin_map(&admin_id).await;
    let trails = db.trails_for_positions(&positions).await;
    Json(json!({ "trails": trails })).into_response()
}

#[derive(Deserialize)]
struct AdminTailsBody {
    tails: Vec<String>,
}

async fn get_admin_map_tails(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return Json(json!({ "tails": [] })).into_response();
    };
    let Ok(_club_id) = require_club_admin_scope(db, &v).await else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin only" })),
        )
            .into_response();
    };
    let Viewer::Pilot { id, .. } = v else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin only" })),
        )
            .into_response();
    };
    let tails = db.admin_map_tails(&id).await;
    Json(json!({ "tails": tails })).into_response()
}

async fn put_admin_map_tails(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<AdminTailsBody>,
) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let Ok(_club_id) = require_club_admin_scope(db, &v).await else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin only" })),
        )
            .into_response();
    };
    let Viewer::Pilot { id, .. } = v else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin only" })),
        )
            .into_response();
    };
    match db.set_admin_map_tails(&id, &body.tails).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response(),
    }
}

/// Resolves the viewer for `/api/flights/{id}/{fixes,gpx,stream}`.
/// Preserves club `viewer()` semantics for club flights, while also permitting the owner
/// of a club-less (personal) flight via `fv_account_session` or personal device Bearer token.
async fn resolve_flight_reader_viewer(
    state: &AppState,
    db: &ClubDb,
    headers: &HeaderMap,
    flight_id: &str,
) -> Viewer {
    if let Ok(actor_pid) =
        resolve_flight_owner_actor(state, db, headers, Some(flight_id), false).await
    {
        if let Some(flight) = db.get_flight(flight_id).await {
            if flight.club_id.is_none()
                && flight.aircraft_id.is_none()
                && flight.pilot_id == actor_pid
            {
                return Viewer::Pilot {
                    id: actor_pid,
                    status: PilotStatus::Approved,
                    role: crate::club::visibility::PilotRole::Pilot,
                };
            }
        }
    }
    viewer(state, headers).await
}

/// Fixes for a flight the caller may already read. `None` when the club database is off,
/// the flight does not exist, or [`ClubDb::flight_visible_to`] hides it (club-less flights
/// are owner-only, which is a 404 so the id does not leak).
pub(crate) async fn visible_flight_fixes(
    state: &AppState,
    headers: &HeaderMap,
    flight_id: &str,
) -> Option<Vec<crate::live::LiveFix>> {
    let db = club_db(state)?;
    let v = resolve_flight_reader_viewer(state, db, headers, flight_id).await;
    db.flight_visible_to(&v, flight_id).await?;
    Some(db.fixes_for_flight(flight_id).await)
}

async fn club_flight_fixes(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(flight_id): Path<String>,
) -> impl IntoResponse {
    if club_db(&state).is_none() {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    }
    let Some(fixes) = visible_flight_fixes(&state, &headers, &flight_id).await else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response();
    };
    Json(json!({ "fixes": fixes })).into_response()
}

async fn club_flight_gpx(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(flight_id): Path<String>,
) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let v = resolve_flight_reader_viewer(&state, db, &headers, &flight_id).await;
    let Some(flight) = db.flight_visible_to(&v, &flight_id).await else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response();
    };
    let fixes = db.fixes_for_flight(&flight_id).await;
    let gpx = super::gpx_track::fixes_to_gpx(&flight.tail, &fixes);
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/gpx+xml")],
        gpx,
    )
        .into_response()
}

pub(crate) async fn club_flight_stream(
    State(state): State<AppState>,
    headers: HeaderMap,
    client_ip: ClientIp,
    Path(flight_id): Path<String>,
) -> impl IntoResponse {
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if !state
        .share_lookup_throttle
        .allow_up_to(&client_ip.0, now_secs, 30)
    {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({ "error": "rate limited" })),
        )
            .into_response();
    }
    let Some(sse_guard) = state.sse_limiter.try_admit(&client_ip.0) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "too many streams" })),
        )
            .into_response();
    };
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let v = resolve_flight_reader_viewer(&state, db, &headers, &flight_id).await;
    if db.flight_visible_to(&v, &flight_id).await.is_none() {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response();
    }
    let db = state.club.clone().unwrap();
    let viewer = v;
    let flight_id_capture = flight_id.clone();
    let flight_club_id = db.club_id_for_flight(&flight_id).await;
    let pilot_sess = parse_session_cookie(&headers);
    let acct_sess = auth::parse_account_session_cookie(&headers);
    let bearer_tok = bearer_token(&headers);
    let backfill: Vec<_> = db.fixes_for_flight(&flight_id).await;
    let idle_ms = super::sse_limit::SSE_IDLE_MS;
    let stream = stream::iter(backfill.into_iter().enumerate().map(move |(i, fix)| {
        Ok::<Event, Infallible>(Event::default().id(i.to_string()).json_data(fix).unwrap())
    }))
    .chain(stream::unfold(
        (
            db,
            flight_id_capture,
            viewer,
            0_i64,
            tokio::time::Instant::now(),
            sse_guard,
            flight_club_id,
            pilot_sess,
            acct_sess,
            bearer_tok,
            0_u32,
        ),
        #[allow(clippy::question_mark)]
        move |(
            db,
            fid,
            viewer,
            mut last_t,
            mut idle_since,
            _sse_guard,
            flight_club,
            pilot_sess,
            acct_sess,
            bearer_tok,
            mut ticks,
        )| async move {
            tokio::time::sleep(Duration::from_millis(500)).await;
            ticks = ticks.wrapping_add(1);
            if ticks.is_multiple_of(10) {
                let now = now_ms();
                if let Some(ref cid) = flight_club {
                    if db.club_operational(cid).await.is_err() {
                        return None;
                    }
                } else if let Viewer::Pilot { ref id, .. } = viewer {
                    if db
                        .pilot_identity(id)
                        .await
                        .is_none_or(|ident| ident.account_suspended)
                    {
                        return None;
                    }
                }
                if let Some(ref tok) = bearer_tok {
                    let Some(dev_id) = db.resolve_device_token(tok).await else {
                        return None;
                    };
                    if db.device_account_suspended(&dev_id).await {
                        return None;
                    }
                } else if let Some(ref acct) = acct_sess {
                    let Some((_, active_mem)) = db.account_from_session(acct, now).await else {
                        return None;
                    };
                    if flight_club.is_some() {
                        if let Some(mem_id) = active_mem {
                            let Some(pilot) = db.pilot_for_active_membership(&mem_id).await else {
                                return None;
                            };
                            if db.club_operational(&pilot.club_id).await.is_err() {
                                return None;
                            }
                            if let Some((_, mem_status)) =
                                db.membership_in_club(&pilot.id, &pilot.club_id).await
                            {
                                if !crate::club::membership_status::MembershipStatus::parse(
                                    &mem_status,
                                )
                                .allows_club_api()
                                {
                                    return None;
                                }
                            } else {
                                return None;
                            }
                        } else if pilot_sess.is_some() {
                            return None;
                        }
                    }
                } else if let Some(ref ps) = pilot_sess {
                    let Some(pilot) = db.pilot_from_session(ps, now).await else {
                        return None;
                    };
                    if let Some((_, mem_status)) =
                        db.membership_in_club(&pilot.id, &pilot.club_id).await
                    {
                        if !crate::club::membership_status::MembershipStatus::parse(&mem_status)
                            .allows_club_api()
                        {
                            return None;
                        }
                    }
                }
            }
            if db.flight_visible_to(&viewer, &fid).await.is_none() {
                return None;
            }
            let fresh = db.fixes_for_flight_since(&fid, last_t).await;
            if fresh.is_empty() {
                if idle_since.elapsed() > Duration::from_millis(idle_ms) {
                    return None;
                }
            } else {
                idle_since = tokio::time::Instant::now();
                if let Some(t) = fresh.last().map(|f| f.t) {
                    last_t = t;
                }
            }
            let event = if fresh.is_empty() {
                Event::default().comment("ping")
            } else {
                Event::default()
                    .json_data(json!({ "fixes": fresh }))
                    .unwrap()
            };
            Some((
                Ok(event),
                (
                    db,
                    fid,
                    viewer,
                    last_t,
                    idle_since,
                    _sse_guard,
                    flight_club,
                    pilot_sess,
                    acct_sess,
                    bearer_tok,
                    ticks,
                ),
            ))
        },
    ));
    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

#[derive(Deserialize, Default)]
pub(crate) struct ModeQuery {
    #[serde(default)]
    mode: Option<String>,
}

async fn my_flights(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ModeQuery>,
) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return Json(json!({ "flights": [] })).into_response();
    };
    let mode = match parse_mode_param(q.mode.as_deref()) {
        Ok(m) => m,
        Err(msg) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response();
        }
    };
    if headers.contains_key(header::AUTHORIZATION) {
        let id = match resolve_flight_owner_actor(&state, db, &headers, None, false).await {
            Ok(pid) => pid,
            Err(e) => return e.into_response(),
        };
        return Json(json!({ "flights": db.list_my_flights(&id).await })).into_response();
    }
    let now = now_ms();
    if mode == FlightModeParam::Personal {
        let Some(acct_sess) = auth::parse_account_session_cookie(&headers) else {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "unauthorized" })),
            )
                .into_response();
        };
        let Some((acct, _)) = db.account_from_session(&acct_sess, now).await else {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "unauthorized" })),
            )
                .into_response();
        };
        let flights = match db.personal_pilot_id_for_account(&acct.id).await {
            Some(pid) => db.list_my_flights(&pid).await,
            None => Vec::new(),
        };
        return Json(json!({ "flights": flights })).into_response();
    }
    let v = viewer(&state, &headers).await;
    if let Viewer::Pilot { id, .. } = v {
        return Json(json!({ "flights": db.list_my_flights(&id).await })).into_response();
    }
    if mode == FlightModeParam::Auto {
        if let Some(acct_sess) = auth::parse_account_session_cookie(&headers) {
            if let Some((acct, None)) = db.account_from_session(&acct_sess, now).await {
                let flights = match db.personal_pilot_id_for_account(&acct.id).await {
                    Some(pid) => db.list_my_flights(&pid).await,
                    None => Vec::new(),
                };
                return Json(json!({ "flights": flights })).into_response();
            }
        }
    }
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": "unauthorized" })),
    )
        .into_response()
}

async fn delete_my_flight(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(flight_id): Path<String>,
) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let id = match resolve_flight_owner_actor(&state, db, &headers, Some(&flight_id), false).await {
        Ok(pid) => pid,
        Err(e) => return e.into_response(),
    };
    match db.delete_my_flight(&id, &flight_id).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(DeleteError::NotFound | DeleteError::Forbidden) => {
            (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response()
        }
        Err(DeleteError::Db(_)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response(),
    }
}

// --- admin ---
#[derive(Deserialize)]
struct TypeBody {
    code: String,
}

async fn list_types(State(state): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return Json(json!({ "types": [] })).into_response();
    };
    let club = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    Json(json!({ "types": db.list_types(&club).await })).into_response()
}

async fn admin_add_type(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<TypeBody>,
) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let club = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    match db.upsert_type(&club, body.code.trim()).await {
        Ok(id) => Json(json!({ "id": id })).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct AircraftBody {
    tail: String,
    #[serde(rename = "type")]
    type_code: String,
    #[serde(default = "default_true")]
    active: bool,
}

fn default_true() -> bool {
    true
}

async fn list_aircraft(State(state): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return Json(json!({ "aircraft": [] })).into_response();
    };
    let club = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    Json(json!({ "aircraft": db.list_aircraft(&club).await })).into_response()
}

async fn admin_add_aircraft(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<AircraftBody>,
) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let club = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    match db
        .upsert_aircraft(&club, body.tail.trim(), body.type_code.trim(), body.active)
        .await
    {
        Ok(id) => Json(json!({ "id": id })).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response(),
    }
}

async fn list_pilots_admin(State(state): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return Json(json!({ "pilots": [] })).into_response();
    };
    let club_id = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    Json(json!({ "pilots": db.list_all_pilots(&club_id).await })).into_response()
}

async fn admin_pending(State(state): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return Json(json!({ "pilots": [] })).into_response();
    };
    let club_id = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    Json(json!({ "pilots": db.list_pending_pilots(&club_id).await })).into_response()
}

#[derive(Deserialize, Default)]
struct ApprovePilotBody {
    #[serde(default)]
    checkout: Option<ApprovePilotCheckout>,
}

async fn admin_approve(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(pilot_id): Path<String>,
    Json(body): Json<ApprovePilotBody>,
) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Viewer::Pilot { id: admin_id, .. } = v else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin only" })),
        )
            .into_response();
    };
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    if let Err(e) = admin_may_act_on_pilot(db, &admin_id, &pilot_id).await {
        return e.into_response();
    }
    let checkout = body.checkout;
    match db
        .approve_pilot_with_checkout(&admin_id, &pilot_id, checkout)
        .await
    {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct CheckoutBody {
    pilot_id: String,
    #[serde(rename = "type")]
    type_code: String,
    tail: Option<String>,
    expires_at: Option<i64>,
}

async fn list_checkouts_admin(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return Json(json!({ "checkouts": [] })).into_response();
    };
    let club_id = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    Json(json!({ "checkouts": db.list_checkouts(&club_id).await })).into_response()
}

async fn admin_checkout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<CheckoutBody>,
) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let Ok(_club_id) = require_club_admin_scope(db, &v).await else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin only" })),
        )
            .into_response();
    };
    let Viewer::Pilot { id: admin_id, .. } = v else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin only" })),
        )
            .into_response();
    };
    if admin_may_act_on_pilot(db, &admin_id, &body.pilot_id)
        .await
        .is_err()
    {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))).into_response();
    }
    match db
        .add_checkout(
            &body.pilot_id,
            &body.type_code,
            body.tail.as_deref(),
            body.expires_at,
        )
        .await
    {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(CheckoutError::UnknownTail) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "unknown tail; type is derived from the aircraft tail" })),
        )
            .into_response(),
        Err(CheckoutError::UnknownType) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "unknown aircraft type" })),
        )
            .into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response(),
    }
}

async fn admin_delete_checkout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(checkout_id): Path<String>,
) -> impl IntoResponse {
    if let Err(status) = super::csrf::cookie_post_allowed(&headers) {
        return (status, Json(json!({ "error": "csrf" }))).into_response();
    }
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let club_id = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    let Viewer::Pilot { id: admin_id, .. } = v else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin only" })),
        )
            .into_response();
    };
    match db
        .revoke_checkout(&club_id, &admin_id, &checkout_id, now_ms())
        .await
    {
        Ok(true) => Json(json!({ "ok": true })).into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct AccessRequestBody {
    tail: String,
    #[serde(rename = "typeId")]
    type_id: Option<String>,
    #[serde(rename = "newTypeName")]
    new_type_name: Option<String>,
}

async fn me_access_requests(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Viewer::Pilot { id, .. } = v else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        )
            .into_response();
    };
    let Some(db) = club_db(&state) else {
        return Json(json!({ "requests": [] })).into_response();
    };
    Json(json!({ "requests": db.list_pilot_access_requests(&id).await })).into_response()
}

async fn me_access_requests_stream(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Viewer::Pilot { id, .. } = v else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        )
            .into_response();
    };
    let Some(db) = club_db(&state).cloned() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let pilot_id = id;
    let stream = stream::unfold(0u64, move |_| {
        let db = db.clone();
        let pid = pilot_id.clone();
        async move {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let rows = db.list_pilot_access_requests(&pid).await;
            let payload = serde_json::to_string(&json!({ "requests": rows })).ok()?;
            Some((Ok::<_, Infallible>(Event::default().data(payload)), 0u64))
        }
    });
    Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(2)))
        .into_response()
}

async fn post_access_request(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<AccessRequestBody>,
) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Viewer::Pilot { id, .. } = v else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        )
            .into_response();
    };
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    match db
        .create_access_request(
            &id,
            &body.tail,
            body.type_id.as_deref(),
            body.new_type_name.as_deref(),
            now_ms(),
        )
        .await
    {
        Ok(req_id) => Json(json!({ "ok": true, "id": req_id })).into_response(),
        Err(err) => {
            let status = match err {
                AccessRequestError::NoCheckin => StatusCode::FORBIDDEN,
                AccessRequestError::InvalidTail | AccessRequestError::MissingType => {
                    StatusCode::BAD_REQUEST
                }
                _ => StatusCode::CONFLICT,
            };
            (status, Json(json!({ "error": err.message() }))).into_response()
        }
    }
}

async fn admin_pending_counts(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return Json(json!({ "pilots": 0, "accessRequests": 0 })).into_response();
    };
    let club_id = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    let AdminPendingCounts {
        pilots,
        access_requests,
    } = db.admin_pending_counts(&club_id).await;
    Json(json!({ "pilots": pilots, "accessRequests": access_requests })).into_response()
}

async fn admin_list_access_requests(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<AccessRequestQuery>,
) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return Json(json!({ "requests": [] })).into_response();
    };
    let club_id = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    let requests = db
        .list_admin_access_requests(&club_id, q.status.as_deref())
        .await;
    Json(json!({ "requests": requests })).into_response()
}

#[derive(Deserialize, Default)]
struct AccessRequestQuery {
    status: Option<String>,
}

#[derive(Deserialize, Default)]
struct DecideAccessBody {
    #[serde(default)]
    expires_at: Option<i64>,
    #[serde(default)]
    reason: Option<String>,
}

async fn admin_approve_access(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<DecideAccessBody>>,
) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let Ok(_club_id) = require_club_admin_scope(db, &v).await else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin only" })),
        )
            .into_response();
    };
    let Viewer::Pilot { id: admin_id, .. } = v else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin only" })),
        )
            .into_response();
    };
    let expires = body.as_ref().and_then(|Json(b)| b.expires_at);
    match db
        .approve_access_request(&admin_id, &id, expires, now_ms())
        .await
    {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.message() })),
        )
            .into_response(),
    }
}

async fn admin_reject_access(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<DecideAccessBody>,
) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let Ok(_club_id) = require_club_admin_scope(db, &v).await else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin only" })),
        )
            .into_response();
    };
    let Viewer::Pilot { id: admin_id, .. } = v else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin only" })),
        )
            .into_response();
    };
    let reason = body.reason.unwrap_or_else(|| "rejected".to_string());
    match db
        .reject_access_request(&admin_id, &id, &reason, now_ms())
        .await
    {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.message() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct DeviceBody {
    #[serde(default)]
    label: String,
    #[serde(default)]
    model: Option<String>,
    #[serde(rename = "installId", default)]
    install_id: Option<String>,
    #[serde(default)]
    mode: Option<String>,
}

enum DeviceOwnerResolution {
    Pilot(String),
    NoPersonalPilotYet,
    NoSession,
}

async fn resolve_device_owner_pilot(
    state: &AppState,
    db: &ClubDb,
    headers: &HeaderMap,
    mode: FlightModeParam,
    create_personal: bool,
) -> Result<DeviceOwnerResolution, (StatusCode, Json<serde_json::Value>)> {
    let now = now_ms();
    let acct_session = match auth::parse_account_session_cookie(headers) {
        Some(sess) => db.account_from_session(&sess, now).await,
        None => None,
    };
    match mode {
        FlightModeParam::Personal => {
            let Some((acct, _)) = acct_session else {
                return Ok(DeviceOwnerResolution::NoSession);
            };
            if create_personal {
                let pid = db.ensure_personal_pilot(&acct.id, now).await.map_err(|_| {
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({ "error": "db error" })),
                    )
                })?;
                Ok(DeviceOwnerResolution::Pilot(pid))
            } else {
                match db.personal_pilot_id_for_account(&acct.id).await {
                    Some(pid) => Ok(DeviceOwnerResolution::Pilot(pid)),
                    None => Ok(DeviceOwnerResolution::NoPersonalPilotYet),
                }
            }
        }
        FlightModeParam::Club => {
            let v = viewer(state, headers).await;
            if let Viewer::Pilot { id, .. } = v {
                return Ok(DeviceOwnerResolution::Pilot(id));
            }
            if acct_session.as_ref().is_some_and(|(_, m)| m.is_some()) {
                return Err((
                    StatusCode::FORBIDDEN,
                    Json(json!({ "error": "club unavailable" })),
                ));
            }
            Ok(DeviceOwnerResolution::NoSession)
        }
        FlightModeParam::Auto => {
            let v = viewer(state, headers).await;
            if let Viewer::Pilot { id, .. } = v {
                return Ok(DeviceOwnerResolution::Pilot(id));
            }
            if let Some((acct, active_mem)) = acct_session {
                if active_mem.is_some() {
                    return Err((
                        StatusCode::FORBIDDEN,
                        Json(json!({ "error": "club unavailable" })),
                    ));
                }
                if create_personal {
                    let pid = db.ensure_personal_pilot(&acct.id, now).await.map_err(|_| {
                        (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            Json(json!({ "error": "db error" })),
                        )
                    })?;
                    return Ok(DeviceOwnerResolution::Pilot(pid));
                }
                return match db.personal_pilot_id_for_account(&acct.id).await {
                    Some(pid) => Ok(DeviceOwnerResolution::Pilot(pid)),
                    None => Ok(DeviceOwnerResolution::NoPersonalPilotYet),
                };
            }
            Ok(DeviceOwnerResolution::NoSession)
        }
    }
}

async fn create_device_for_pilot(
    state: &AppState,
    db: &ClubDb,
    client_ip: &ClientIp,
    pilot_id: &str,
    body: DeviceBody,
    log_route: &'static str,
) -> axum::response::Response {
    if !state
        .device_register_throttle
        .allow(&client_ip.0, crate::now_secs())
    {
        crate::club::checkin::log_reason(log_route, "rate_limited");
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({
                "error": "rate_limited",
                "reason": "rate_limited",
                "message": "Hiciste demasiados intentos. Espera un momento y vuelve a intentarlo.",
            })),
        )
            .into_response();
    }
    if let Some(install_id) = body
        .install_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let label = body.label.trim();
        match db
            .register_device_for_install(pilot_id, label, body.model.as_deref(), install_id)
            .await
        {
            Ok(reg) => return Json(reg).into_response(),
            Err(DeviceRegisterError::CapExceeded) => {
                crate::club::checkin::log_reason(log_route, "device_cap");
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "error": "device_cap",
                        "reason": "device_cap",
                        "message": format!(
                            "Llegaste al máximo de {MAX_DEVICES_PER_PILOT} dispositivos. Elimina uno antes de agregar otro."
                        ),
                    })),
                )
                    .into_response();
            }
            Err(DeviceRegisterError::InvalidInstallId) => {
                crate::club::checkin::log_reason(log_route, "invalid_install_id");
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({
                        "error": "invalid_install_id",
                        "reason": "invalid_install_id",
                        "message": "El identificador de instalación no es válido. Reinstala la app e inténtalo de nuevo.",
                    })),
                )
                    .into_response();
            }
            Err(DeviceRegisterError::Db) => {
                crate::club::checkin::log_reason(log_route, "db_error");
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({
                        "error": "db_error",
                        "reason": "db_error",
                        "message": "No pudimos guardar el dispositivo. Inténtalo de nuevo.",
                    })),
                )
                    .into_response();
            }
        }
    }
    match db.create_device(pilot_id, body.label.trim()).await {
        Ok((device_id, token)) => Json(json!({
            "id": device_id,
            "token": token,
            "label": body.label,
        }))
        .into_response(),
        Err(_) => {
            crate::club::checkin::log_reason(log_route, "db_error");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({
                    "error": "db_error",
                    "reason": "db_error",
                    "message": "No pudimos crear el dispositivo. Inténtalo de nuevo.",
                })),
            )
                .into_response()
        }
    }
}

async fn create_device(
    State(state): State<AppState>,
    headers: HeaderMap,
    client_ip: ClientIp,
    Json(body): Json<DeviceBody>,
) -> impl IntoResponse {
    let mode = match parse_mode_param(body.mode.as_deref()) {
        Ok(m) => m,
        Err(msg) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response();
        }
    };
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let pilot_id = match resolve_device_owner_pilot(&state, db, &headers, mode, true).await {
        Ok(DeviceOwnerResolution::Pilot(id)) => id,
        Ok(DeviceOwnerResolution::NoSession | DeviceOwnerResolution::NoPersonalPilotYet) => {
            // If no session, return a no-op response (app swallows errors in _restore)
            crate::club::checkin::log_reason("api/me/devices", "no_session");
            return (StatusCode::OK, Json(json!({ "ok": true, "ignored": true }))).into_response();
        }
        Err(e) => return e.into_response(),
    };
    create_device_for_pilot(&state, db, &client_ip, &pilot_id, body, "api/me/devices").await
}

pub(crate) async fn create_account_device(
    State(state): State<AppState>,
    headers: HeaderMap,
    client_ip: ClientIp,
    Json(body): Json<DeviceBody>,
) -> impl IntoResponse {
    if let Err(status) = super::csrf::cookie_post_allowed(&headers) {
        return (status, Json(json!({ "error": "csrf" }))).into_response();
    }
    let mode = match parse_mode_param(body.mode.as_deref()) {
        Ok(m) => m,
        Err(msg) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response();
        }
    };
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let pilot_id = match resolve_device_owner_pilot(&state, db, &headers, mode, true).await {
        Ok(DeviceOwnerResolution::Pilot(id)) => id,
        Ok(DeviceOwnerResolution::NoSession | DeviceOwnerResolution::NoPersonalPilotYet) => {
            crate::club::checkin::log_reason("api/account/devices", "no_session");
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "unauthorized" })),
            )
                .into_response();
        }
        Err(e) => return e.into_response(),
    };
    create_device_for_pilot(
        &state,
        db,
        &client_ip,
        &pilot_id,
        body,
        "api/account/devices",
    )
    .await
}

async fn delete_device(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ModeQuery>,
    Path(install_or_id): Path<String>,
) -> impl IntoResponse {
    let mode = match parse_mode_param(q.mode.as_deref()) {
        Ok(m) => m,
        Err(msg) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response();
        }
    };
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let id = if mode == FlightModeParam::Personal {
        match resolve_device_owner_pilot(&state, db, &headers, mode, false).await {
            Ok(DeviceOwnerResolution::Pilot(pid)) => pid,
            Ok(DeviceOwnerResolution::NoPersonalPilotYet) => {
                return (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" })))
                    .into_response();
            }
            Ok(DeviceOwnerResolution::NoSession) => {
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(json!({ "error": "unauthorized" })),
                )
                    .into_response();
            }
            Err(e) => return e.into_response(),
        }
    } else {
        let v = viewer(&state, &headers).await;
        match v {
            Viewer::Pilot {
                id,
                status: PilotStatus::Approved,
                ..
            } => id,
            Viewer::Pilot { .. } => {
                crate::club::checkin::log_reason("api/me/devices", "not_approved");
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(json!({
                        "error": "unauthorized",
                        "reason": "not_approved",
                        "message": "Necesitas que el club apruebe tu cuenta para administrar dispositivos.",
                    })),
                )
                    .into_response();
            }
            Viewer::Anonymous => {
                if mode == FlightModeParam::Auto {
                    match resolve_device_owner_pilot(&state, db, &headers, mode, false).await {
                        Ok(DeviceOwnerResolution::Pilot(pid)) => pid,
                        Ok(DeviceOwnerResolution::NoPersonalPilotYet) => {
                            return (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" })))
                                .into_response();
                        }
                        Ok(DeviceOwnerResolution::NoSession) => {
                            crate::club::checkin::log_reason("api/me/devices", "not_approved");
                            return (
                                StatusCode::UNAUTHORIZED,
                                Json(json!({
                                    "error": "unauthorized",
                                    "reason": "not_approved",
                                    "message": "Necesitas que el club apruebe tu cuenta para administrar dispositivos.",
                                })),
                            )
                                .into_response();
                        }
                        Err(e) => return e.into_response(),
                    }
                } else {
                    crate::club::checkin::log_reason("api/me/devices", "not_approved");
                    return (
                        StatusCode::UNAUTHORIZED,
                        Json(json!({
                            "error": "unauthorized",
                            "reason": "not_approved",
                            "message": "Necesitas que el club apruebe tu cuenta para administrar dispositivos.",
                        })),
                    )
                        .into_response();
                }
            }
        }
    };
    let revoked = db
        .revoke_device_by_install(&id, &install_or_id)
        .await
        .unwrap_or(false)
        || db
            .revoke_device_by_id(&id, &install_or_id)
            .await
            .unwrap_or(false);
    if revoked {
        Json(json!({ "ok": true })).into_response()
    } else {
        (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response()
    }
}

async fn list_devices(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ModeQuery>,
) -> impl IntoResponse {
    let mode = match parse_mode_param(q.mode.as_deref()) {
        Ok(m) => m,
        Err(msg) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response();
        }
    };
    let Some(db) = club_db(&state) else {
        return Json(json!({ "devices": [] })).into_response();
    };
    match resolve_device_owner_pilot(&state, db, &headers, mode, false).await {
        Ok(DeviceOwnerResolution::Pilot(id)) => {
            Json(json!({ "devices": db.list_my_devices(&id).await })).into_response()
        }
        Ok(DeviceOwnerResolution::NoPersonalPilotYet) => {
            Json(json!({ "devices": [] })).into_response()
        }
        Ok(DeviceOwnerResolution::NoSession) => {
            crate::club::checkin::log_reason("api/me/devices", "no_session");
            (
                StatusCode::UNAUTHORIZED,
                Json(json!({
                    "error": "unauthorized",
                    "reason": "no_session",
                    "message": "Inicia sesión para ver tus dispositivos.",
                })),
            )
                .into_response()
        }
        Err(e) => e.into_response(),
    }
}

pub(crate) async fn list_account_devices(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ModeQuery>,
) -> impl IntoResponse {
    list_devices(State(state), headers, Query(q)).await
}

fn expires_at_iso_utc(ms: i64) -> Option<String> {
    let secs = ms.div_euclid(1000);
    let nanos = (ms.rem_euclid(1000) * 1_000_000) as u32;
    let dt = time::OffsetDateTime::from_unix_timestamp(secs).ok()?;
    let dt = if nanos == 0 {
        dt
    } else {
        dt.replace_nanosecond(nanos).ok()?
    };
    dt.format(&time::format_description::well_known::Rfc3339)
        .ok()
}

type KioskAdminErr = (StatusCode, Json<serde_json::Value>);

/// Club-screen APIs require an authenticated club admin (or platform superadmin)
/// via the normal account/club session, scoped to the session's active club.
async fn require_kiosk_admin(
    state: &AppState,
    db: &ClubDb,
    headers: &HeaderMap,
) -> Result<(String, String), KioskAdminErr> {
    let v = viewer(state, headers).await;
    let club_id = require_club_admin_scope(db, &v).await?;
    let Viewer::Pilot { id: admin_id, .. } = v else {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "admin only" })),
        ));
    };
    Ok((club_id, admin_id))
}

async fn kiosk_admin_still_valid(
    db: &ClubDb,
    club_id: &str,
    acct_sess: Option<&str>,
    club_sess: Option<&str>,
) -> bool {
    let now = now_ms();
    let mut pilot = None;
    if let Some(s) = acct_sess {
        if let Some((_, Some(mem_id))) = db.account_from_session(s, now).await {
            if let Some(p) = db.pilot_for_active_membership(&mem_id).await {
                if db.club_operational(&p.club_id).await.is_ok() {
                    pilot = Some(p);
                }
            }
        }
    }
    if pilot.is_none() {
        if let Some(s) = club_sess {
            pilot = db.pilot_from_session(s, now).await;
        }
    }
    let Some(p) = pilot else {
        return false;
    };
    if p.club_id != club_id {
        return false;
    }
    let v = db.viewer_from_pilot_row(&p).await;
    require_club_admin_scope(db, &v)
        .await
        .is_ok_and(|cid| cid == club_id)
}

#[derive(Deserialize)]
struct CheckinBody {
    token: String,
    #[serde(rename = "deviceId", default)]
    device_id: Option<String>,
    #[serde(rename = "installId", default)]
    install_id: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    model: Option<String>,
}

async fn post_checkin(
    State(state): State<AppState>,
    headers: HeaderMap,
    client_ip: ClientIp,
    Json(body): Json<CheckinBody>,
) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let now = now_ms();
    let token = body.token.trim();

    // Handoff and QR tokens both name their club.
    let target_club = if crate::club::checkin::is_handoff_token(token) {
        crate::club::checkin::parse_handoff_token_club_id(token)
    } else {
        crate::club::checkin::parse_checkin_token_club_id(token)
    };

    let acct_session = match auth::parse_account_session_cookie(&headers) {
        Some(sess) => db.account_from_session(&sess, now).await,
        None => None,
    };

    let bearer = bearer_token(&headers);
    let mut pilot_id: Option<String> = None;
    let mut device_id: Option<String> = None;
    let mut bearer_device_id: Option<String> = None;
    let mut bearer_pilot_id: Option<String> = None;

    // Try to get device from bearer token first
    if let Some(tok) = bearer.as_deref() {
        if let Some(dev) = db.resolve_device_token(tok).await {
            if db.device_account_suspended(&dev).await {
                return checkin_reason(StatusCode::UNAUTHORIZED, "no_device");
            }
            if let Some(dpid) = db.device_pilot_id(&dev).await {
                if let Some((acct, _)) = &acct_session {
                    if let Some(ident) = db.pilot_identity(&dpid).await {
                        if ident.account_id.as_deref() != Some(acct.id.as_str()) {
                            return checkin_reason(StatusCode::FORBIDDEN, "invalid_device");
                        }
                    }
                }
                device_id = Some(dev.clone());
                bearer_device_id = Some(dev);
                pilot_id = Some(dpid.clone());
                bearer_pilot_id = Some(dpid);
            }
        }
    }

    // If no device found, try to get pilot from session (including guest sessions)
    if pilot_id.is_none() {
        let v = viewer(&state, &headers).await;
        if let Viewer::Pilot { id, .. } = v {
            pilot_id = Some(id);
        }
    }

    // Account session with no active club (or whose active club differs): resolve active
    // membership in the target QR/handoff club explicitly without silent club creation.
    if pilot_id.is_none() {
        if let Some((acct, _)) = &acct_session {
            let Some(club_id) = target_club.as_deref() else {
                return checkin_reason(StatusCode::BAD_REQUEST, "format");
            };
            if db.club_operational(club_id).await.is_err() {
                return checkin_reason(StatusCode::FORBIDDEN, "club_unavailable");
            }
            let Some(target_pilot) = db.active_club_pilot_for_account(&acct.id, club_id).await
            else {
                return checkin_reason(StatusCode::FORBIDDEN, "club_mismatch");
            };
            pilot_id = Some(target_pilot.id);
        }
    }

    // A session may name its device without a bearer; only accept it when it owns the device.
    if device_id.is_none() {
        if let (Some(pilot), Some(dev)) = (
            pilot_id.as_deref(),
            body.device_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
        ) {
            if db.device_pilot_id(dev).await.as_deref() == Some(pilot) {
                device_id = Some(dev.to_string());
            }
        }
    }

    let Some(pilot_id) = pilot_id else {
        return checkin_reason(StatusCode::UNAUTHORIZED, "no_device");
    };

    if let Some(club_id) = &target_club {
        if db.club_operational(club_id).await.is_err() {
            return checkin_reason(StatusCode::FORBIDDEN, "club_unavailable");
        }
    }

    // Validate device ownership if we have both device and pilot
    if let Some(dev) = &device_id {
        if db.device_pilot_id(dev).await.as_deref() != Some(pilot_id.as_str()) {
            return checkin_reason(StatusCode::FORBIDDEN, "invalid_device");
        }
    }

    match db
        .submit_checkin(&pilot_id, device_id.as_deref(), token, now)
        .await
    {
        Ok(record) => {
            let Some(expires_at) = expires_at_iso_utc(record.expires_at) else {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": "timestamp format" })),
                )
                    .into_response();
            };

            // Get effective pilot status to include in response
            let effective_pilot_id = &record.pilot_id;
            let pilot_status: String = db
                .pilot_status(effective_pilot_id)
                .await
                .unwrap_or_else(|_| "pending".to_string());
            let needs_signup = pilot_status == "guest";
            let mut response = json!({
                "ok": true,
                "id": record.id,
                "expiresAt": expires_at,
                "status": pilot_status,
                "needsSignup": needs_signup,
                "pilotId": effective_pilot_id,
                "clubId": record.club_id,
            });

            // Mint or reuse a device for `effective_pilot_id` when no bearer was sent OR when
            // multi-club check-in resolved a different club's pilot row (never rebinding old devices).
            let switched_pilot = bearer_pilot_id
                .as_deref()
                .is_some_and(|bp| bp != effective_pilot_id.as_str());
            if bearer.is_none() || switched_pilot {
                let mut install_id = body
                    .install_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let mut label = body
                    .label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let mut model = body.model.clone();
                if install_id.is_none() && switched_pilot {
                    if let Some(ref bdev) = bearer_device_id {
                        if let Some((iid, lbl, mdl)) = db.device_install_meta(bdev).await {
                            install_id = iid;
                            if label.is_none() && !lbl.trim().is_empty() {
                                label = Some(lbl);
                            }
                            if model.is_none() {
                                model = mdl;
                            }
                        }
                    }
                }

                if let Some(iid) = install_id {
                    if state
                        .device_register_throttle
                        .allow(&client_ip.0, crate::now_secs())
                    {
                        let lbl = label.as_deref().unwrap_or("checkin");
                        if let Ok(reg) = db
                            .register_device_for_install(
                                effective_pilot_id,
                                lbl,
                                model.as_deref(),
                                &iid,
                            )
                            .await
                        {
                            response["deviceId"] = json!(reg.id);
                            response["token"] = json!(reg.token);
                        }
                    }
                } else if bearer.is_none()
                    && device_id.as_deref().is_some()
                    && db
                        .device_pilot_id(device_id.as_deref().unwrap())
                        .await
                        .as_deref()
                        == Some(effective_pilot_id.as_str())
                {
                    let dev_id = device_id.as_deref().unwrap();
                    if let Some(new_token) = db.rotate_device_token(dev_id).await {
                        response["token"] = json!(new_token);
                    }
                } else if state
                    .device_register_throttle
                    .allow(&client_ip.0, crate::now_secs())
                {
                    let lbl = label.as_deref().unwrap_or("checkin");
                    if let Ok((dev_id, new_token)) = db.create_device(effective_pilot_id, lbl).await
                    {
                        response["deviceId"] = json!(dev_id);
                        response["token"] = json!(new_token);
                    }
                }
            }

            Json(response).into_response()
        }
        Err(CheckinReject::Format) => checkin_reason(StatusCode::BAD_REQUEST, "format"),
        Err(CheckinReject::ForgedHmac) => checkin_reason(StatusCode::FORBIDDEN, "forged_hmac"),
        Err(CheckinReject::OldStep) => checkin_reason(StatusCode::FORBIDDEN, "expired_qr"),
        Err(CheckinReject::WrongClub) => checkin_reason(StatusCode::FORBIDDEN, "club_mismatch"),
        Err(CheckinReject::Replay) => checkin_reason(StatusCode::CONFLICT, "used_qr"),
        Err(CheckinReject::ExpiredClaim) => checkin_reason(StatusCode::FORBIDDEN, "expired_claim"),
        Err(CheckinReject::UsedClaim) => checkin_reason(StatusCode::CONFLICT, "used_claim"),
        Err(CheckinReject::ClubMismatch) => checkin_reason(StatusCode::FORBIDDEN, "club_mismatch"),
    }
}

/// Machine reason + es-CL message; logs only the reason code.
fn checkin_reason(status: StatusCode, reason: &str) -> axum::response::Response {
    crate::club::checkin::log_reason("api/checkin", reason);
    (
        status,
        Json(json!({
            "error": reason,
            "reason": reason,
            "message": crate::club::checkin::reason_message(reason),
        })),
    )
        .into_response()
}

async fn display_checkin_qr(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let (club_id, _admin) = match require_kiosk_admin(&state, db, &headers).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    let now = now_ms();
    match db.mint_checkin_qr_token(&club_id, now).await {
        Ok(_token) => {
            let step = crate::club::checkin::current_step(now);
            Json(json!({
                "step": step,
                "stepSeconds": crate::club::checkin::CHECKIN_STEP_SEC,
                "serverTimeMs": now,
            }))
            .into_response()
        }
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response(),
    }
}

async fn display_map(State(state): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return Json(json!({ "aircraft": [] })).into_response();
    };
    let (club_id, admin_id) = match require_kiosk_admin(&state, db, &headers).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    let mut rows = db.display_map(&club_id, &admin_id).await;
    let alerts = super::distress_feed::distress_map_alerts_for_club(db, &club_id).await;
    super::distress_feed::attach_distress_to_aircraft(&mut rows, &alerts);
    Json(json!({
        "aircraft": rows,
        "distressAlerts": super::distress_feed::distress_alerts_json(&alerts),
    }))
    .into_response()
}

async fn display_map_trails(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return Json(json!({ "trails": [] })).into_response();
    };
    let (club_id, admin_id) = match require_kiosk_admin(&state, db, &headers).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    let positions = db.display_map(&club_id, &admin_id).await;
    let trails = db.trails_for_positions(&positions).await;
    Json(json!({ "trails": trails })).into_response()
}

async fn display_base(State(state): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return Json(json!({ "icao": null, "lat": null, "lon": null, "clubName": null }))
            .into_response();
    };
    let (club_id, _admin_id) = match require_kiosk_admin(&state, db, &headers).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    let club_name = db.club_public_row(&club_id).await.map(|r| r.name);
    match db.club_base_aerodrome(&club_id).await {
        Ok(base) => Json(json!({
            "icao": base.icao,
            "lat": base.lat,
            "lon": base.lon,
            "clubName": club_name,
        }))
        .into_response(),
        Err(_) => Json(json!({
            "icao": null,
            "lat": null,
            "lon": null,
            "clubName": club_name,
        }))
        .into_response(),
    }
}

fn html_csp_header(dist_html: &str) -> (header::HeaderName, &'static str) {
    (
        header::CONTENT_SECURITY_POLICY,
        crate::html_csp::csp_for_dist_relative(dist_html)
            .expect("club HTML dist file in HTML_CSP_ROUTE_TABLE"),
    )
}

fn kiosk_login_redirect(next_path: &str, query: Option<&str>) -> axum::response::Response {
    let candidate = match query {
        Some(q) if !q.is_empty() => format!("{next_path}?{q}"),
        _ => next_path.to_string(),
    };
    let safe = crate::auth::safe_next(&candidate);
    let next = if safe == "/" {
        "/club-screen.html".to_string()
    } else {
        safe
    };
    let location = format!("/login?next={}", crate::url_encode(&next));
    (StatusCode::FOUND, [(header::LOCATION, location)], "").into_response()
}

async fn serve_club_screen_html(state: &AppState) -> axum::response::Response {
    let path = state.dist_dir.join("club-screen.html");
    match tokio::fs::read_to_string(&path).await {
        Ok(html) => (
            [
                html_csp_header("club-screen.html"),
                (
                    header::REFERRER_POLICY,
                    crate::html_csp::SENSITIVE_REFERRER_POLICY,
                ),
                (header::CACHE_CONTROL, "no-store"),
            ],
            Html(html),
        )
            .into_response(),
        Err(_) => (
            StatusCode::NOT_FOUND,
            "Club screen page not built (npm run build)",
        )
            .into_response(),
    }
}

async fn gate_club_screen_response(
    state: &AppState,
    headers: &HeaderMap,
    next_path: &str,
    query: Option<&str>,
) -> axum::response::Response {
    let Some(db) = club_db(state) else {
        return (StatusCode::SERVICE_UNAVAILABLE, "Club disabled").into_response();
    };
    let v = viewer(state, headers).await;
    if matches!(v, Viewer::Anonymous) {
        return kiosk_login_redirect(next_path, query);
    }
    match require_club_admin_scope(db, &v).await {
        Ok(_club_id) => serve_club_screen_html(state).await,
        Err((StatusCode::UNAUTHORIZED, _)) => kiosk_login_redirect(next_path, query),
        Err(_) => (StatusCode::FORBIDDEN, "Admin only").into_response(),
    }
}

/// Gate `/club-screen.html` (and normalized path variants) in the static fallback.
pub(crate) async fn club_screen_html_gate(
    state: &AppState,
    headers: &HeaderMap,
    path: &str,
    query: Option<&str>,
) -> Option<axum::response::Response> {
    let normalized =
        crate::static_files::normalize_url_path(path).unwrap_or_else(|| path.trim().to_string());
    if normalized != "/club-screen.html" {
        return None;
    }
    state.club.as_ref()?;
    Some(gate_club_screen_response(state, headers, "/club-screen.html", query).await)
}

/// Sliding session renewal middleware: extends `expires_at` in place and refreshes
/// `Set-Cookie` (keeping the SAME session id) at most once per `SESSION_RENEW_THROTTLE_SEC`.
pub(crate) async fn sliding_session_renewal(
    State(state): State<AppState>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let path = req.uri().path();
    if path == "/api/public/live-trails" || path.starts_with("/api/public/") {
        return next.run(req).await;
    }
    let acct_sess = auth::parse_account_session_cookie(req.headers());
    let club_sess = parse_session_cookie(req.headers());
    let secure = is_secure(req.headers());
    let mut res = next.run(req).await;
    if acct_sess.is_none() && club_sess.is_none() {
        return res;
    }
    if !(res.status().is_success() || res.status().is_redirection()) {
        return res;
    }
    let Some(db) = club_db(&state) else {
        return res;
    };
    let existing_set_cookies: Vec<String> = res
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok().map(String::from))
        .collect();
    let has_cookie = |prefix: &str| existing_set_cookies.iter().any(|c| c.starts_with(prefix));
    let now = now_ms();
    let acct_prefix = format!("{}=", auth::ACCOUNT_COOKIE);
    if let Some(raw) = acct_sess.as_deref() {
        if !has_cookie(&acct_prefix)
            && db
                .maybe_renew_account_session(raw, now)
                .await
                .unwrap_or(false)
        {
            let cookie = auth::set_account_session_cookie(raw, secure);
            if let Ok(val) = cookie.parse() {
                res.headers_mut().append(header::SET_COOKIE, val);
            }
        }
    }
    let club_prefix = format!("{}=", auth::COOKIE);
    if let Some(raw) = club_sess.as_deref() {
        if !has_cookie(&club_prefix)
            && db
                .maybe_renew_pilot_session(raw, now)
                .await
                .unwrap_or(false)
        {
            let cookie = auth::set_session_cookie(raw, secure);
            if let Ok(val) = cookie.parse() {
                res.headers_mut().append(header::SET_COOKIE, val);
            }
        }
    }
    res
}

async fn club_screen_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> impl IntoResponse {
    gate_club_screen_response(&state, &headers, "/club-screen.html", uri.query()).await
}

async fn club_slug_screen_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    method: axum::http::Method,
    uri: axum::http::Uri,
    Path(slug): Path<String>,
) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return (StatusCode::SERVICE_UNAVAILABLE, "Club disabled").into_response();
    };
    if let Some(resp) = crate::club::slug_redirect::redirect_if_historical_slug(
        db,
        method.as_str(),
        uri.path(),
        uri.query(),
    )
    .await
    {
        return resp;
    }
    let slug_next = if !slug.is_empty()
        && !slug.contains('/')
        && !slug.contains('\\')
        && !slug.contains("..")
    {
        let candidate = format!("/c/{slug}/screen");
        let checked = crate::auth::safe_next(&candidate);
        if checked.starts_with("/c/") {
            checked
        } else {
            "/club-screen.html".to_string()
        }
    } else {
        "/club-screen.html".to_string()
    };
    let v = viewer(&state, &headers).await;
    if matches!(v, Viewer::Anonymous) {
        return kiosk_login_redirect(&slug_next, uri.query());
    }
    let active_club_id = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err((StatusCode::UNAUTHORIZED, _)) => return kiosk_login_redirect(&slug_next, uri.query()),
        Err(_) => return (StatusCode::FORBIDDEN, "Admin only").into_response(),
    };
    let Some(path_club_id) = db.club_id_for_slug(&slug).await else {
        return (StatusCode::NOT_FOUND, "Club not found").into_response();
    };
    if path_club_id != active_club_id {
        return (StatusCode::FORBIDDEN, "Forbidden").into_response();
    }
    serve_club_screen_html(&state).await
}

fn redirect_found_with_query(base_path: &str, query: Option<&str>) -> axum::response::Response {
    let location = match query {
        Some(q) if !q.is_empty() && !q.bytes().any(|b| b < 0x20 || b == 0x7f) => {
            format!("{base_path}?{q}")
        }
        _ => base_path.to_string(),
    };
    (StatusCode::FOUND, [(header::LOCATION, location)], "").into_response()
}

async fn club_globe_screen_page(uri: axum::http::Uri) -> impl IntoResponse {
    redirect_found_with_query("/club/screen", uri.query())
}

async fn club_slug_globe_screen_page(
    State(state): State<AppState>,
    uri: axum::http::Uri,
    Path(slug): Path<String>,
) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return (StatusCode::SERVICE_UNAVAILABLE, "Club disabled").into_response();
    };
    let Some(club_id) = db.club_id_for_slug_any(&slug).await else {
        return (StatusCode::NOT_FOUND, "Club not found").into_response();
    };
    let canonical = db.club_slug(&club_id).await.unwrap_or(slug);
    redirect_found_with_query(&format!("/c/{canonical}/screen"), uri.query())
}

#[derive(Deserialize)]
struct KioskLayoutBody {
    x: f64,
    y: f64,
    size: f64,
    #[serde(default)]
    aspect: Option<f64>,
    #[serde(default)]
    draw_distance_km: Option<i32>,
}

fn layout_aspect(body: &KioskLayoutBody) -> f64 {
    body.aspect
        .filter(|a| *a > 0.05 && *a < 8.0)
        .unwrap_or(crate::club::kiosk_qr::DEFAULT_PREVIEW_ASPECT)
}

async fn admin_get_kiosk_layout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let club_id = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    let _ = db.ensure_kiosk_qr_defaults(&club_id).await;
    match db.kiosk_qr_layout(&club_id).await {
        Ok(row) => Json(row).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response(),
    }
}

async fn admin_patch_kiosk_layout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<KioskLayoutBody>,
) -> impl IntoResponse {
    if let Err(status) = super::csrf::cookie_post_allowed(&headers) {
        return (status, Json(json!({ "error": "csrf" }))).into_response();
    }
    if let Err(status) = super::csrf::exact_json_content_type(&headers) {
        return (status, Json(json!({ "error": "unsupported media type" }))).into_response();
    }
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let club_id = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    if !body.size.is_finite() || !body.x.is_finite() || !body.y.is_finite() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid layout" })),
        )
            .into_response();
    }
    let aspect = layout_aspect(&body);
    match db
        .set_kiosk_qr_layout(
            &club_id,
            body.x,
            body.y,
            body.size,
            aspect,
            body.draw_distance_km,
        )
        .await
    {
        Ok(row) => Json(row).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct KioskCheckinQrVisibleBody {
    visible: bool,
}

fn admin_checkin_qr_rate_limit(state: &AppState, ip: &ClientIp) -> bool {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    state
        .share_lookup_throttle
        .allow_up_to(&ip.0, now, SHARE_LOOKUP_MAX_ATTEMPTS)
}

async fn admin_set_kiosk_checkin_qr_visible(
    State(state): State<AppState>,
    client_ip: ClientIp,
    headers: HeaderMap,
    Json(body): Json<KioskCheckinQrVisibleBody>,
) -> impl IntoResponse {
    if !admin_checkin_qr_rate_limit(&state, &client_ip) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({ "error": "rate limited" })),
        )
            .into_response();
    }
    if let Err(status) = super::csrf::cookie_post_allowed(&headers) {
        return (status, Json(json!({ "error": "csrf" }))).into_response();
    }
    if let Err(status) = super::csrf::exact_json_content_type(&headers) {
        return (status, Json(json!({ "error": "unsupported media type" }))).into_response();
    }
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let club_id = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    match db
        .set_kiosk_checkin_qr_visible(&club_id, body.visible)
        .await
    {
        Ok(row) => Json(row).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response(),
    }
}

async fn admin_checkin_qr_svg(
    State(state): State<AppState>,
    client_ip: ClientIp,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !admin_checkin_qr_rate_limit(&state, &client_ip) {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    }
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let club_id = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    checkin_qr_svg_for_club(&state, db, &headers, &club_id, false).await
}

#[derive(Deserialize)]
struct CheckinSinceQuery {
    #[serde(rename = "sinceMs")]
    since_ms: i64,
}

async fn admin_checkin_consumed_since(
    State(state): State<AppState>,
    client_ip: ClientIp,
    headers: HeaderMap,
    Query(q): Query<CheckinSinceQuery>,
) -> impl IntoResponse {
    if !admin_checkin_qr_rate_limit(&state, &client_ip) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({ "error": "rate limited" })),
        )
            .into_response();
    }
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let club_id = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    let now = now_ms();
    let consumed = match db
        .club_checkin_ok_for_qr_window(&club_id, q.since_ms, now)
        .await
    {
        Ok(v) => v,
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "db error" })),
            )
                .into_response();
        }
    };
    Json(json!({ "consumed": consumed })).into_response()
}

#[derive(Deserialize, Default)]
struct KioskLayoutResetBody {
    #[serde(default)]
    aspect: Option<f64>,
}

async fn admin_reset_kiosk_layout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<KioskLayoutResetBody>,
) -> impl IntoResponse {
    if let Err(status) = super::csrf::cookie_post_allowed(&headers) {
        return (status, Json(json!({ "error": "csrf" }))).into_response();
    }
    if let Err(status) = super::csrf::exact_json_content_type(&headers) {
        return (status, Json(json!({ "error": "unsupported media type" }))).into_response();
    }
    let v = viewer(&state, &headers).await;
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let club_id = match require_club_admin_scope(db, &v).await {
        Ok(c) => c,
        Err(e) => return e.into_response(),
    };
    let aspect = body
        .aspect
        .filter(|a| *a > 0.05 && *a < 8.0)
        .unwrap_or(crate::club::kiosk_qr::DEFAULT_PREVIEW_ASPECT);
    match db.reset_kiosk_qr_layout(&club_id, aspect).await {
        Ok(row) => Json(row).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response(),
    }
}

async fn display_kiosk_layout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let (club_id, _admin) = match require_kiosk_admin(&state, db, &headers).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    let _ = db.ensure_kiosk_qr_defaults(&club_id).await;
    match db.kiosk_qr_layout(&club_id).await {
        Ok(row) => Json(row).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "db error" })),
        )
            .into_response(),
    }
}

async fn display_kiosk_layout_stream(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let Some(db) = club_db(&state).cloned() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "club disabled" })),
        )
            .into_response();
    };
    let (club_id, _admin) = match require_kiosk_admin(&state, &db, &headers).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    let acct_sess = auth::parse_account_session_cookie(&headers);
    let club_sess = parse_session_cookie(&headers);
    let _ = db.ensure_kiosk_qr_defaults(&club_id).await;
    let club_id2 = club_id.clone();
    let stream = stream::unfold(
        (db, club_id2, acct_sess, club_sess, 0i64),
        move |(db, club_id, acct_sess, club_sess, mut last_rev)| async move {
            tokio::time::sleep(Duration::from_secs(2)).await;
            if !kiosk_admin_still_valid(&db, &club_id, acct_sess.as_deref(), club_sess.as_deref())
                .await
            {
                return None;
            }
            let layout = match db.kiosk_qr_layout(&club_id).await {
                Ok(l) => l,
                Err(_) => return None,
            };
            if layout.rev == last_rev {
                return Some((
                    Ok::<_, Infallible>(Event::default().comment("ping")),
                    (db, club_id, acct_sess, club_sess, last_rev),
                ));
            }
            last_rev = layout.rev;
            let payload = match serde_json::to_string(&layout) {
                Ok(p) => p,
                Err(_) => return None,
            };
            Some((
                Ok(Event::default().event("layout").data(payload)),
                (db, club_id, acct_sess, club_sess, last_rev),
            ))
        },
    );
    Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response()
}

async fn checkin_qr_svg_for_club(
    state: &AppState,
    db: &ClubDb,
    headers: &HeaderMap,
    club_id: &str,
    enforce_kiosk_visible: bool,
) -> axum::response::Response {
    let layout = match db.kiosk_qr_layout(club_id).await {
        Ok(l) => l,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    if enforce_kiosk_visible && !layout.checkin_qr_visible {
        return StatusCode::NOT_FOUND.into_response();
    }
    let now = now_ms();
    let token = match db.mint_checkin_qr_token(club_id, now).await {
        Ok(t) => t,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let slug = db
        .club_slug(club_id)
        .await
        .unwrap_or_else(|| "default".to_string());
    let path = crate::club::club_scope::checkin_qr_path(&slug, &token);
    let payload = crate::club::android_assetlinks::checkin_qr_https_payload(state, headers, &path);
    let svg = match crate::club::qr::svg_for_payload(&payload, 280) {
        Ok(s) => s,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    (
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::CONTENT_TYPE, "image/svg+xml; charset=utf-8"),
        ],
        svg,
    )
        .into_response()
}

async fn club_screen_qr_svg(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let Some(db) = club_db(&state) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let (club_id, _admin) = match require_kiosk_admin(&state, db, &headers).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    checkin_qr_svg_for_club(&state, db, &headers, &club_id, true).await
}

async fn device_pair_qr_svg(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(device_id): Path<String>,
) -> impl IntoResponse {
    let v = viewer(&state, &headers).await;
    let Viewer::Pilot {
        id,
        status: PilotStatus::Approved,
        ..
    } = v
    else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Some(db) = club_db(&state) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let Some(token) = db.device_pair_token_for_pilot(&device_id, &id).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let svg = match crate::club::qr::svg_for_payload(&token, 180) {
        Ok(s) => s,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    (
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::CONTENT_TYPE, "image/svg+xml; charset=utf-8"),
        ],
        svg,
    )
        .into_response()
}

async fn postal_bounce_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    let sig = headers
        .get("x-postal-signature-256")
        .or_else(|| headers.get("X-Postal-Signature-256"))
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if sig.is_empty() {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "missing signature" })),
        )
            .into_response();
    }
    if !state.mailer.verify_postal_signature(&body, sig) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid signature" })),
        )
            .into_response();
    }
    let Some(db) = club_db(&state) else {
        return (StatusCode::OK, Json(json!({ "ok": true }))).into_response();
    };
    let payload: serde_json::Value = serde_json::from_slice(&body).unwrap_or(json!({}));
    let email = payload
        .get("to")
        .or_else(|| payload.get("email"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if !email.is_empty() {
        let _ = db.suppress_email(email, "postal_bounce").await;
    }
    Json(json!({ "ok": true })).into_response()
}

pub fn router() -> Router<AppState> {
    Router::new()
        .merge(crate::club::magic_web::routes())
        .merge(crate::club::password_reset::routes())
        .merge(crate::club::auth_routes::router())
        .merge(crate::club::account_routes::routes())
        .merge(crate::club::admin_membership_routes::routes())
        .route("/api/webhooks/postal/bounce", post(postal_bounce_webhook))
        .route("/club/screen", get(club_screen_page))
        .route("/club/globe-screen", get(club_globe_screen_page))
        .route("/c/{slug}/screen", get(club_slug_screen_page))
        .route("/c/{slug}/globe-screen", get(club_slug_globe_screen_page))
        .route("/api/checkin", post(post_checkin))
        .route("/api/display/checkin-qr", get(display_checkin_qr))
        .route("/api/club/screen/qr.svg", get(club_screen_qr_svg))
        .route("/api/devices/pair/{id}/qr.svg", get(device_pair_qr_svg))
        .route("/api/display/map", get(display_map))
        .route("/api/display/map/trails", get(display_map_trails))
        .route("/api/display/base", get(display_base))
        .route("/api/display/kiosk-layout", get(display_kiosk_layout))
        .route(
            "/api/display/kiosk-layout/stream",
            get(display_kiosk_layout_stream),
        )
        .route(
            "/api/admin/kiosk-layout",
            get(admin_get_kiosk_layout).patch(admin_patch_kiosk_layout),
        )
        .route(
            "/api/admin/kiosk-layout/reset",
            post(admin_reset_kiosk_layout),
        )
        .route(
            "/api/admin/club/kiosk-checkin-qr-visible",
            post(admin_set_kiosk_checkin_qr_visible),
        )
        .route("/api/admin/checkin-qr.svg", get(admin_checkin_qr_svg))
        .route(
            "/api/admin/checkin-qr/consumed",
            get(admin_checkin_consumed_since),
        )
        .route("/api/club/register", post(register))
        .route("/api/club/login", post(club_login))
        .route("/api/club/logout", post(club_logout))
        .route("/api/club/me", get(club_me))
        .route("/api/club/me/locale", axum::routing::patch(patch_me_locale))
        .route("/api/club/i18n/context", get(club_i18n_context))
        .route(
            "/api/admin/club/locale",
            axum::routing::patch(patch_admin_club_locale),
        )
        .route(
            "/api/admin/club/base",
            axum::routing::get(get_admin_club_base).patch(patch_admin_club_base),
        )
        .route(
            "/api/admin/club/trail",
            axum::routing::get(get_admin_club_trail).patch(patch_admin_club_trail),
        )
        .route(
            "/api/admin/club/nearby-public",
            axum::routing::get(get_admin_club_nearby_public).patch(patch_admin_club_nearby_public),
        )
        .route("/api/admin/club/slug", post(post_admin_club_slug))
        .route("/api/admin/club", axum::routing::delete(delete_admin_club))
        .route("/api/me/tails", get(me_tails))
        .route(
            "/api/me/live-trails",
            get(crate::club::pilot_live_trails::get_me_live_trails),
        )
        .route(
            "/api/public/live-trails",
            get(crate::club::pilot_live_trails::get_public_live_trails),
        )
        .route("/api/me/flights", get(my_flights))
        .route(
            "/api/me/flights/{id}",
            axum::routing::delete(delete_my_flight),
        )
        .route("/api/me/devices", get(list_devices).post(create_device))
        .route("/api/me/devices/{id}", axum::routing::delete(delete_device))
        .route("/api/flights/{id}/end", post(end_club_flight))
        .route("/api/flights/{id}/trail", patch(patch_club_flight_trail))
        .route("/api/flights/{id}/fixes", get(club_flight_fixes))
        .route("/api/flights/{id}/stream", get(club_flight_stream))
        .route("/api/flights/{id}/gpx", get(club_flight_gpx))
        .route("/api/club/map", get(club_map))
        .route("/api/club/map/public", get(public_map))
        .route("/api/admin/map", get(admin_map))
        .route("/api/admin/map/trails", get(admin_map_trails))
        .route(
            "/api/admin/map/tails",
            get(get_admin_map_tails).post(put_admin_map_tails),
        )
        .route(
            "/api/admin/aircraft-types",
            get(list_types).post(admin_add_type),
        )
        .route(
            "/api/admin/aircraft",
            get(list_aircraft).post(admin_add_aircraft),
        )
        .route("/api/admin/pilots", get(list_pilots_admin))
        .route("/api/admin/pilots/pending", get(admin_pending))
        .route(
            "/api/admin/checkouts",
            get(list_checkouts_admin).post(admin_checkout),
        )
        .route(
            "/api/admin/checkouts/{id}",
            axum::routing::delete(admin_delete_checkout),
        )
        .route("/api/admin/pilots/{id}/approve", post(admin_approve))
        .route(
            "/api/me/access-requests",
            get(me_access_requests).post(post_access_request),
        )
        .route(
            "/api/me/access-requests/stream",
            get(me_access_requests_stream),
        )
        .route("/api/admin/pending-counts", get(admin_pending_counts))
        .route(
            "/api/admin/access-requests",
            get(admin_list_access_requests),
        )
        .route(
            "/api/admin/access-requests/{id}/approve",
            post(admin_approve_access),
        )
        .route(
            "/api/admin/access-requests/{id}/reject",
            post(admin_reject_access),
        )
        .merge(crate::club::android_assetlinks::well_known_routes())
        .merge(crate::club::checkin_landing::routes())
        .merge(crate::club::signup_routes::routes())
        .merge(crate::club::superadmin_routes::routes())
        .merge(crate::club::share_routes::routes())
        .merge(crate::club::distress_routes::routes())
        .merge(crate::club::gpx_import_routes::routes())
}
