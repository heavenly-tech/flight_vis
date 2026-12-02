use super::auth::new_id;
use super::db::{now_ms, ClubDb, DbError};

#[derive(Debug, Clone)]
pub struct DistressStatusChange {
    pub id: String,
    pub status: String,
    pub transitioned: bool,
}

#[derive(Debug)]
#[allow(dead_code)]
pub enum DistressStoreError {
    UuidConflict,
    NotFound,
    Terminal,
    Db(DbError),
}
use super::emergency_numbers::{
    default_emergency_numbers, emergency_numbers_to_json, parse_emergency_numbers_json,
    EmergencyNumber,
};
use serde_json::json;
use sqlx::Row;

pub const DISTRESS_TRACK_RETENTION_MS: i64 = 2 * 3600 * 1000;
pub const DISTRESS_RAISE_MAX_TRACK: usize = 600;
pub const DISTRESS_UPDATE_MAX_TRACK: usize = 120;
pub const DISTRESS_MESSAGE_MAX: usize = 280;

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct DistressAlertRow {
    pub id: String,
    pub account_id: String,
    pub club_id: Option<String>,
    pub alert_uuid: String,
    pub status: String,
    pub flight_id: Option<String>,
    pub aircraft_registration: Option<String>,
    pub last_t_ms: i64,
    pub last_lat: f64,
    pub last_lon: f64,
    pub acknowledged_at: Option<i64>,
}

impl ClubDb {
    pub async fn club_emergency_numbers(&self, club_id: &str) -> Vec<EmergencyNumber> {
        let raw: Option<serde_json::Value> =
            sqlx::query_scalar("SELECT emergency_numbers FROM clubs WHERE id = $1")
                .bind(club_id)
                .fetch_optional(&self.pool)
                .await
                .ok()
                .flatten()
                .flatten();
        match raw.as_ref() {
            Some(v) => {
                parse_emergency_numbers_json(v).unwrap_or_else(|_| default_emergency_numbers())
            }
            None => default_emergency_numbers(),
        }
    }

    pub async fn club_ops_contact_emails(&self, club_id: &str) -> Vec<String> {
        let raw: Option<serde_json::Value> =
            sqlx::query_scalar("SELECT ops_contact_emails FROM clubs WHERE id = $1")
                .bind(club_id)
                .fetch_optional(&self.pool)
                .await
                .ok()
                .flatten()
                .flatten();
        parse_ops_emails_json(raw.as_ref())
    }

    pub async fn set_club_ops_contact_emails(
        &self,
        club_id: &str,
        emails: &[String],
    ) -> Result<(), DbError> {
        let val = json!(emails);
        sqlx::query("UPDATE clubs SET ops_contact_emails = $1 WHERE id = $2")
            .bind(val)
            .bind(club_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn set_club_emergency_numbers(
        &self,
        club_id: &str,
        numbers: &[EmergencyNumber],
    ) -> Result<(), DbError> {
        let val = emergency_numbers_to_json(numbers);
        sqlx::query("UPDATE clubs SET emergency_numbers = $1 WHERE id = $2")
            .bind(val)
            .bind(club_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn account_has_active_club_membership(
        &self,
        account_id: &str,
        club_id: &str,
    ) -> bool {
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM club_memberships cm
             INNER JOIN pilots p ON p.id = cm.pilot_id
             WHERE p.account_id = $1 AND cm.club_id = $2
               AND cm.status IN ('active', 'approved')",
        )
        .bind(account_id)
        .bind(club_id)
        .fetch_one(&self.pool)
        .await
        .unwrap_or(0)
            > 0
    }

    pub async fn distress_by_uuid_for_account(
        &self,
        account_id: &str,
        alert_uuid: &str,
    ) -> Option<DistressAlertRow> {
        let row = sqlx::query(
            "SELECT id, account_id, club_id, alert_uuid, status, flight_id, aircraft_registration,
                    last_t_ms, last_lat, last_lon, acknowledged_at
             FROM distress_alerts WHERE account_id = $1 AND alert_uuid = $2",
        )
        .bind(account_id)
        .bind(alert_uuid)
        .fetch_optional(&self.pool)
        .await
        .ok()??;
        Some(row_to_distress(&row))
    }

    pub async fn distress_owner_for_uuid(&self, alert_uuid: &str) -> Option<String> {
        sqlx::query_scalar("SELECT account_id FROM distress_alerts WHERE alert_uuid = $1 LIMIT 1")
            .bind(alert_uuid)
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten()
    }

    pub async fn active_distress_for_club(&self, club_id: &str) -> Vec<DistressAlertRow> {
        let rows = sqlx::query(
            "SELECT id, account_id, club_id, alert_uuid, status, flight_id, aircraft_registration,
                    last_t_ms, last_lat, last_lon, acknowledged_at
             FROM distress_alerts
             WHERE club_id = $1 AND status = 'active'
             ORDER BY updated_at DESC",
        )
        .bind(club_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        rows.iter().map(row_to_distress).collect()
    }

    pub async fn distress_alert_by_id(&self, alert_id: &str) -> Option<DistressAlertRow> {
        let row = sqlx::query(
            "SELECT id, account_id, club_id, alert_uuid, status, flight_id, aircraft_registration,
                    last_t_ms, last_lat, last_lon, acknowledged_at
             FROM distress_alerts WHERE id = $1",
        )
        .bind(alert_id)
        .fetch_optional(&self.pool)
        .await
        .ok()??;
        Some(row_to_distress(&row))
    }
}

fn row_to_distress(row: &sqlx::postgres::PgRow) -> DistressAlertRow {
    DistressAlertRow {
        id: row.try_get(0).unwrap_or_default(),
        account_id: row.try_get(1).unwrap_or_default(),
        club_id: row.try_get(2).ok().flatten(),
        alert_uuid: row.try_get(3).unwrap_or_default(),
        status: row.try_get(4).unwrap_or_default(),
        flight_id: row.try_get(5).ok().flatten(),
        aircraft_registration: row.try_get(6).ok().flatten(),
        last_t_ms: row.try_get(7).unwrap_or(0),
        last_lat: row.try_get(8).unwrap_or(0.0),
        last_lon: row.try_get(9).unwrap_or(0.0),
        acknowledged_at: row.try_get(10).ok().flatten(),
    }
}

fn parse_ops_emails_json(raw: Option<&serde_json::Value>) -> Vec<String> {
    let Some(serde_json::Value::Array(arr)) = raw else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        if let Some(s) = item.as_str() {
            let e = s.trim().to_ascii_lowercase();
            if e.contains('@') && e.len() <= 254 {
                out.push(e);
            }
        }
    }
    out
}

#[derive(Debug)]
pub struct DistressUpsertInput {
    pub account_id: String,
    pub club_id: Option<String>,
    pub alert_uuid: String,
    pub flight_id: Option<String>,
    pub aircraft_registration: Option<String>,
    pub aircraft_type: Option<String>,
    pub last_t_ms: i64,
    pub last_lat: f64,
    pub last_lon: f64,
    pub last_alt_m: Option<f64>,
    pub last_speed_kt: Option<f64>,
    pub last_course_deg: Option<f64>,
    pub battery_pct: Option<i16>,
    pub app_version: String,
    pub message: Option<String>,
    pub track: Vec<(i64, f64, f64, Option<f64>)>,
}

impl ClubDb {
    pub async fn distress_raise(
        &self,
        input: &DistressUpsertInput,
    ) -> Result<(String, bool), DistressStoreError> {
        let now = now_ms();
        if let Some(existing) = self
            .distress_by_uuid_for_account(&input.account_id, &input.alert_uuid)
            .await
        {
            return Ok((existing.id, false));
        }
        if let Some(other) = self.distress_owner_for_uuid(&input.alert_uuid).await {
            if other != input.account_id {
                return Err(DistressStoreError::UuidConflict);
            }
        }
        let id = new_id();
        let mut tx = self.pool.begin().await.map_err(DistressStoreError::Db)?;
        sqlx::query(
            "INSERT INTO distress_alerts (
                id, account_id, club_id, alert_uuid, status, flight_id,
                aircraft_registration, aircraft_type,
                last_t_ms, last_lat, last_lon, last_alt_m, last_speed_kt, last_course_deg,
                battery_pct, app_version, message, created_at, updated_at
             ) VALUES ($1,$2,$3,$4,'active',$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$17)",
        )
        .bind(&id)
        .bind(&input.account_id)
        .bind(&input.club_id)
        .bind(&input.alert_uuid)
        .bind(&input.flight_id)
        .bind(&input.aircraft_registration)
        .bind(&input.aircraft_type)
        .bind(input.last_t_ms)
        .bind(input.last_lat)
        .bind(input.last_lon)
        .bind(input.last_alt_m)
        .bind(input.last_speed_kt)
        .bind(input.last_course_deg)
        .bind(input.battery_pct)
        .bind(&input.app_version)
        .bind(&input.message)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(DistressStoreError::Db)?;
        append_distress_track(&mut tx, &id, &input.track, now).await?;
        sqlx::query(
            "INSERT INTO distress_alert_events (alert_id, kind, at_ms, fix_count)
             VALUES ($1, 'raised', $2, $3)",
        )
        .bind(&id)
        .bind(now)
        .bind(input.track.len() as i32)
        .execute(&mut *tx)
        .await
        .map_err(DistressStoreError::Db)?;
        tx.commit().await.map_err(DistressStoreError::Db)?;
        Ok((id, true))
    }

    pub async fn distress_update(
        &self,
        input: &DistressUpsertInput,
    ) -> Result<(String, String), DistressStoreError> {
        let Some(row) = self
            .distress_by_uuid_for_account(&input.account_id, &input.alert_uuid)
            .await
        else {
            return Err(DistressStoreError::NotFound);
        };
        let now = now_ms();
        let status = row.status.clone();
        if status == "cancelled" || status == "resolved" {
            return Ok((row.id, status));
        }
        let mut tx = self.pool.begin().await.map_err(DistressStoreError::Db)?;
        sqlx::query(
            "UPDATE distress_alerts SET
                club_id = COALESCE($2, club_id),
                flight_id = COALESCE($3, flight_id),
                aircraft_registration = COALESCE($4, aircraft_registration),
                aircraft_type = COALESCE($5, aircraft_type),
                last_t_ms = $6, last_lat = $7, last_lon = $8,
                last_alt_m = $9, last_speed_kt = $10, last_course_deg = $11,
                battery_pct = $12, app_version = $13,
                message = COALESCE($14, message), updated_at = $15
             WHERE id = $1",
        )
        .bind(&row.id)
        .bind(&input.club_id)
        .bind(&input.flight_id)
        .bind(&input.aircraft_registration)
        .bind(&input.aircraft_type)
        .bind(input.last_t_ms)
        .bind(input.last_lat)
        .bind(input.last_lon)
        .bind(input.last_alt_m)
        .bind(input.last_speed_kt)
        .bind(input.last_course_deg)
        .bind(input.battery_pct)
        .bind(&input.app_version)
        .bind(&input.message)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(DistressStoreError::Db)?;
        if !input.track.is_empty() {
            append_distress_track(&mut tx, &row.id, &input.track, now).await?;
            sqlx::query(
                "INSERT INTO distress_alert_events (alert_id, kind, at_ms, fix_count)
                 VALUES ($1, 'update', $2, $3)",
            )
            .bind(&row.id)
            .bind(now)
            .bind(input.track.len() as i32)
            .execute(&mut *tx)
            .await
            .map_err(DistressStoreError::Db)?;
        }
        tx.commit().await.map_err(DistressStoreError::Db)?;
        Ok((row.id, "active".to_string()))
    }

    pub async fn distress_cancel(
        &self,
        account_id: &str,
        alert_uuid: &str,
    ) -> Result<DistressStatusChange, DistressStoreError> {
        let Some(row) = self
            .distress_by_uuid_for_account(account_id, alert_uuid)
            .await
        else {
            return Err(DistressStoreError::NotFound);
        };
        if row.status == "cancelled" || row.status == "resolved" {
            return Ok(DistressStatusChange {
                id: row.id,
                status: row.status,
                transitioned: false,
            });
        }
        let now = now_ms();
        sqlx::query(
            "UPDATE distress_alerts SET status = 'cancelled', updated_at = $2 WHERE id = $1",
        )
        .bind(&row.id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(DistressStoreError::Db)?;
        sqlx::query(
            "INSERT INTO distress_alert_events (alert_id, kind, at_ms)
             VALUES ($1, 'cancelled', $2)",
        )
        .bind(&row.id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(DistressStoreError::Db)?;
        Ok(DistressStatusChange {
            id: row.id,
            status: "cancelled".to_string(),
            transitioned: true,
        })
    }

    pub async fn distress_acknowledge(
        &self,
        alert_id: &str,
        pilot_id: &str,
    ) -> Result<(), DistressStoreError> {
        let now = now_ms();
        sqlx::query(
            "UPDATE distress_alerts SET acknowledged_by_pilot_id = $2, acknowledged_at = $3,
             updated_at = $3 WHERE id = $1 AND status = 'active'",
        )
        .bind(alert_id)
        .bind(pilot_id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(DistressStoreError::Db)?;
        sqlx::query(
            "INSERT INTO distress_alert_events (alert_id, kind, at_ms, actor_pilot_id)
             VALUES ($1, 'acknowledged', $2, $3)",
        )
        .bind(alert_id)
        .bind(now)
        .bind(pilot_id)
        .execute(&self.pool)
        .await
        .map_err(DistressStoreError::Db)?;
        Ok(())
    }

    pub async fn distress_resolve(
        &self,
        alert_id: &str,
        pilot_id: &str,
        note: Option<&str>,
    ) -> Result<DistressStatusChange, DistressStoreError> {
        let Some(row) = self.distress_alert_by_id(alert_id).await else {
            return Err(DistressStoreError::NotFound);
        };
        if row.status == "resolved" {
            return Ok(DistressStatusChange {
                id: row.id,
                status: row.status,
                transitioned: false,
            });
        }
        if row.status == "cancelled" {
            return Err(DistressStoreError::Terminal);
        }
        let now = now_ms();
        sqlx::query(
            "UPDATE distress_alerts SET status = 'resolved', updated_at = $2 WHERE id = $1",
        )
        .bind(alert_id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(DistressStoreError::Db)?;
        sqlx::query(
            "INSERT INTO distress_alert_events (alert_id, kind, at_ms, actor_pilot_id, note)
             VALUES ($1, 'resolved', $2, $3, $4)",
        )
        .bind(alert_id)
        .bind(now)
        .bind(pilot_id)
        .bind(note)
        .execute(&self.pool)
        .await
        .map_err(DistressStoreError::Db)?;
        Ok(DistressStatusChange {
            id: alert_id.to_string(),
            status: "resolved".to_string(),
            transitioned: true,
        })
    }
}

async fn append_distress_track(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    alert_id: &str,
    track: &[(i64, f64, f64, Option<f64>)],
    now: i64,
) -> Result<(), DistressStoreError> {
    for (t_ms, lat, lon, alt_m) in track {
        sqlx::query(
            "INSERT INTO distress_alert_track_points (alert_id, t_ms, lat, lon, alt_m)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (alert_id, t_ms) DO UPDATE SET lat = EXCLUDED.lat, lon = EXCLUDED.lon,
             alt_m = EXCLUDED.alt_m",
        )
        .bind(alert_id)
        .bind(t_ms)
        .bind(lat)
        .bind(lon)
        .bind(alt_m)
        .execute(&mut **tx)
        .await
        .map_err(DistressStoreError::Db)?;
    }
    let cutoff = now - DISTRESS_TRACK_RETENTION_MS;
    sqlx::query("DELETE FROM distress_alert_track_points WHERE alert_id = $1 AND t_ms < $2")
        .bind(alert_id)
        .bind(cutoff)
        .execute(&mut **tx)
        .await
        .map_err(DistressStoreError::Db)?;
    Ok(())
}
