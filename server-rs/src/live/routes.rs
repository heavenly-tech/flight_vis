use crate::{
    club::pilot_live_trails::LiveTrailsCaller,
    live::{
        engine::AckResult,
        types::{LiveSessionSource, LiveSessionSummary, SessionPhase},
    },
    require_auth, AppState,
};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use serde_json::json;
use sqlx::Row;

use super::ingest::{osmand_ingest, post_ingest};
use super::sse::live_stream;

/// Any signed-in pilot (account cookie, club session, legacy password, or device bearer).
pub(crate) async fn live_api_authenticated(state: &AppState, headers: &HeaderMap) -> bool {
    if crate::signed_in(state, headers).await {
        return true;
    }
    let Some(db) = state.club.as_ref() else {
        return false;
    };
    db.authenticated_live_caller(headers, crate::club::now_ms())
        .await
        .is_some()
}

async fn list_live(State(state): State<AppState>, headers: HeaderMap) -> axum::response::Response {
    if !live_api_authenticated(&state, &headers).await {
        return crate::auth_denied(&state);
    }
    let mut sessions = Vec::new();
    if crate::can_manage_library(&state, &headers).await {
        sessions.extend(state.live.list_sessions().await);
    }
    if let Some(db) = state.club.as_ref() {
        if let Some(caller) = db
            .authenticated_live_caller(&headers, crate::club::now_ms())
            .await
        {
            sessions.extend(own_active_flight_sessions(db, &caller).await);
        }
    }
    Json(json!({ "sessions": sessions })).into_response()
}

async fn own_active_flight_sessions(
    db: &crate::club::ClubDb,
    caller: &LiveTrailsCaller,
) -> Vec<LiveSessionSummary> {
    if caller.own_pilot_ids.is_empty() && caller.account_id.is_none() {
        return Vec::new();
    }
    let rows = sqlx::query(
        "SELECT f.id,
                COALESCE(NULLIF(a.tail, ''), NULLIF(f.tail_text, ''), ''),
                f.started_at,
                f.ended_at,
                f.last_fix_at,
                (SELECT COUNT(*) FROM fixes fx WHERE fx.flight_id = f.id)
         FROM flights f
         LEFT JOIN aircraft a ON a.id = f.aircraft_id
         WHERE f.status = 'active'
           AND f.ended_at IS NULL
           AND (
                f.pilot_id = ANY($1::text[])
                OR ($2::text IS NOT NULL AND f.owner_account_id = $2)
           )
         ORDER BY f.started_at DESC, f.id ASC",
    )
    .bind(&caller.own_pilot_ids)
    .bind(caller.account_id.as_deref())
    .fetch_all(&db.pool)
    .await
    .unwrap_or_else(|error| {
        log::error!("listing own active flights failed: {error}");
        Vec::new()
    });
    rows.into_iter()
        .filter_map(|row| {
            let id: String = row.try_get(0).ok()?;
            let device: String = row.try_get(1).unwrap_or_default();
            let started_at: i64 = row.try_get(2).ok()?;
            let ended_at: Option<i64> = row.try_get(3).ok().flatten();
            let last_fix_at: Option<i64> = row.try_get(4).ok().flatten();
            let fix_count: i64 = row.try_get(5).unwrap_or(0);
            Some(LiveSessionSummary {
                id,
                device,
                phase: SessionPhase::Active,
                started_at,
                ended_at,
                last_fix_at,
                fix_count: usize::try_from(fix_count.max(0)).unwrap_or(0),
                source: LiveSessionSource::Flight,
            })
        })
        .collect()
}

async fn get_fixes(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> axum::response::Response {
    if !live_api_authenticated(&state, &headers).await {
        return crate::auth_denied(&state);
    }
    if crate::can_manage_library(&state, &headers).await {
        if let Some(fixes) = state.live.get_fixes(&id).await {
            return Json(json!({ "id": id, "fixes": fixes })).into_response();
        }
    }
    if state.club.is_some() {
        if let Some(fixes) = crate::club::visible_flight_fixes(&state, &headers, &id).await {
            return Json(json!({ "id": id, "fixes": fixes })).into_response();
        }
    }
    (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response()
}

async fn stop_live(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> axum::response::Response {
    if let Err(denied) = require_auth(&state, &headers).await {
        return *denied;
    }
    if state.live.stop_session(&id).await {
        Json(json!({ "ok": true })).into_response()
    } else {
        (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response()
    }
}

async fn ack_live(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> axum::response::Response {
    if let Err(denied) = require_auth(&state, &headers).await {
        return *denied;
    }
    match state.live.ack_session(&id).await {
        AckResult::Ok => Json(json!({ "ok": true })).into_response(),
        AckResult::StillActive => (
            StatusCode::CONFLICT,
            Json(json!({ "error": "session still active" })),
        )
            .into_response(),
        AckResult::NotFound => {
            (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response()
        }
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/ingest", post(post_ingest))
        .route("/api/osmand", get(osmand_ingest).post(osmand_ingest))
        .route("/api/live", get(list_live))
        .route("/api/live/{id}/fixes", get(get_fixes))
        .route("/api/live/{id}/stream", get(live_stream))
        .route("/api/live/{id}/stop", post(stop_live))
        .route("/api/live/{id}/ack", post(ack_live))
}
