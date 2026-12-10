//! Per-account demo library flight (bundled synthetic GPX copied into each user's DB row).

use super::db::ClubDb;
use super::db::DbError;
use super::db_gpx_import::{GpxImportCommit, GpxImportError, GpxImportResult};
use super::gpx_parse::{gpx_content_hash, parse_gpx_document, GpxParseError};

/// Stable idempotency key in `flight_gpx_imports` (one demo row per account).
pub const DEMO_IMPORT_CLIENT_UUID: &str = "vuelo-demo-library-v1";
pub const DEMO_LIBRARY_TITLE: &str = "Vuelo demo";

fn demo_gpx_candidate_paths() -> Vec<std::path::PathBuf> {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    vec![
        root.join("../public/samples/vuelo5.gpx"),
        root.join("../dist/samples/vuelo5.gpx"),
        root.join("../samples/vuelo5.gpx"),
    ]
}

pub fn load_demo_gpx_bytes() -> Result<Vec<u8>, std::io::Error> {
    for path in demo_gpx_candidate_paths() {
        if path.is_file() {
            return std::fs::read(path);
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        "bundled demo GPX (public/samples/vuelo5.gpx) not found",
    ))
}

/// Insert the demo import for `account_id` when `accounts.demo_seeded_at` is still null.
/// Sets the marker after a successful import (including idempotent retry). Never clears marker.
pub async fn try_seed_account_demo(
    db: &ClubDb,
    account_id: &str,
    now_ms: i64,
) -> Result<(), DbError> {
    let already: Option<Option<i64>> =
        sqlx::query_scalar("SELECT demo_seeded_at FROM accounts WHERE id = $1")
            .bind(account_id)
            .fetch_optional(&db.pool)
            .await?;
    match already {
        None => return Err(db_proto_err("account not found")),
        Some(Some(_)) => return Ok(()),
        Some(None) => {}
    }

    let body = load_demo_gpx_bytes().map_err(db_io_err)?;
    let content_hash = gpx_content_hash(&body);
    let parsed = parse_gpx_document(&body).map_err(|e| match e {
        GpxParseError::TooManyPoints => db_proto_err("demo gpx too large"),
        _ => db_proto_err("demo gpx invalid"),
    })?;
    if parsed.fixes.is_empty() {
        return Err(db_proto_err("demo gpx empty"));
    }

    let pilot_id = db.ensure_personal_pilot(account_id, now_ms).await?;
    let device_id = db.ensure_gpx_import_device(&pilot_id).await?;

    let commit = GpxImportCommit {
        account_id,
        client_uuid: DEMO_IMPORT_CLIENT_UUID,
        content_hash: &content_hash,
        pilot_id: &pilot_id,
        device_id: &device_id,
        parsed: &parsed,
        club_id: None,
        aircraft_id: None,
        personal_tail: None,
        library_title: Some(DEMO_LIBRARY_TITLE),
        now_ms,
    };

    let imported = match db.import_gpx_flight_atomic(&commit).await {
        Ok(GpxImportResult::Created { .. }) | Ok(GpxImportResult::Retry { .. }) => true,
        Ok(GpxImportResult::HashConflict) => return Err(db_proto_err("demo import hash conflict")),
        Err(GpxImportError::InvalidTail) => return Err(db_proto_err("demo import invalid")),
        Err(GpxImportError::Busy) => return Err(db_proto_err("demo import busy")),
        Err(GpxImportError::Db(e)) => return Err(e),
    };

    if !imported {
        return Err(db_proto_err("demo import failed"));
    }

    sqlx::query("UPDATE accounts SET demo_seeded_at = $1 WHERE id = $2 AND demo_seeded_at IS NULL")
        .bind(now_ms)
        .bind(account_id)
        .execute(&db.pool)
        .await?;

    Ok(())
}

/// Startup backfill after migrations: accounts without `demo_seeded_at` only (idempotent).
pub async fn backfill_account_demos(db: &ClubDb, now_ms: i64) -> Result<usize, DbError> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM accounts WHERE demo_seeded_at IS NULL ORDER BY created_at",
    )
    .fetch_all(&db.pool)
    .await?;

    let mut done = 0usize;
    for id in ids {
        if try_seed_account_demo(db, &id, now_ms).await.is_ok() {
            done += 1;
        }
    }
    Ok(done)
}

fn db_proto_err(msg: &str) -> DbError {
    DbError::Protocol(msg.into())
}

fn db_io_err(e: std::io::Error) -> DbError {
    DbError::Protocol(e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_gpx_bundle_is_readable_when_present() {
        if let Ok(bytes) = load_demo_gpx_bytes() {
            assert!(bytes.len() > 100);
            let parsed = parse_gpx_document(&bytes).expect("parse demo gpx");
            assert!(!parsed.fixes.is_empty());
        }
    }
}
