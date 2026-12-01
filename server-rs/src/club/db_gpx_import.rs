use super::auth::new_id;
use super::db::{normalize_free_tail, ClubDb, DbError};
use super::gpx_parse::ParsedGpx;
use sqlx::Row;

pub const GPX_IMPORT_DEVICE_LABEL: &str = "gpx-import";
/// Stored when the GPX / headers carry no aircraft tail (DB requires a club-less tail).
pub const GPX_IMPORT_DEFAULT_TAIL: &str = "IMPORT";
/// NULL `flight_id` rows older than this are treated as reclaimable (crash / legacy).
pub const GPX_IMPORT_STALE_LEASE_MS: i64 = 5 * 60 * 1000;

#[derive(Debug)]
pub enum GpxImportError {
    InvalidTail,
    Busy,
    #[allow(dead_code)]
    Db(DbError),
}

#[derive(Debug)]
pub enum GpxImportResult {
    Created {
        flight_id: String,
        duplicates_dropped: usize,
    },
    Retry {
        flight_id: String,
    },
    HashConflict,
}

pub(crate) struct GpxImportCommit<'a> {
    pub account_id: &'a str,
    pub client_uuid: &'a str,
    pub content_hash: &'a str,
    pub pilot_id: &'a str,
    pub device_id: &'a str,
    pub parsed: &'a ParsedGpx,
    pub club_id: Option<&'a str>,
    pub aircraft_id: Option<&'a str>,
    pub personal_tail: Option<&'a str>,
    pub library_title: Option<&'a str>,
    pub now_ms: i64,
}

impl ClubDb {
    pub async fn ensure_gpx_import_device(&self, pilot_id: &str) -> Result<String, DbError> {
        if let Some(id) = sqlx::query_scalar::<_, String>(
            "SELECT id FROM devices WHERE pilot_id = $1 AND label = $2 LIMIT 1",
        )
        .bind(pilot_id)
        .bind(GPX_IMPORT_DEVICE_LABEL)
        .fetch_optional(&self.pool)
        .await?
        {
            return Ok(id);
        }
        let (id, _tok) = self
            .create_device(pilot_id, GPX_IMPORT_DEVICE_LABEL)
            .await?;
        Ok(id)
    }

    pub async fn aircraft_id_in_club(
        &self,
        club_id: &str,
        aircraft_id: &str,
    ) -> Result<Option<String>, DbError> {
        sqlx::query_scalar(
            "SELECT id FROM aircraft WHERE id = $1 AND club_id = $2 AND active = true",
        )
        .bind(aircraft_id)
        .bind(club_id)
        .fetch_optional(&self.pool)
        .await
    }

    pub async fn aircraft_id_for_tail(
        &self,
        club_id: &str,
        tail: &str,
    ) -> Result<Option<String>, DbError> {
        sqlx::query_scalar(
            "SELECT id FROM aircraft WHERE club_id = $1 AND tail = $2 AND active = true LIMIT 1",
        )
        .bind(club_id)
        .bind(tail)
        .fetch_optional(&self.pool)
        .await
    }

    /// Claim idempotency row, insert flight + fixes, and persist import row in one transaction.
    pub async fn import_gpx_flight_atomic(
        &self,
        params: &GpxImportCommit<'_>,
    ) -> Result<GpxImportResult, GpxImportError> {
        let mut tx = self.pool.begin().await.map_err(GpxImportError::Db)?;

        let inserted = sqlx::query(
            "INSERT INTO flight_gpx_imports (account_id, client_uuid, content_hash, flight_id, created_at)
             VALUES ($1, $2, $3, NULL, $4)
             ON CONFLICT (account_id, client_uuid) DO NOTHING",
        )
        .bind(params.account_id)
        .bind(params.client_uuid)
        .bind(params.content_hash)
        .bind(params.now_ms)
        .execute(&mut *tx)
        .await
        .map_err(GpxImportError::Db)?
        .rows_affected();

        let row = sqlx::query(
            "SELECT content_hash, flight_id, created_at FROM flight_gpx_imports
             WHERE account_id = $1 AND client_uuid = $2
             FOR UPDATE",
        )
        .bind(params.account_id)
        .bind(params.client_uuid)
        .fetch_optional(&mut *tx)
        .await
        .map_err(GpxImportError::Db)?;

        let Some(row) = row else {
            let _ = tx.rollback().await;
            return Err(GpxImportError::Busy);
        };

        let existing_hash: String = row.try_get(0).map_err(GpxImportError::Db)?;
        let existing_fid: Option<String> = row.try_get(1).map_err(GpxImportError::Db)?;
        let created_at: i64 = row.try_get(2).map_err(GpxImportError::Db)?;

        if let Some(fid) = existing_fid {
            if existing_hash != params.content_hash {
                let _ = tx.rollback().await;
                return Ok(GpxImportResult::HashConflict);
            }
            tx.commit().await.map_err(GpxImportError::Db)?;
            return Ok(GpxImportResult::Retry { flight_id: fid });
        }

        let stale_null_lease = params.now_ms - created_at >= GPX_IMPORT_STALE_LEASE_MS;
        if existing_hash != params.content_hash {
            if !stale_null_lease {
                let _ = tx.rollback().await;
                return Ok(GpxImportResult::HashConflict);
            }
        } else if inserted == 0 && !stale_null_lease {
            let _ = tx.rollback().await;
            return Err(GpxImportError::Busy);
        }

        let (flight_id, duplicates_dropped) =
            self.insert_imported_flight_in_tx(&mut tx, params).await?;

        sqlx::query(
            "UPDATE flight_gpx_imports SET flight_id = $3, content_hash = $4, created_at = $5
             WHERE account_id = $1 AND client_uuid = $2",
        )
        .bind(params.account_id)
        .bind(params.client_uuid)
        .bind(&flight_id)
        .bind(params.content_hash)
        .bind(params.now_ms)
        .execute(&mut *tx)
        .await
        .map_err(GpxImportError::Db)?;

        tx.commit().await.map_err(GpxImportError::Db)?;
        Ok(GpxImportResult::Created {
            flight_id,
            duplicates_dropped,
        })
    }

    pub async fn wait_gpx_import_flight_id(
        &self,
        account_id: &str,
        client_uuid: &str,
        content_hash: &str,
    ) -> Result<Option<String>, DbError> {
        for _ in 0..30 {
            let row = sqlx::query(
                "SELECT content_hash, flight_id FROM flight_gpx_imports
                 WHERE account_id = $1 AND client_uuid = $2",
            )
            .bind(account_id)
            .bind(client_uuid)
            .fetch_optional(&self.pool)
            .await?;
            let Some(row) = row else {
                return Ok(None);
            };
            let hash: String = row.try_get(0)?;
            let flight_id: Option<String> = row.try_get(1)?;
            if hash != content_hash {
                return Ok(None);
            }
            if let Some(fid) = flight_id {
                return Ok(Some(fid));
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        Ok(None)
    }

    async fn insert_imported_flight_in_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        params: &GpxImportCommit<'_>,
    ) -> Result<(String, usize), GpxImportError> {
        if params.parsed.fixes.is_empty() {
            return Err(GpxImportError::InvalidTail);
        }
        let started = params.parsed.fixes.first().unwrap().t;
        let ended = params.parsed.fixes.last().unwrap().t;
        let flight_id = new_id();
        let title = params.library_title.filter(|s| !s.is_empty());

        if let (Some(club_id), Some(aircraft_id)) = (params.club_id, params.aircraft_id) {
            sqlx::query(
                "INSERT INTO flights (id, pilot_id, aircraft_id, club_id, owner_account_id,
                     library_title, status, started_at, ended_at, last_fix_at, visibility, show_pilot_name_public)
                 VALUES ($1, $2, $3, $4, $5, $6, 'ended', $7, $8, $8, 'club', false)",
            )
            .bind(&flight_id)
            .bind(params.pilot_id)
            .bind(aircraft_id)
            .bind(club_id)
            .bind(params.account_id)
            .bind(title)
            .bind(started)
            .bind(ended)
            .execute(&mut **tx)
            .await
            .map_err(GpxImportError::Db)?;
        } else {
            let tail_text = match params.personal_tail {
                Some(t) => normalize_free_tail(t).map_err(|_| GpxImportError::InvalidTail)?,
                None => GPX_IMPORT_DEFAULT_TAIL.to_string(),
            };
            sqlx::query(
                "INSERT INTO flights (id, pilot_id, aircraft_id, club_id, tail_text, owner_account_id,
                     library_title, status, started_at, ended_at, last_fix_at, visibility, show_pilot_name_public)
                 VALUES ($1, $2, NULL, NULL, $3, $4, $5, 'ended', $6, $7, $7, 'private', false)",
            )
            .bind(&flight_id)
            .bind(params.pilot_id)
            .bind(&tail_text)
            .bind(params.account_id)
            .bind(title)
            .bind(started)
            .bind(ended)
            .execute(&mut **tx)
            .await
            .map_err(GpxImportError::Db)?;
        }

        sqlx::query("INSERT INTO flight_devices (flight_id, device_id) VALUES ($1, $2)")
            .bind(&flight_id)
            .bind(params.device_id)
            .execute(&mut **tx)
            .await
            .map_err(GpxImportError::Db)?;

        let outcome = Self::insert_fixes_in_tx(
            tx,
            &flight_id,
            params.device_id,
            Some(params.pilot_id),
            &params.parsed.fixes,
        )
        .await
        .map_err(GpxImportError::Db)?;

        Ok((flight_id, outcome.duplicates))
    }
}
