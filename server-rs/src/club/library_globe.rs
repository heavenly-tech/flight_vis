//! Bridge account GPX imports into the globe disk-library API (`/api/flights`).

use super::db::ClubDb;
use super::gpx_track::{cap_library_title, fixes_to_gpx, unix_ms_to_rfc3339};
use crate::store::{FlightListItem, FlightMeta, FlightRecord};
use sqlx::Row;

const IMPORT_FILE_NAME: &str = "import.gpx";

pub async fn append_account_imports_to_library_list(
    db: &ClubDb,
    account_id: &str,
    items: &mut Vec<FlightListItem>,
) {
    let rows = sqlx::query(
        "SELECT f.id,
                COALESCE(NULLIF(TRIM(f.library_title), ''), 'Import') AS title,
                f.started_at,
                f.ended_at,
                (SELECT COUNT(*)::bigint FROM fixes fx WHERE fx.flight_id = f.id) AS fix_count
         FROM flights f
         INNER JOIN flight_gpx_imports gi ON gi.flight_id = f.id AND gi.account_id = $1
         WHERE f.owner_account_id = $1
         ORDER BY f.started_at DESC",
    )
    .bind(account_id)
    .fetch_all(&db.pool)
    .await
    .unwrap_or_default();

    let existing: std::collections::HashSet<String> =
        items.iter().map(|i| i.slug.clone()).collect();

    for row in rows {
        let id: String = row.try_get(0).unwrap_or_default();
        if existing.contains(&id) {
            continue;
        }
        let title: String = row.try_get(1).unwrap_or_else(|_| "Import".to_string());
        let started: i64 = row.try_get(2).unwrap_or(0);
        let ended: Option<i64> = row.try_get(3).ok();
        let fix_count: i64 = row.try_get(4).unwrap_or(0);
        let ts = ended.unwrap_or(started);
        let iso = unix_ms_to_rfc3339(ts);
        items.push(FlightListItem {
            slug: id,
            name: cap_library_title(&title),
            file_name: IMPORT_FILE_NAME.to_string(),
            updated_at: Some(iso.clone()),
            created_at: Some(unix_ms_to_rfc3339(started)),
            size: fix_count.max(1) as u64 * 96,
            account_owned: Some(true),
        });
    }
}

pub async fn flight_record_for_account_import(
    db: &ClubDb,
    account_id: &str,
    flight_id: &str,
) -> Option<FlightRecord> {
    let allowed: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM flights f
            INNER JOIN flight_gpx_imports gi ON gi.flight_id = f.id AND gi.account_id = $1
            WHERE f.id = $2 AND f.owner_account_id = $1)",
    )
    .bind(account_id)
    .bind(flight_id)
    .fetch_one(&db.pool)
    .await
    .unwrap_or(false);
    if !allowed {
        return None;
    }
    let title: String = sqlx::query_scalar(
        "SELECT COALESCE(NULLIF(TRIM(library_title), ''), 'Import') FROM flights WHERE id = $1",
    )
    .bind(flight_id)
    .fetch_one(&db.pool)
    .await
    .unwrap_or_else(|_| "Import".to_string());
    let fixes = db.fixes_for_flight(flight_id).await;
    if fixes.is_empty() {
        return None;
    }
    let track = fixes_to_gpx(&title, &fixes);
    let ended = fixes.last().map(|f| f.t).unwrap_or(0);
    let started = fixes.first().map(|f| f.t).unwrap_or(ended);
    let iso = unix_ms_to_rfc3339(ended);
    Some(FlightRecord {
        meta: FlightMeta {
            slug: flight_id.to_string(),
            name: cap_library_title(&title),
            file_name: IMPORT_FILE_NAME.to_string(),
            trim_start_ms: None,
            trim_end_ms: None,
            tags: Vec::new(),
            videos: Vec::new(),
            updated_at: Some(iso.clone()),
            created_at: Some(unix_ms_to_rfc3339(started)),
        },
        track,
    })
}

pub async fn delete_account_import(
    db: &ClubDb,
    account_id: &str,
    flight_id: &str,
) -> Result<bool, sqlx::Error> {
    let deleted = sqlx::query(
        "DELETE FROM flights f
         USING flight_gpx_imports gi
         WHERE f.id = $2 AND f.owner_account_id = $1
           AND gi.flight_id = f.id AND gi.account_id = $1",
    )
    .bind(account_id)
    .bind(flight_id)
    .execute(&db.pool)
    .await?
    .rows_affected();
    Ok(deleted > 0)
}

pub async fn patch_account_import_title(
    db: &ClubDb,
    account_id: &str,
    flight_id: &str,
    title: &str,
) -> Result<bool, sqlx::Error> {
    let updated = sqlx::query(
        "UPDATE flights f
         SET library_title = $3
         FROM flight_gpx_imports gi
         WHERE f.id = $2 AND f.owner_account_id = $1
           AND gi.flight_id = f.id AND gi.account_id = $1",
    )
    .bind(account_id)
    .bind(flight_id)
    .bind(super::gpx_track::cap_library_title(title))
    .execute(&db.pool)
    .await?
    .rows_affected();
    Ok(updated > 0)
}

pub(crate) async fn account_id_from_headers(
    state: &crate::AppState,
    headers: &axum::http::HeaderMap,
) -> Option<String> {
    let db = state.club.as_ref()?;
    let sess = super::auth::parse_account_session_cookie(headers)?;
    let now = super::db::now_ms();
    let (acct, _) = db.account_from_session(&sess, now).await?;
    Some(acct.id)
}
