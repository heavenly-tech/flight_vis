//! Per-account demo library flight (bundled synthetic GPX copied into each user's DB row).

use super::db::ClubDb;
use super::db::DbError;
use super::db_gpx_import::{GpxImportCommit, GpxImportError, GpxImportResult};
use super::gpx_parse::{gpx_content_hash, parse_gpx_document, GpxParseError};

/// Stable idempotency key in `flight_gpx_imports` (one demo row per account).
pub const DEMO_IMPORT_CLIENT_UUID: &str = "vuelo-demo-library-v1";
pub const DEMO_LIBRARY_TITLE: &str = "Vuelo demo";

/// Demo GPX bytes baked in at compile time (`public/samples/vuelo5.gpx` in the repo root).
pub const DEMO_GPX_BYTES: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../public/samples/vuelo5.gpx"
));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoSeedOutcome {
    Seeded,
    Skipped,
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn load_demo_gpx_bytes() -> Result<Vec<u8>, std::io::Error> {
    if DEMO_GPX_BYTES.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "embedded demo GPX is empty",
        ));
    }
    Ok(DEMO_GPX_BYTES.to_vec())
}

/// Insert the demo import for `account_id` when `accounts.demo_seeded_at` is still null.
/// Sets the marker after a successful import (including idempotent retry). Never clears marker.
pub async fn try_seed_account_demo(
    db: &ClubDb,
    account_id: &str,
    now_ms: i64,
) -> Result<DemoSeedOutcome, DbError> {
    let already: Option<Option<i64>> =
        sqlx::query_scalar("SELECT demo_seeded_at FROM accounts WHERE id = $1")
            .bind(account_id)
            .fetch_optional(&db.pool)
            .await?;
    match already {
        None => return Err(db_proto_err("account not found")),
        Some(Some(_)) => return Ok(DemoSeedOutcome::Skipped),
        Some(None) => {}
    }

    let body = DEMO_GPX_BYTES;
    let content_hash = gpx_content_hash(body);
    let parsed = parse_gpx_document(body).map_err(|e| match e {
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

    let rows = sqlx::query(
        "UPDATE accounts SET demo_seeded_at = $1 WHERE id = $2 AND demo_seeded_at IS NULL",
    )
    .bind(now_ms)
    .bind(account_id)
    .execute(&db.pool)
    .await?
    .rows_affected();

    if rows == 0 {
        return Ok(DemoSeedOutcome::Skipped);
    }

    Ok(DemoSeedOutcome::Seeded)
}

/// Startup backfill after migrations: accounts without `demo_seeded_at` only (idempotent).
pub async fn backfill_account_demos(db: &ClubDb, now_ms: i64) -> Result<usize, DbError> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM accounts WHERE demo_seeded_at IS NULL ORDER BY created_at",
    )
    .fetch_all(&db.pool)
    .await?;

    let total = ids.len();
    let mut seeded = 0usize;
    let mut skipped = 0usize;
    let mut failed = 0usize;

    for id in ids {
        match try_seed_account_demo(db, &id, now_ms).await {
            Ok(DemoSeedOutcome::Seeded) => seeded += 1,
            Ok(DemoSeedOutcome::Skipped) => skipped += 1,
            Err(error) => {
                failed += 1;
                tracing::warn!(account_id = %id, error = %error, "account demo library seed failed");
            }
        }
    }

    tracing::info!(
        seeded,
        skipped,
        failed,
        total,
        "account demo library backfill finished"
    );

    Ok(seeded)
}

fn db_proto_err(msg: &str) -> DbError {
    DbError::Protocol(msg.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_demo_gpx_parses() {
        assert!(DEMO_GPX_BYTES.len() > 100);
        let parsed = parse_gpx_document(DEMO_GPX_BYTES).expect("parse demo gpx");
        assert!(!parsed.fixes.is_empty());
    }
}
