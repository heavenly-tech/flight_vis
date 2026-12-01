use super::auth::new_id;
use super::db::{normalize_free_tail, now_ms, ClubDb, DbError};
use super::gpx_parse::ParsedGpx;
use sqlx::Row;

pub const GPX_IMPORT_DEVICE_LABEL: &str = "gpx-import";

#[derive(Debug)]
pub enum GpxImportError {
    InvalidTail,
    #[allow(dead_code)]
    Db(DbError),
}

#[derive(Debug)]
pub enum GpxImportLease {
    New,
    Retry { flight_id: String },
    HashConflict,
    Busy,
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

    /// Claim or observe a client uuid idempotency slot. `NewLease` means this caller must import.
    pub async fn claim_gpx_import_slot(
        &self,
        account_id: &str,
        client_uuid: &str,
        content_hash: &str,
        now: i64,
    ) -> Result<GpxImportLease, DbError> {
        let mut tx = self.pool.begin().await?;
        let inserted = sqlx::query(
            "INSERT INTO flight_gpx_imports (account_id, client_uuid, content_hash, flight_id, created_at)
             VALUES ($1, $2, $3, NULL, $4)
             ON CONFLICT (account_id, client_uuid) DO NOTHING",
        )
        .bind(account_id)
        .bind(client_uuid)
        .bind(content_hash)
        .bind(now)
        .execute(&mut *tx)
        .await?
        .rows_affected();

        if inserted == 1 {
            tx.commit().await?;
            return Ok(GpxImportLease::New);
        }

        let row = sqlx::query(
            "SELECT content_hash, flight_id FROM flight_gpx_imports
             WHERE account_id = $1 AND client_uuid = $2
             FOR UPDATE",
        )
        .bind(account_id)
        .bind(client_uuid)
        .fetch_optional(&mut *tx)
        .await?;

        let Some(row) = row else {
            tx.rollback().await?;
            return Ok(GpxImportLease::Busy);
        };
        let existing_hash: String = row.try_get(0)?;
        let flight_id: Option<String> = row.try_get(1)?;

        if existing_hash != content_hash {
            tx.rollback().await?;
            return Ok(GpxImportLease::HashConflict);
        }
        if let Some(fid) = flight_id {
            tx.commit().await?;
            return Ok(GpxImportLease::Retry { flight_id: fid });
        }
        tx.rollback().await?;
        Ok(GpxImportLease::Busy)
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

    pub async fn finish_gpx_import(
        &self,
        account_id: &str,
        client_uuid: &str,
        flight_id: &str,
    ) -> Result<(), DbError> {
        sqlx::query(
            "UPDATE flight_gpx_imports SET flight_id = $3
             WHERE account_id = $1 AND client_uuid = $2 AND flight_id IS NULL",
        )
        .bind(account_id)
        .bind(client_uuid)
        .bind(flight_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_imported_flight_personal(
        &self,
        pilot_id: &str,
        account_id: &str,
        device_id: &str,
        tail: &str,
        parsed: &ParsedGpx,
    ) -> Result<String, GpxImportError> {
        let tail_text = normalize_free_tail(tail).map_err(|_| GpxImportError::InvalidTail)?;
        if parsed.fixes.is_empty() {
            return Err(GpxImportError::InvalidTail);
        }
        let started = parsed.fixes.first().unwrap().t;
        let ended = parsed.fixes.last().unwrap().t;
        let flight_id = new_id();
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(GpxImportError::Db)?;
        sqlx::query(
            "INSERT INTO flights (id, pilot_id, aircraft_id, club_id, tail_text, owner_account_id,
                 status, started_at, ended_at, last_fix_at, visibility, show_pilot_name_public)
             VALUES ($1, $2, NULL, NULL, $3, $4, 'ended', $5, $6, $6, 'private', false)",
        )
        .bind(&flight_id)
        .bind(pilot_id)
        .bind(&tail_text)
        .bind(account_id)
        .bind(started)
        .bind(ended)
        .execute(&mut *tx)
        .await
        .map_err(GpxImportError::Db)?;
        sqlx::query("INSERT INTO flight_devices (flight_id, device_id) VALUES ($1, $2)")
            .bind(&flight_id)
            .bind(device_id)
            .execute(&mut *tx)
            .await
            .map_err(GpxImportError::Db)?;
        Self::insert_fixes_in_tx(
            &mut tx,
            &flight_id,
            device_id,
            Some(pilot_id),
            &parsed.fixes,
        )
        .await
        .map_err(GpxImportError::Db)?;
        tx.commit().await.map_err(GpxImportError::Db)?;
        let _ = now;
        Ok(flight_id)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_imported_flight_club(
        &self,
        pilot_id: &str,
        account_id: &str,
        device_id: &str,
        club_id: &str,
        aircraft_id: &str,
        parsed: &ParsedGpx,
    ) -> Result<String, GpxImportError> {
        if parsed.fixes.is_empty() {
            return Err(GpxImportError::InvalidTail);
        }
        let started = parsed.fixes.first().unwrap().t;
        let ended = parsed.fixes.last().unwrap().t;
        let flight_id = new_id();
        let mut tx = self.pool.begin().await.map_err(GpxImportError::Db)?;
        sqlx::query(
            "INSERT INTO flights (id, pilot_id, aircraft_id, club_id, owner_account_id,
                 status, started_at, ended_at, last_fix_at, visibility, show_pilot_name_public)
             VALUES ($1, $2, $3, $4, $5, 'ended', $6, $7, $7, 'club', false)",
        )
        .bind(&flight_id)
        .bind(pilot_id)
        .bind(aircraft_id)
        .bind(club_id)
        .bind(account_id)
        .bind(started)
        .bind(ended)
        .execute(&mut *tx)
        .await
        .map_err(GpxImportError::Db)?;
        sqlx::query("INSERT INTO flight_devices (flight_id, device_id) VALUES ($1, $2)")
            .bind(&flight_id)
            .bind(device_id)
            .execute(&mut *tx)
            .await
            .map_err(GpxImportError::Db)?;
        Self::insert_fixes_in_tx(
            &mut tx,
            &flight_id,
            device_id,
            Some(pilot_id),
            &parsed.fixes,
        )
        .await
        .map_err(GpxImportError::Db)?;
        tx.commit().await.map_err(GpxImportError::Db)?;
        Ok(flight_id)
    }
}
