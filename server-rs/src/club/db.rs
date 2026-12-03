pub use crate::club::db_auth_pg::{GuestClaimError, MagicConsumeError};

use crate::club::{
    auth::{self, digest_token, new_device_token, new_id},
    checkin::{self, CheckinTokenError},
    database::{self, DbConnectError},
    map::{DeviceFix, TailLivePosition},
    visibility::{FlightVisibility, PilotRole, PilotStatus, Viewer},
};
use crate::live::LiveFix;
use serde::Serialize;
use sqlx::{PgPool, Row};
pub type DbError = sqlx::Error;

#[cfg(test)]
struct TestPgLease {
    #[allow(dead_code)]
    _guard: tokio::sync::MutexGuard<'static, ()>,
}

/// Dedicated IP rate-limit window for `POST /api/account/signup` (separate from device registration).
/// Tightened from the previous shared 20/IP/60s cap to 10 requests per IP per 10 minutes
/// (per-email / per-IP magic-link email caps remain enforced by `magic_send_allowed`:
/// 5/email/hour and 20/IP/hour).
pub const ACCOUNT_SIGNUP_MAX_PER_IP: usize = 10;
pub const ACCOUNT_SIGNUP_WINDOW_SECS: u64 = 10 * 60;

/// Free-text tail registration limits for club-less (public/personal) flights.
pub const FREE_TAIL_MIN_LEN: usize = 1;
pub const FREE_TAIL_MAX_LEN: usize = 16;

/// Normalizes and validates a free-text aircraft registration for club-less flights.
/// Trimmed, ASCII-uppercased, 1..=16 characters, only `A-Z`, `0-9`, `-`, with at least one
/// alphanumeric character (matches DB `flights_tail_text_format_check`).
pub fn normalize_free_tail(raw: &str) -> Result<String, &'static str> {
    let norm = raw.trim().to_ascii_uppercase();
    let len = norm.len();
    if !(FREE_TAIL_MIN_LEN..=FREE_TAIL_MAX_LEN).contains(&len) {
        return Err("invalid tail");
    }
    let valid_chars = norm
        .bytes()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-');
    let has_alnum = norm
        .bytes()
        .any(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    if !valid_chars || !has_alnum {
        return Err("invalid tail");
    }
    Ok(norm)
}

/// Bounded sliding-window rate limiter with caller-supplied window length (seconds).
/// Caps distinct tracked keys at [`crate::THROTTLE_MAX_KEYS`] and defaults to
/// [`crate::OverflowPolicy::EvictSoonestExpiring`] (M-29) so a flood of spoofed IPs cannot lock
/// out legitimate new signups.
#[derive(Clone)]
pub(crate) struct WindowThrottle {
    inner: crate::LoginThrottle,
}

impl Default for WindowThrottle {
    fn default() -> Self {
        Self::with_max_keys(crate::THROTTLE_MAX_KEYS)
    }
}

impl WindowThrottle {
    pub(crate) fn with_max_keys(max_keys: usize) -> Self {
        Self {
            inner: crate::LoginThrottle::with_max_keys_and_policy(
                max_keys,
                crate::OverflowPolicy::EvictSoonestExpiring,
            ),
        }
    }

    pub(crate) fn allow(
        &self,
        key: &str,
        now_secs: u64,
        max_attempts: usize,
        window_secs: u64,
    ) -> bool {
        self.inner
            .check_up_to_window(key, now_secs, max_attempts, window_secs)
            .is_ok()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.inner.len()
    }

    #[cfg(test)]
    pub(crate) fn policy(&self) -> crate::OverflowPolicy {
        self.inner.policy()
    }

    #[cfg(test)]
    pub(crate) fn max_keys(&self) -> usize {
        self.inner.max_keys()
    }
}

#[cfg(test)]
pub(crate) static TEST_OPEN_FLIGHT_CONTEXT_CALLS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[derive(Clone)]
pub struct ClubDb {
    pub(crate) pool: PgPool,
    pub(crate) account_signup_throttle: WindowThrottle,
    #[cfg(test)]
    _test_pg_lease: Option<std::sync::Arc<TestPgLease>>,
}

pub const MAX_DEVICES_PER_PILOT: usize = 10;
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceRegisterError {
    InvalidInstallId,
    CapExceeded,
    Db,
}

#[allow(dead_code)]
#[derive(Debug)]
pub enum ShareCreateError {
    Db(DbError),
    NotFound,
    NotOwner,
}

#[allow(dead_code)]
pub enum ShareRevokeError {
    Db(DbError),
    NotFound,
    NotOwner,
}
#[derive(Debug, Clone, serde::Deserialize)]
pub struct ApprovePilotCheckout {
    #[serde(rename = "type")]
    pub type_code: String,
    pub tail: Option<String>,
    pub expires_at: Option<i64>,
}
#[derive(serde::Serialize)]
pub struct AdminPendingCounts {
    pub pilots: usize,
    pub access_requests: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct PilotRow {
    #[allow(dead_code)]
    pub id: String,
    pub club_id: String,
    pub name: String,
    pub email: String,
    pub license_no: String,
    pub status: String,
    pub role: String,
    pub locale: Option<String>,
}

#[derive(Clone, Debug)]
pub struct PilotIdentity {
    pub id: String,
    pub club_id: Option<String>,
    pub account_id: Option<String>,
    #[allow(dead_code)]
    pub status: String,
    pub account_suspended: bool,
}

impl PilotIdentity {
    pub fn is_personal(&self) -> bool {
        self.club_id.is_none() && self.account_id.is_some()
    }
}

#[derive(Clone, Debug)]
pub struct FlightRow {
    #[allow(dead_code)]
    pub id: String,
    pub pilot_id: String,
    #[allow(dead_code)]
    pub aircraft_id: Option<String>,
    #[allow(dead_code)]
    pub club_id: Option<String>,
    #[allow(dead_code)]
    pub status: String,
    #[allow(dead_code)]
    pub started_at: i64,
    #[allow(dead_code)]
    pub ended_at: Option<i64>,
    #[allow(dead_code)]
    pub last_fix_at: Option<i64>,
    pub visibility: String,
    pub show_pilot_name_public: bool,
    pub tail: String,
    pub pilot_name: String,
}

pub const SHARE_LIFETIME_AFTER_END_MS: i64 = 24 * 3600 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppendFixesOutcome {
    pub accepted: usize,
    pub duplicates: usize,
    pub dropped_pre_start: usize,
}

#[derive(Debug, Clone)]
pub struct OpenFlightContext {
    pub flight_id: String,
    pub club_id: Option<String>,
    pub started_at: i64,
    pub previous_flight_ended_at: Option<i64>,
}

#[derive(Debug)]
pub enum AppendOpenFlightError {
    FlightMismatch,
    Db,
}

#[derive(Debug, Clone)]
pub struct FlightShareRow {
    pub id: String,
    pub flight_id: String,
    pub club_id: Option<String>,
    pub created_by: String,
    pub token_hash: String,
    pub created_at: i64,
    pub expires_at: Option<i64>,
    pub revoked_at: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FlightShareListItem {
    pub id: String,
    pub created_at: i64,
    pub expires_at: Option<i64>,
    pub revoked: bool,
}

#[derive(Clone, Debug)]
pub struct ResolvedShare {
    pub flight_id: String,
    pub club_id: Option<String>,
    pub pilot_id: String,
    pub tail: String,
    pub tail_source: &'static str,
    pub status: String,
}

impl ClubDb {
    pub async fn connect() -> Result<Self, DbConnectError> {
        let pool = database::connect_pool().await?;
        database::run_migrations(&pool).await?;
        let db = Self {
            pool,
            account_signup_throttle: WindowThrottle::default(),
            #[cfg(test)]
            _test_pg_lease: None,
        };
        db.bootstrap().await?;
        let _ = db.import_device_tokens_from_env().await;
        Ok(db)
    }

    #[cfg(test)]
    pub async fn open_test() -> Result<Self, DbConnectError> {
        let guard = database::acquire_test_pg_integration_lock().await;
        let pool = database::open_test_pool().await?;
        database::run_migrations(&pool).await?;
        let db = Self {
            pool,
            account_signup_throttle: WindowThrottle::default(),
            _test_pg_lease: Some(std::sync::Arc::new(TestPgLease { _guard: guard })),
        };
        db.truncate_all().await.map_err(DbConnectError::from)?;
        db.bootstrap().await?;
        Ok(db)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    async fn truncate_all(&self) -> Result<(), DbError> {
        sqlx::query(
            "TRUNCATE TABLE login_attempts, magic_send_log, password_reset_send_log, guest_sessions, magic_login_tokens, \
             webauthn_credentials, email_suppressions, audit_log, access_requests, checkins, \
             device_pair_tokens, flight_devices, fixes, flights, devices, checkouts, pilot_sessions, \
             account_sessions, club_memberships, admin_map_prefs, pilots, accounts, \
             distress_alert_track_points, distress_alert_events, distress_alerts, web_push_subscriptions, \
             club_delete_tombstone_slugs, club_delete_tombstones, \
             club_slug_registry, club_slug_history, aircraft, aircraft_types, clubs RESTART IDENTITY CASCADE",
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub(crate) async fn bootstrap(&self) -> Result<(), DbError> {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM clubs")
            .fetch_one(&self.pool)
            .await?;
        if count == 0 {
            let now = now_ms();
            let club_id = new_id();
            let slug = std::env::var("FLIGHT_CLUB_SLUG").unwrap_or_else(|_| "default".to_string());
            sqlx::query(
                "INSERT INTO clubs (id, name, slug, created_at, status, email_verified_at,
                 checkin_window_hours, latitude, longitude)
                 VALUES ($1, $2, $3, $4, 'live', $4, 12, -33.4489, -70.6693)",
            )
            .bind(club_id)
            .bind(std::env::var("FLIGHT_CLUB_NAME").unwrap_or_else(|_| "Flight Club".to_string()))
            .bind(slug)
            .bind(now)
            .execute(&self.pool)
            .await?;
        }
        if let (Ok(email), Ok(password)) = (
            std::env::var("FLIGHT_CLUB_BOOTSTRAP_ADMIN_EMAIL"),
            std::env::var("FLIGHT_CLUB_BOOTSTRAP_ADMIN_PASSWORD"),
        ) {
            if !email.is_empty() && !password.is_empty() {
                let club_id: String = sqlx::query_scalar(
                    "SELECT id FROM clubs ORDER BY created_at ASC, id ASC LIMIT 1",
                )
                .fetch_one(&self.pool)
                .await?;
                let exists: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM pilots WHERE club_id = $1 AND lower(email) = lower($2)",
                )
                .bind(&club_id)
                .bind(&email)
                .fetch_one(&self.pool)
                .await?;
                if exists == 0 {
                    let hash =
                        auth::hash_password(&password).map_err(|_| DbError::protocol("hash"))?;
                    let boot_now = now_ms();
                    let pilot_id = new_id();
                    sqlx::query(
                        "INSERT INTO pilots (id, club_id, name, email, license_no, status, role,
                         password_hash, created_at)
                         VALUES ($1, $2, $3, $4, '', 'approved', 'admin', $5, $6)",
                    )
                    .bind(&pilot_id)
                    .bind(&club_id)
                    .bind("Admin")
                    .bind(&email)
                    .bind(&hash)
                    .bind(boot_now)
                    .execute(&self.pool)
                    .await?;
                    self.ensure_membership_row(&pilot_id, &club_id, "admin", "approved")
                        .await?;
                }
            }
        }
        Ok(())
    }

    pub async fn default_club_id(&self) -> Result<String, DbError> {
        sqlx::query_scalar("SELECT id FROM clubs ORDER BY created_at ASC, id ASC LIMIT 1")
            .fetch_one(&self.pool)
            .await
    }

    pub async fn register(
        &self,
        club_id: &str,
        name: &str,
        email: &str,
        license_no: &str,
        password: &str,
    ) -> Result<String, RegisterError> {
        let now = now_ms();
        let (pilot_id, _) = self
            .register_into_account(club_id, name, email, license_no, password, now)
            .await?;
        Ok(pilot_id)
    }

    #[allow(dead_code)]
    pub async fn login(
        &self,
        club_id: &str,
        email: &str,
        password: &str,
        now: i64,
    ) -> Result<(String, PilotRow), LoginError> {
        self.login_password(club_id, email, password, now, "127.0.0.1")
            .await
    }

    pub async fn logout(&self, session_id: &str) -> Result<(), DbError> {
        let session_db_id = auth::digest_token(session_id);
        sqlx::query("DELETE FROM pilot_sessions WHERE id = $1")
            .bind(&session_db_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn revoke_pilot_live_sessions(&self, pilot_id: &str) -> Result<(), DbError> {
        sqlx::query("DELETE FROM pilot_sessions WHERE pilot_id = $1")
            .bind(pilot_id)
            .execute(&self.pool)
            .await?;
        if let Some(aid) =
            sqlx::query_scalar::<_, Option<String>>("SELECT account_id FROM pilots WHERE id = $1")
                .bind(pilot_id)
                .fetch_optional(&self.pool)
                .await?
                .flatten()
        {
            sqlx::query(
                "UPDATE account_sessions SET compat_pilot_session = NULL WHERE account_id = $1",
            )
            .bind(&aid)
            .execute(&self.pool)
            .await?;
        }
        Ok(())
    }

    pub async fn pilot_from_session(&self, session_id: &str, now: i64) -> Option<PilotRow> {
        let session_db_id = auth::digest_token(session_id);
        self.pilot_from_pilot_session_db_id(&session_db_id, now)
            .await
    }

    pub async fn pilot_from_pilot_session_db_id(
        &self,
        session_db_id: &str,
        now: i64,
    ) -> Option<PilotRow> {
        let row = sqlx::query(
            "SELECT p.id, p.club_id, p.name, p.email, p.license_no, p.status, p.role, p.locale
             FROM pilot_sessions s
             JOIN pilots p ON p.id = s.pilot_id
             WHERE s.id = $1 AND s.expires_at > $2 AND p.club_id IS NOT NULL",
        )
        .bind(session_db_id)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .ok()??;
        Some(PilotRow {
            id: row.try_get(0).ok()?,
            club_id: row.try_get(1).ok()?,
            name: row.try_get(2).ok()?,
            email: row.try_get(3).ok()?,
            license_no: row.try_get(4).ok()?,
            status: row.try_get(5).ok()?,
            role: row.try_get(6).ok()?,
            locale: row.try_get(7).ok()?,
        })
    }

    /// Sliding renewal for active `pilot_sessions` (`fv_club_session`), keeping the same
    /// session id and throttling DB writes to at most once every `SESSION_RENEW_THROTTLE_SEC`.
    pub async fn maybe_renew_pilot_session(
        &self,
        session_id: &str,
        now: i64,
    ) -> Result<bool, DbError> {
        let session_db_id = auth::digest_token(session_id);
        let new_exp = now + auth::SESSION_TTL_SEC * 1000;
        let renew_before = new_exp - auth::SESSION_RENEW_THROTTLE_SEC * 1000;
        let row = sqlx::query(
            "SELECT s.expires_at, c.suspended_at, a.suspended_at
             FROM pilot_sessions s
             JOIN pilots p ON p.id = s.pilot_id
             JOIN clubs c ON c.id = p.club_id
             LEFT JOIN accounts a ON a.id = p.account_id
             WHERE s.id = $1",
        )
        .bind(&session_db_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(false);
        };
        let expires_at: i64 = row.try_get(0)?;
        let club_suspended: Option<i64> = row.try_get(1).ok().flatten();
        let acct_suspended: Option<i64> = row.try_get(2).ok().flatten();
        if club_suspended.is_some()
            || acct_suspended.is_some()
            || expires_at <= now
            || expires_at > renew_before
        {
            return Ok(false);
        }
        let updated = sqlx::query(
            "UPDATE pilot_sessions SET expires_at = $1
             WHERE id = $2 AND expires_at > $3 AND expires_at <= $4",
        )
        .bind(new_exp)
        .bind(&session_db_id)
        .bind(now)
        .bind(renew_before)
        .execute(&self.pool)
        .await?;
        Ok(updated.rows_affected() > 0)
    }

    pub async fn viewer_from_pilot_row(&self, pilot: &PilotRow) -> Viewer {
        let (role_s, status_s) = self
            .membership_in_club(&pilot.id, &pilot.club_id)
            .await
            .unwrap_or_else(|| (pilot.role.clone(), pilot.status.clone()));
        let status = match status_s.as_str() {
            "active" | "approved" => PilotStatus::Approved,
            _ => PilotStatus::Pending,
        };
        let role = match role_s.as_str() {
            "admin" => PilotRole::Admin,
            _ => PilotRole::Pilot,
        };
        Viewer::Pilot {
            id: pilot.id.clone(),
            status,
            role,
        }
    }

    pub async fn viewer_from_session(&self, session_id: Option<&str>, now: i64) -> Viewer {
        let Some(session_id) = session_id else {
            return Viewer::Anonymous;
        };
        let Some(pilot) = self.pilot_from_session(session_id, now).await else {
            return Viewer::Anonymous;
        };
        self.viewer_from_pilot_row(&pilot).await
    }

    pub async fn viewer_with_pilot(
        &self,
        session_id: Option<&str>,
        now: i64,
    ) -> (Viewer, Option<PilotRow>) {
        let Some(session_id) = session_id else {
            return (Viewer::Anonymous, None);
        };
        let Some(pilot) = self.pilot_from_session(session_id, now).await else {
            return (Viewer::Anonymous, None);
        };
        let viewer = self.viewer_from_session(Some(session_id), now).await;
        (viewer, Some(pilot))
    }

    #[allow(dead_code)]
    pub async fn approve_pilot(&self, pilot_id: &str) -> Result<(), DbError> {
        let pre_account_id: Option<String> =
            sqlx::query_scalar("SELECT account_id FROM pilots WHERE id = $1")
                .bind(pilot_id)
                .fetch_optional(&self.pool)
                .await?
                .flatten();
        let mut tx = self.pool.begin().await?;
        if let Some(ref aid) = pre_account_id {
            if !crate::club::db_account::lock_account_for_membership_change(&mut tx, aid).await? {
                let _ = tx.rollback().await;
                return Err(DbError::protocol("missing account"));
            }
        }
        let row = sqlx::query("SELECT club_id, account_id FROM pilots WHERE id = $1 FOR UPDATE")
            .bind(pilot_id)
            .fetch_optional(&mut *tx)
            .await?;
        let Some(row) = row else {
            let _ = tx.rollback().await;
            return Err(DbError::protocol("cannot approve personal pilot"));
        };
        let club_id: Option<String> = row.try_get(0).ok().flatten();
        let cur_account_id: Option<String> = row.try_get(1).ok().flatten();
        let Some(club_id) = club_id else {
            let _ = tx.rollback().await;
            return Err(DbError::protocol("cannot approve personal pilot"));
        };
        if pre_account_id.is_some() && cur_account_id != pre_account_id {
            let _ = tx.rollback().await;
            return Err(DbError::protocol("missing account"));
        }
        sqlx::query("UPDATE pilots SET status = 'approved' WHERE id = $1 AND club_id IS NOT NULL")
            .bind(pilot_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO club_memberships (id, pilot_id, club_id, role, status, created_at)
             VALUES ($1, $2, $3, 'pilot', 'active', $4)
             ON CONFLICT(pilot_id, club_id) DO UPDATE SET
               role = excluded.role,
               status = excluded.status",
        )
        .bind(new_id())
        .bind(pilot_id)
        .bind(&club_id)
        .bind(now_ms())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn checkout_ok(
        pool: &PgPool,
        pilot_id: &str,
        aircraft_id: &str,
        now: i64,
    ) -> Result<bool, DbError> {
        let row = sqlx::query("SELECT type_id, active FROM aircraft WHERE id = $1")
            .bind(aircraft_id)
            .fetch_optional(pool)
            .await?;
        let Some(row) = row else {
            return Ok(false);
        };
        let type_id: String = row.try_get(0)?;
        let active: bool = row.try_get(1)?;
        if !active {
            return Ok(false);
        }
        let aircraft_club: String =
            sqlx::query_scalar("SELECT club_id FROM aircraft WHERE id = $1")
                .bind(aircraft_id)
                .fetch_optional(pool)
                .await?
                .unwrap_or_default();
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM checkouts c
             WHERE c.pilot_id = $1
               AND (c.expires_at IS NULL OR c.expires_at > $2)
               AND (c.club_id IS NULL OR c.club_id = $5)
               AND (
                 (c.aircraft_id = $3) OR
                 (c.aircraft_id IS NULL AND c.type_id = $4)
               )",
        )
        .bind(pilot_id)
        .bind(now)
        .bind(aircraft_id)
        .bind(type_id)
        .bind(&aircraft_club)
        .fetch_one(pool)
        .await?;
        Ok(count > 0)
    }

    async fn effective_club_for_tails(
        &self,
        pilot_id: &str,
        now: i64,
    ) -> Result<Option<String>, DbError> {
        let home: Option<String> = self.pilot_club_id_opt(pilot_id).await?;
        let checkin_club: Option<String> = sqlx::query_scalar(
            "SELECT club_id FROM checkins
             WHERE outcome = 'ok' AND pilot_id = $1
               AND expires_at IS NOT NULL AND expires_at > $2
             ORDER BY expires_at DESC LIMIT 1",
        )
        .bind(pilot_id)
        .bind(now)
        .fetch_optional(&self.pool)
        .await?;
        Ok(checkin_club.or(home))
    }

    pub async fn me_tails(&self, pilot_id: &str, now: i64) -> Result<Vec<TailInfo>, DbError> {
        let Some(club_id) = self.effective_club_for_tails(pilot_id, now).await? else {
            return Ok(Vec::new());
        };
        let rows = sqlx::query(
            "SELECT a.id, a.tail, t.code
             FROM aircraft a
             JOIN aircraft_types t ON t.id = a.type_id
             WHERE a.active = true AND a.club_id = $1",
        )
        .bind(&club_id)
        .fetch_all(&self.pool)
        .await?;
        let mut out = Vec::new();
        for row in rows {
            let id: String = row.try_get(0)?;
            let tail: String = row.try_get(1)?;
            let type_code: String = row.try_get(2)?;
            if Self::checkout_ok(&self.pool, pilot_id, &id, now).await? {
                out.push(TailInfo {
                    id,
                    tail,
                    type_code,
                });
            }
        }
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn start_flight_atomic(
        &self,
        pilot_id: &str,
        device_id: &str,
        tail: &str,
        visibility: FlightVisibility,
        show_pilot_name_public: bool,
        trail_minutes: Option<crate::club::trail::TrailMinutes>,
        now: i64,
    ) -> Result<String, StartFlightError> {
        if self.device_pilot_id(device_id).await.as_deref() != Some(pilot_id) {
            return Err(StartFlightError::DeviceMismatch);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| StartFlightError::NoTail)?;
        let result: Result<String, StartFlightError> = {
            let dev_owner: Option<String> =
                sqlx::query_scalar("SELECT pilot_id FROM devices WHERE id = $1")
                    .bind(device_id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(|_| StartFlightError::DeviceMismatch)?;
            if dev_owner.as_deref() != Some(pilot_id) {
                Err(StartFlightError::DeviceMismatch)?;
            }
            let checkin_club: String = sqlx::query_scalar(
                "SELECT club_id FROM checkins
                 WHERE outcome = 'ok' AND pilot_id = $1
                   AND expires_at IS NOT NULL AND expires_at > $2
                   AND (device_id IS NULL OR device_id = $3)
                 ORDER BY expires_at DESC LIMIT 1",
            )
            .bind(pilot_id)
            .bind(now)
            .bind(device_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| StartFlightError::NoCheckin)?;
            let aircraft_id: Option<String> = sqlx::query_scalar(
                "SELECT id FROM aircraft WHERE tail = $1 AND club_id = $2 AND active = true",
            )
            .bind(tail)
            .bind(&checkin_club)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| StartFlightError::NoTail)?;
            let aircraft_id = aircraft_id.ok_or(StartFlightError::NoTail)?;
            let type_code: String = sqlx::query_scalar(
                "SELECT t.code FROM aircraft a
                 JOIN aircraft_types t ON t.id = a.type_id
                 WHERE a.id = $1",
            )
            .bind(&aircraft_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| StartFlightError::NoTail)?;
            if !Self::checkout_ok(&self.pool, pilot_id, &aircraft_id, now)
                .await
                .map_err(|_| StartFlightError::NoTail)?
            {
                Err(StartFlightError::NotCleared {
                    tail: tail.to_string(),
                    type_code,
                })?;
            }
            let pilot_active: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM flights WHERE pilot_id = $1 AND status = 'active'",
            )
            .bind(pilot_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| StartFlightError::NoTail)?;
            if pilot_active > 0 {
                Err(StartFlightError::AlreadyActive)?;
            }
            let device_active: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM flights f
                 JOIN flight_devices fd ON fd.flight_id = f.id
                 WHERE fd.device_id = $1 AND f.status = 'active'",
            )
            .bind(device_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| StartFlightError::NoTail)?;
            if device_active > 0 {
                Err(StartFlightError::AlreadyActive)?;
            }
            let club_id = checkin_club;
            let checkins: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM checkins
                 WHERE outcome = 'ok' AND pilot_id = $1 AND club_id = $2
                   AND expires_at IS NOT NULL AND expires_at > $3
                   AND (device_id IS NULL OR device_id = $4)",
            )
            .bind(pilot_id)
            .bind(&club_id)
            .bind(now)
            .bind(device_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| StartFlightError::NoCheckin)?;
            if checkins == 0 {
                Err(StartFlightError::NoCheckin)?;
            }
            let flight_id = new_id();
            sqlx::query(
                "INSERT INTO flights (id, pilot_id, aircraft_id, club_id, status, started_at, visibility, show_pilot_name_public, trail_minutes)
                 VALUES ($1, $2, $3, $4, 'active', $5, $6, $7, $8)",
            )
            .bind(&flight_id)
            .bind(pilot_id)
            .bind(&aircraft_id)
            .bind(&club_id)
            .bind(now)
            .bind(visibility.as_str())
            .bind(show_pilot_name_public)
            .bind(trail_minutes.map(crate::club::trail::TrailMinutes::as_i16))
            .execute(&mut *tx)
            .await
            .map_err(|_| StartFlightError::NoTail)?;
            sqlx::query("INSERT INTO flight_devices (flight_id, device_id) VALUES ($1, $2)")
                .bind(&flight_id)
                .bind(device_id)
                .execute(&mut *tx)
                .await
                .map_err(|_| StartFlightError::NoTail)?;
            Ok(flight_id)
        };
        match &result {
            Ok(_) => tx.commit().await.map_err(|_| StartFlightError::NoTail)?,
            Err(_) => {
                let _ = tx.rollback().await;
            }
        }
        result
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn start_flight_with_trail(
        &self,
        pilot_id: &str,
        device_id: &str,
        tail: &str,
        visibility: FlightVisibility,
        show_pilot_name_public: bool,
        trail_minutes: Option<crate::club::trail::TrailMinutes>,
        now: i64,
    ) -> Result<String, StartFlightError> {
        self.start_flight_atomic(
            pilot_id,
            device_id,
            tail,
            visibility,
            show_pilot_name_public,
            trail_minutes,
            now,
        )
        .await
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn start_flight(
        &self,
        pilot_id: &str,
        device_id: &str,
        tail: &str,
        visibility: FlightVisibility,
        show_pilot_name_public: bool,
        now: i64,
    ) -> Result<String, StartFlightError> {
        self.start_flight_with_trail(
            pilot_id,
            device_id,
            tail,
            visibility,
            show_pilot_name_public,
            None,
            now,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn start_personal_flight_atomic(
        &self,
        pilot_id: &str,
        account_id: &str,
        device_id: &str,
        tail: &str,
        visibility: FlightVisibility,
        show_pilot_name_public: bool,
        trail_minutes: Option<crate::club::trail::TrailMinutes>,
        now: i64,
    ) -> Result<String, StartFlightError> {
        let Some(ident) = self.pilot_identity(pilot_id).await else {
            return Err(StartFlightError::DeviceMismatch);
        };
        if !ident.is_personal()
            || ident.account_id.as_deref() != Some(account_id)
            || ident.account_suspended
        {
            return Err(StartFlightError::DeviceMismatch);
        }
        if self.device_pilot_id(device_id).await.as_deref() != Some(pilot_id) {
            return Err(StartFlightError::DeviceMismatch);
        }
        if visibility == FlightVisibility::Club {
            return Err(StartFlightError::ClubVisibilityRequiresClub);
        }
        let tail_text = normalize_free_tail(tail).map_err(|_| StartFlightError::InvalidTail)?;
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| StartFlightError::InvalidTail)?;
        let result: Result<String, StartFlightError> = {
            let dev_owner: Option<String> =
                sqlx::query_scalar("SELECT pilot_id FROM devices WHERE id = $1")
                    .bind(device_id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(|_| StartFlightError::DeviceMismatch)?;
            if dev_owner.as_deref() != Some(pilot_id) {
                Err(StartFlightError::DeviceMismatch)?;
            }
            let pilot_active: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM flights WHERE pilot_id = $1 AND status = 'active'",
            )
            .bind(pilot_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| StartFlightError::AlreadyActive)?;
            if pilot_active > 0 {
                Err(StartFlightError::AlreadyActive)?;
            }
            let device_active: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM flights f
                 JOIN flight_devices fd ON fd.flight_id = f.id
                 WHERE fd.device_id = $1 AND f.status = 'active'",
            )
            .bind(device_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| StartFlightError::AlreadyActive)?;
            if device_active > 0 {
                Err(StartFlightError::AlreadyActive)?;
            }
            let flight_id = new_id();
            sqlx::query(
                "INSERT INTO flights (id, pilot_id, aircraft_id, club_id, tail_text, owner_account_id, status, started_at, visibility, show_pilot_name_public, trail_minutes)
                 VALUES ($1, $2, NULL, NULL, $3, $4, 'active', $5, $6, $7, $8)",
            )
            .bind(&flight_id)
            .bind(pilot_id)
            .bind(&tail_text)
            .bind(account_id)
            .bind(now)
            .bind(visibility.as_str())
            .bind(show_pilot_name_public)
            .bind(trail_minutes.map(crate::club::trail::TrailMinutes::as_i16))
            .execute(&mut *tx)
            .await
            .map_err(|_| StartFlightError::InvalidTail)?;
            sqlx::query("INSERT INTO flight_devices (flight_id, device_id) VALUES ($1, $2)")
                .bind(&flight_id)
                .bind(device_id)
                .execute(&mut *tx)
                .await
                .map_err(|_| StartFlightError::InvalidTail)?;
            Ok(flight_id)
        };
        match &result {
            Ok(_) => tx
                .commit()
                .await
                .map_err(|_| StartFlightError::InvalidTail)?,
            Err(_) => {
                let _ = tx.rollback().await;
            }
        }
        result
    }

    pub async fn patch_flight(
        &self,
        pilot_id: &str,
        flight_id: &str,
        visibility: Option<FlightVisibility>,
        show_pilot_name_public: Option<bool>,
    ) -> Result<(), PatchError> {
        let row = sqlx::query("SELECT pilot_id, club_id FROM flights WHERE id = $1")
            .bind(flight_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|_| PatchError::NotFound)?;
        let Some(row) = row else {
            return Err(PatchError::NotFound);
        };
        let owner: String = row.try_get(0).map_err(|_| PatchError::NotFound)?;
        let club_id: Option<String> = row.try_get(1).ok().flatten();
        if owner != pilot_id {
            return Err(PatchError::Forbidden);
        }
        if let Some(v) = visibility {
            if v == FlightVisibility::Club && club_id.is_none() {
                return Err(PatchError::ClubVisibilityRequiresClub);
            }
            sqlx::query("UPDATE flights SET visibility = $1 WHERE id = $2")
                .bind(v.as_str())
                .bind(flight_id)
                .execute(&self.pool)
                .await
                .map_err(|_| PatchError::NotFound)?;
        }
        if let Some(flag) = show_pilot_name_public {
            sqlx::query("UPDATE flights SET show_pilot_name_public = $1 WHERE id = $2")
                .bind(flag)
                .bind(flight_id)
                .execute(&self.pool)
                .await
                .map_err(|_| PatchError::NotFound)?;
        }
        Ok(())
    }

    pub async fn end_flight(
        &self,
        pilot_id: &str,
        flight_id: &str,
        now: i64,
    ) -> Result<(), EndError> {
        let row = sqlx::query("SELECT pilot_id, status FROM flights WHERE id = $1")
            .bind(flight_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|_| EndError::NotFound)?;
        let Some(row) = row else {
            return Err(EndError::NotFound);
        };
        let owner: String = row.try_get(0).map_err(|_| EndError::NotFound)?;
        let status: String = row.try_get(1).map_err(|_| EndError::NotFound)?;
        if owner != pilot_id {
            return Err(EndError::Forbidden);
        }
        if status != "active" {
            return Err(EndError::NotActive);
        }
        sqlx::query("UPDATE flights SET status = 'ended', ended_at = $1 WHERE id = $2")
            .bind(now)
            .bind(flight_id)
            .execute(&self.pool)
            .await
            .map_err(|_| EndError::NotFound)?;
        Ok(())
    }

    pub async fn device_pilot_id(&self, device_id: &str) -> Option<String> {
        sqlx::query_scalar("SELECT pilot_id FROM devices WHERE id = $1")
            .bind(device_id)
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten()
    }

    pub async fn resolve_device_token(&self, token: &str) -> Option<String> {
        let hash = digest_token(token);
        sqlx::query_scalar("SELECT id FROM devices WHERE token_hash = $1")
            .bind(hash)
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten()
    }

    #[allow(dead_code)]
    pub async fn club_id_for_device(&self, device_id: &str) -> Option<String> {
        sqlx::query_scalar::<_, Option<String>>(
            "SELECT p.club_id FROM devices d
             JOIN pilots p ON p.id = d.pilot_id
             WHERE d.id = $1",
        )
        .bind(device_id)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten()
        .flatten()
    }

    pub async fn pilot_status(&self, pilot_id: &str) -> Result<String, DbError> {
        sqlx::query_scalar("SELECT status FROM pilots WHERE id = $1")
            .bind(pilot_id)
            .fetch_one(&self.pool)
            .await
    }

    /// Rotate the bearer token for an existing device. Returns `None` when the device is gone.
    /// The raw token is only returned to the caller that just minted it; never log it.
    pub async fn rotate_device_token(&self, device_id: &str) -> Option<String> {
        let token = new_device_token();
        let hash = digest_token(&token);
        let changed = sqlx::query("UPDATE devices SET token_hash = $1 WHERE id = $2")
            .bind(&hash)
            .bind(device_id)
            .execute(&self.pool)
            .await
            .ok()?
            .rows_affected();
        if changed > 0 {
            let _ = sqlx::query("DELETE FROM device_pair_tokens WHERE device_id = $1")
                .bind(device_id)
                .execute(&self.pool)
                .await;
            Some(token)
        } else {
            None
        }
    }

    /// Club where this device's pilot has a live (unexpired) check-in.
    pub async fn club_id_for_device_checkin(&self, device_id: &str, now: i64) -> Option<String> {
        sqlx::query_scalar(
            "SELECT c.club_id FROM checkins c
             JOIN devices d ON d.pilot_id = c.pilot_id
             WHERE d.id = $1 AND c.outcome = 'ok'
               AND c.expires_at IS NOT NULL AND c.expires_at > $2
             ORDER BY c.expires_at DESC LIMIT 1",
        )
        .bind(device_id)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten()
    }

    pub async fn club_id_for_flight(&self, flight_id: &str) -> Option<String> {
        sqlx::query_scalar::<_, Option<String>>("SELECT club_id FROM flights WHERE id = $1")
            .bind(flight_id)
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten()
            .flatten()
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn club_id_for_aircraft_tail(&self, club_id: &str, tail: &str) -> Option<String> {
        sqlx::query_scalar(
            "SELECT club_id FROM aircraft WHERE club_id = $1 AND tail = $2 AND active = true LIMIT 1",
        )
        .bind(club_id)
        .bind(tail.trim())
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten()
    }

    /// Same club `start_flight_atomic` would use (check-in target club + tail in that club).
    pub async fn club_id_for_start_flight(
        &self,
        pilot_id: &str,
        device_id: &str,
        tail: &str,
        now: i64,
    ) -> Option<String> {
        let checkin_club: String = sqlx::query_scalar(
            "SELECT club_id FROM checkins
             WHERE outcome = 'ok' AND pilot_id = $1
               AND expires_at IS NOT NULL AND expires_at > $2
               AND (device_id IS NULL OR device_id = $3)
             ORDER BY expires_at DESC LIMIT 1",
        )
        .bind(pilot_id)
        .bind(now)
        .bind(device_id)
        .fetch_optional(&self.pool)
        .await
        .ok()??;
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(
                SELECT 1 FROM aircraft
                WHERE tail = $1 AND club_id = $2 AND active = true
            )",
        )
        .bind(tail.trim())
        .bind(&checkin_club)
        .fetch_one(&self.pool)
        .await
        .ok()?;
        if exists {
            Some(checkin_club)
        } else {
            None
        }
    }

    async fn previous_flight_ended_at_for_device<'e, E>(
        executor: E,
        current_flight_id: &str,
        device_id: &str,
        pilot_id: &str,
        account_id: Option<&str>,
    ) -> Result<Option<i64>, DbError>
    where
        E: sqlx::Executor<'e, Database = sqlx::Postgres>,
    {
        let ended_at: Option<i64> = sqlx::query_scalar(
            "SELECT MAX(prev.ended_at)
             FROM flights prev
             LEFT JOIN pilots prev_p ON prev_p.id = prev.pilot_id
             WHERE prev.id <> $1
               AND prev.ended_at IS NOT NULL
               AND (
                   EXISTS (
                       SELECT 1 FROM flight_devices pfd
                       WHERE pfd.flight_id = prev.id AND pfd.device_id = $2
                   )
                   OR prev.pilot_id = $3
                   OR (
                       $4::text IS NOT NULL
                       AND (
                           prev.owner_account_id = $4
                           OR prev_p.account_id = $4
                       )
                   )
               )",
        )
        .bind(current_flight_id)
        .bind(device_id)
        .bind(pilot_id)
        .bind(account_id)
        .fetch_one(executor)
        .await?;
        Ok(ended_at)
    }

    /// Lightweight open-flight id lookup for ingest mismatch throttling (L-98).
    pub async fn open_flight_id_for_device(&self, device_id: &str) -> Option<String> {
        sqlx::query_scalar(
            "SELECT f.id
             FROM flights f
             JOIN flight_devices fd ON fd.flight_id = f.id
             JOIN devices d ON d.id = fd.device_id
             JOIN pilots dp ON dp.id = d.pilot_id
             WHERE fd.device_id = $1
               AND f.status = 'active'
               AND f.ended_at IS NULL
               AND f.pilot_id = d.pilot_id
               AND (
                   f.owner_account_id IS NULL
                   OR (dp.account_id IS NOT NULL AND f.owner_account_id = dp.account_id)
               )
               AND (
                   f.club_id IS NOT NULL
                   OR (dp.club_id IS NULL AND dp.account_id IS NOT NULL AND f.owner_account_id = dp.account_id)
               )
             ORDER BY f.started_at DESC
             LIMIT 1",
        )
        .bind(device_id)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten()
    }

    /// Resolve the currently open active flight bound to `device_id`, enforcing that
    /// the flight is still open (`status = 'active' AND ended_at IS NULL`) and owned
    /// by the device's pilot/account (both club and club-less flights).
    pub async fn open_flight_context_for_device(
        &self,
        device_id: &str,
    ) -> Option<OpenFlightContext> {
        #[cfg(test)]
        TEST_OPEN_FLIGHT_CONTEXT_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let row = sqlx::query(
            "SELECT f.id, f.club_id, f.started_at, f.pilot_id, dp.account_id
             FROM flights f
             JOIN flight_devices fd ON fd.flight_id = f.id
             JOIN devices d ON d.id = fd.device_id
             JOIN pilots dp ON dp.id = d.pilot_id
             WHERE fd.device_id = $1
               AND f.status = 'active'
               AND f.ended_at IS NULL
               AND f.pilot_id = d.pilot_id
               AND (
                   f.owner_account_id IS NULL
                   OR (dp.account_id IS NOT NULL AND f.owner_account_id = dp.account_id)
               )
               AND (
                   f.club_id IS NOT NULL
                   OR (dp.club_id IS NULL AND dp.account_id IS NOT NULL AND f.owner_account_id = dp.account_id)
               )
             ORDER BY f.started_at DESC
             LIMIT 1",
        )
        .bind(device_id)
        .fetch_optional(&self.pool)
        .await
        .ok()??;
        let flight_id: String = row.try_get(0).ok()?;
        let club_id: Option<String> = row.try_get(1).ok().flatten();
        let started_at: i64 = row.try_get(2).ok()?;
        let pilot_id: String = row.try_get(3).ok()?;
        let account_id: Option<String> = row.try_get(4).ok().flatten();
        let previous_flight_ended_at = Self::previous_flight_ended_at_for_device(
            &self.pool,
            &flight_id,
            device_id,
            &pilot_id,
            account_id.as_deref(),
        )
        .await
        .ok()
        .flatten();
        Some(OpenFlightContext {
            flight_id,
            club_id,
            started_at,
            previous_flight_ended_at,
        })
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn open_flight_for_device(&self, device_id: &str) -> Option<String> {
        self.open_flight_context_for_device(device_id)
            .await
            .map(|ctx| ctx.flight_id)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn append_fix(
        &self,
        flight_id: &str,
        device_id: &str,
        fix: &LiveFix,
    ) -> Result<(), DbError> {
        self.append_fixes(flight_id, device_id, std::slice::from_ref(fix))
            .await
            .map(|_| ())
    }

    pub async fn append_fixes(
        &self,
        flight_id: &str,
        device_id: &str,
        fixes: &[LiveFix],
    ) -> Result<usize, DbError> {
        Ok(self
            .append_fixes_with_counts(flight_id, device_id, fixes)
            .await?
            .accepted)
    }

    pub(crate) async fn insert_fixes_in_tx(
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        flight_id: &str,
        device_id: &str,
        pilot_id: Option<&str>,
        fixes: &[LiveFix],
    ) -> Result<AppendFixesOutcome, DbError> {
        // Sort by device timestamp ascending so out-of-order batches are inserted deterministically
        // and the chronologically newest fix drives monotonic position updates.
        let mut ordered: Vec<&LiveFix> = fixes.iter().collect();
        ordered.sort_by_key(|f| f.t);
        let mut accepted = 0usize;
        let mut duplicates = 0usize;
        let rx_now = now_ms();
        for fix in &ordered {
            let changed = sqlx::query(
                "INSERT INTO fixes (flight_id, device_id, t_ms, received_at, lat, lon, alt, alt_ref, speed, course, accuracy)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
                 ON CONFLICT (flight_id, device_id, t_ms) DO NOTHING",
            )
            .bind(flight_id)
            .bind(device_id)
            .bind(fix.t)
            .bind(rx_now)
            .bind(fix.lat)
            .bind(fix.lon)
            .bind(fix.alt)
            .bind(fix.alt_ref.as_deref())
            .bind(fix.speed)
            .bind(fix.course)
            .bind(fix.accuracy)
            .execute(&mut **tx)
            .await?
            .rows_affected();
            if changed > 0 {
                accepted += usize::try_from(changed).unwrap_or(0);
            } else {
                duplicates += 1;
            }
        }
        let max_fix = ordered[ordered.len() - 1];
        // Monotonic: late or out-of-order batches must never move `last_fix_at` backwards.
        sqlx::query(
            "UPDATE flights SET last_fix_at = GREATEST(COALESCE(last_fix_at, $1), $1) WHERE id = $2",
        )
        .bind(max_fix.t)
        .bind(flight_id)
        .execute(&mut **tx)
        .await?;
        let owner_pilot_id = match pilot_id {
            Some(pid) => Some(pid.to_string()),
            None => sqlx::query_scalar::<_, String>("SELECT pilot_id FROM flights WHERE id = $1")
                .bind(flight_id)
                .fetch_optional(&mut **tx)
                .await
                .ok()
                .flatten(),
        };
        if let Some(pid) = owner_pilot_id {
            // Monotonic: never move pilot's last known position backwards on late/out-of-order fixes.
            let _ = sqlx::query(
                "UPDATE pilots
                 SET last_latitude = $1, last_longitude = $2, last_position_at = $3
                 WHERE id = $4 AND (last_position_at IS NULL OR last_position_at < $3)",
            )
            .bind(max_fix.lat)
            .bind(max_fix.lon)
            .bind(max_fix.t)
            .bind(pid)
            .execute(&mut **tx)
            .await;
        }
        Ok(AppendFixesOutcome {
            accepted,
            duplicates,
            dropped_pre_start: 0,
        })
    }

    pub async fn append_fixes_with_counts(
        &self,
        flight_id: &str,
        device_id: &str,
        fixes: &[LiveFix],
    ) -> Result<AppendFixesOutcome, DbError> {
        if fixes.is_empty() {
            return Ok(AppendFixesOutcome {
                accepted: 0,
                duplicates: 0,
                dropped_pre_start: 0,
            });
        }
        let mut tx = self.pool.begin().await?;
        let outcome = Self::insert_fixes_in_tx(&mut tx, flight_id, device_id, None, fixes).await?;
        tx.commit().await?;
        Ok(outcome)
    }

    /// Transactionally verify that `flight_id` is still open and owned by `device_id`'s
    /// pilot/account (`FOR SHARE OF f`) before appending `fixes`, preventing races with
    /// concurrent flight close or device/ownership changes. When `omit_flight_id` is true
    /// (M-32), also enforces the fail-closed previous-flight lower bound inside the transaction.
    pub async fn append_fixes_for_open_flight(
        &self,
        flight_id: &str,
        device_id: &str,
        fixes: &[LiveFix],
        omit_flight_id: bool,
    ) -> Result<AppendFixesOutcome, AppendOpenFlightError> {
        if fixes.is_empty() {
            return Ok(AppendFixesOutcome {
                accepted: 0,
                duplicates: 0,
                dropped_pre_start: 0,
            });
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AppendOpenFlightError::Db)?;
        let row = sqlx::query(
            "SELECT f.pilot_id, dp.account_id, f.started_at
             FROM flights f
             JOIN flight_devices fd ON fd.flight_id = f.id
             JOIN devices d ON d.id = fd.device_id
             JOIN pilots dp ON dp.id = d.pilot_id
             WHERE f.id = $1
               AND fd.device_id = $2
               AND f.status = 'active'
               AND f.ended_at IS NULL
               AND f.pilot_id = d.pilot_id
               AND (
                   f.owner_account_id IS NULL
                   OR (dp.account_id IS NOT NULL AND f.owner_account_id = dp.account_id)
               )
               AND (
                   f.club_id IS NOT NULL
                   OR (dp.club_id IS NULL AND dp.account_id IS NOT NULL AND f.owner_account_id = dp.account_id)
               )
             FOR SHARE OF f",
        )
        .bind(flight_id)
        .bind(device_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AppendOpenFlightError::Db)?;
        let Some(row) = row else {
            let _ = tx.rollback().await;
            return Err(AppendOpenFlightError::FlightMismatch);
        };
        let pilot_id: String = row.try_get(0).map_err(|_| AppendOpenFlightError::Db)?;
        let account_id: Option<String> = row.try_get(1).ok().flatten();
        let started_at: i64 = row.try_get(2).map_err(|_| AppendOpenFlightError::Db)?;

        let mut filtered: Vec<LiveFix> = Vec::new();
        let mut tx_dropped = 0usize;
        let to_insert: &[LiveFix] = if omit_flight_id {
            let prev_end = Self::previous_flight_ended_at_for_device(
                &mut *tx,
                flight_id,
                device_id,
                &pilot_id,
                account_id.as_deref(),
            )
            .await
            .map_err(|_| AppendOpenFlightError::Db)?;
            let min_allowed_t = crate::live::effective_pre_start_min_t(started_at, prev_end, true);
            for fix in fixes {
                if fix.t < min_allowed_t {
                    tx_dropped += 1;
                } else {
                    filtered.push(fix.clone());
                }
            }
            if filtered.is_empty() {
                tx.commit().await.map_err(|_| AppendOpenFlightError::Db)?;
                return Ok(AppendFixesOutcome {
                    accepted: 0,
                    duplicates: 0,
                    dropped_pre_start: tx_dropped,
                });
            }
            &filtered
        } else {
            fixes
        };

        let mut outcome =
            Self::insert_fixes_in_tx(&mut tx, flight_id, device_id, Some(&pilot_id), to_insert)
                .await
                .map_err(|_| AppendOpenFlightError::Db)?;
        outcome.dropped_pre_start = tx_dropped;
        tx.commit().await.map_err(|_| AppendOpenFlightError::Db)?;
        Ok(outcome)
    }

    pub async fn auto_end_idle(&self, idle_ms: i64, now: i64) -> Result<usize, DbError> {
        let cutoff = now - idle_ms;
        let updated = sqlx::query("UPDATE flights SET status = 'ended', ended_at = $1
                 WHERE status = 'active' AND (last_fix_at IS NULL AND started_at < $2 OR last_fix_at < $2)").bind(now).bind(cutoff).execute(&self.pool).await?;
        Ok(updated.rows_affected() as usize)
    }

    pub async fn get_flight(&self, flight_id: &str) -> Option<FlightRow> {
        let row = sqlx::query(
            "SELECT f.id, f.pilot_id, f.aircraft_id, f.club_id, f.status, f.started_at, f.ended_at, f.last_fix_at,
                        f.visibility, f.show_pilot_name_public, COALESCE(a.tail, f.tail_text), p.name
                 FROM flights f
                 LEFT JOIN aircraft a ON a.id = f.aircraft_id
                 JOIN pilots p ON p.id = f.pilot_id
                 WHERE f.id = $1",
        )
        .bind(flight_id)
        .fetch_optional(&self.pool)
        .await
        .ok()??;
        Some(FlightRow {
            id: row.try_get(0).ok()?,
            pilot_id: row.try_get(1).ok()?,
            aircraft_id: row.try_get(2).ok().flatten(),
            club_id: row.try_get(3).ok().flatten(),
            status: row.try_get(4).ok()?,
            started_at: row.try_get(5).ok()?,
            ended_at: row.try_get(6).ok()?,
            last_fix_at: row.try_get(7).ok()?,
            visibility: row.try_get(8).ok()?,
            show_pilot_name_public: row.try_get::<bool, _>(9).ok()?,
            tail: row.try_get(10).ok()?,
            pilot_name: row.try_get(11).ok()?,
        })
    }

    pub async fn flight_visible_to(&self, viewer: &Viewer, flight_id: &str) -> Option<FlightRow> {
        self.flight_visible_to_scoped(viewer, flight_id).await
    }

    #[allow(dead_code)]
    pub async fn mark_email_verified(&self, pilot_id: &str, now: i64) -> Result<(), DbError> {
        sqlx::query("UPDATE pilots SET email_verified_at = $1 WHERE id = $2")
            .bind(now)
            .bind(pilot_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Whether `pilot_id` is a non-guest pilot with a verified email.
    ///
    /// Returns `true` iff the pilot row exists, is not a guest (`pilots.status <> 'guest'`
    /// and has no active unclaimed `guest_sessions` row), and:
    /// - for personal (club-less) pilots (`pilots.club_id IS NULL`): its linked
    ///   `accounts.email_verified_at` is non-NULL;
    /// - for club pilots (`pilots.club_id IS NOT NULL`): either `pilots.email_verified_at`
    ///   or its linked `accounts.email_verified_at` is non-NULL.
    pub async fn pilot_email_verified(&self, pilot_id: &str) -> bool {
        let now = now_ms();
        let row = sqlx::query(
            "SELECT p.club_id,
                    p.status,
                    p.email_verified_at,
                    a.email_verified_at,
                    EXISTS(
                        SELECT 1 FROM guest_sessions gs
                        WHERE gs.guest_pilot_id = p.id
                          AND gs.claimed_at IS NULL
                          AND gs.expires_at > $2
                    )
             FROM pilots p
             LEFT JOIN accounts a ON a.id = p.account_id
             WHERE p.id = $1",
        )
        .bind(pilot_id)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten();
        let Some(row) = row else {
            return false;
        };
        let status: String = row.try_get(1).ok().unwrap_or_default();
        if status == "guest" {
            return false;
        }
        let has_active_guest_session: bool = row.try_get(4).ok().unwrap_or(false);
        if has_active_guest_session {
            return false;
        }
        let club_id: Option<String> = row.try_get(0).ok().flatten();
        let pilot_verified: Option<i64> = row.try_get(2).ok().flatten();
        let account_verified: Option<i64> = row.try_get(3).ok().flatten();
        if club_id.is_none() {
            account_verified.is_some()
        } else {
            pilot_verified.is_some() || account_verified.is_some()
        }
    }

    pub async fn fixes_for_flight(&self, flight_id: &str) -> Vec<LiveFix> {
        self.fixes_for_flight_since(flight_id, 0).await
    }

    pub async fn fixes_for_flight_since(&self, flight_id: &str, since_t: i64) -> Vec<LiveFix> {
        let rows = sqlx::query(
            "SELECT t_ms, lat, lon, alt, speed, course, accuracy, alt_ref
             FROM fixes WHERE flight_id = $1 AND t_ms > $2 ORDER BY t_ms ASC",
        )
        .bind(flight_id)
        .bind(since_t)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        rows.into_iter()
            .filter_map(|r| {
                Some(LiveFix {
                    t: r.try_get(0).ok()?,
                    lat: r.try_get(1).ok()?,
                    lon: r.try_get(2).ok()?,
                    alt: r.try_get(3).ok()?,
                    alt_ref: r.try_get(7).ok()?,
                    speed: r.try_get(4).ok()?,
                    course: r.try_get(5).ok()?,
                    accuracy: r.try_get(6).ok()?,
                })
            })
            .collect()
    }

    /// SQL candidate query for anonymous `/api/club/map/public` (L-96): capped at
    /// `PUBLIC_LIVE_TRAILS_SQL_CANDIDATE_LIMIT` (500), newest active public flights first.
    pub(crate) const LATEST_DEVICE_FIXES_PUBLIC_MAP_SQL: &'static str =
        "SELECT f.id,
                COALESCE(a.tail, f.tail_text) AS tail,
                f.pilot_id,
                p.name,
                f.visibility,
                COALESCE(f.club_id, a.club_id) AS club_id,
                fx.t_ms, fx.lat, fx.lon, fx.alt, fx.alt_ref, fx.speed, fx.course, fx.accuracy,
                COALESCE(f.trail_minutes, c.trail_minutes_default, $1) AS trail_minutes,
                (a.id IS NOT NULL AND COALESCE(f.club_id, a.club_id) IS NOT NULL) AS is_club_aircraft,
                (
                    f.club_id IS NULL
                    AND f.aircraft_id IS NULL
                    AND f.tail_text IS NOT NULL
                    AND p.club_id IS NULL
                    AND p.status <> 'guest'
                    AND p.account_id IS NOT NULL
                    AND f.owner_account_id = p.account_id
                    AND oa.id = f.owner_account_id
                    AND oa.email_verified_at IS NOT NULL
                    AND oa.suspended_at IS NULL
                ) AS clubless_public_eligible,
                f.last_fix_at
         FROM flights f
         LEFT JOIN aircraft a ON a.id = f.aircraft_id
         LEFT JOIN clubs c ON c.id = COALESCE(f.club_id, a.club_id)
         JOIN pilots p ON p.id = f.pilot_id
         LEFT JOIN accounts oa ON oa.id = f.owner_account_id
         JOIN LATERAL (
             SELECT t_ms, lat, lon, alt, alt_ref, speed, course, accuracy
             FROM fixes
             WHERE flight_id = f.id
             ORDER BY t_ms DESC, id DESC
             LIMIT 1
         ) fx ON TRUE
         WHERE f.status = 'active'
           AND f.ended_at IS NULL
           AND f.visibility = 'public'
           AND COALESCE(a.tail, f.tail_text) IS NOT NULL
           AND (COALESCE(f.club_id, a.club_id) = $2 OR f.club_id IS NULL)
         ORDER BY COALESCE(f.last_fix_at, fx.t_ms) DESC, f.id ASC
         LIMIT $3";

    fn row_to_device_fix(r: sqlx::postgres::PgRow) -> Option<DeviceFix> {
        let raw_trail: i16 = r
            .try_get(14)
            .unwrap_or(crate::club::trail::DEFAULT_TRAIL_MINUTES);
        let trail_minutes = crate::club::trail::TrailMinutes::from_i16(raw_trail)
            .unwrap_or(crate::club::trail::TrailMinutes::Min5)
            .as_i16();
        Some(DeviceFix {
            flight_id: r.try_get(0).ok()?,
            tail: r.try_get(1).ok()?,
            pilot_id: r.try_get(2).ok()?,
            pilot_name: r.try_get(3).ok()?,
            visibility: r.try_get(4).ok()?,
            club_id: r.try_get(5).ok().flatten(),
            is_club_aircraft: r.try_get::<bool, _>(15).unwrap_or(false),
            clubless_public_eligible: r.try_get::<bool, _>(16).unwrap_or(false),
            last_fix_at: r.try_get(17).ok().flatten(),
            trail_minutes,
            fix: LiveFix {
                t: r.try_get(6).ok()?,
                lat: r.try_get(7).ok()?,
                lon: r.try_get(8).ok()?,
                alt: r.try_get(9).ok()?,
                alt_ref: r.try_get(10).ok().flatten(),
                speed: r.try_get(11).ok()?,
                course: r.try_get(12).ok()?,
                accuracy: r.try_get(13).ok()?,
            },
        })
    }

    /// Bounded candidate loader for anonymous `/api/club/map/public` (L-96).
    /// Applies SQL `LIMIT` (matching `PUBLIC_LIVE_TRAILS_SQL_CANDIDATE_LIMIT = 500`, ordered
    /// newest first) so anonymous public map requests never perform an unbounded active-flight scan.
    pub(crate) async fn latest_device_fixes_for_public_map(
        &self,
        club_id: &str,
        limit: usize,
    ) -> Vec<DeviceFix> {
        let rows = sqlx::query(Self::LATEST_DEVICE_FIXES_PUBLIC_MAP_SQL)
            .bind(crate::club::trail::DEFAULT_TRAIL_MINUTES)
            .bind(club_id)
            .bind(i64::try_from(limit).unwrap_or(i64::MAX))
            .fetch_all(&self.pool)
            .await
            .unwrap_or_default();
        rows.into_iter()
            .filter_map(Self::row_to_device_fix)
            .collect()
    }

    /// Unbounded active-flight loader retained for authenticated club/admin/display own-club readers
    /// (`club_map_for_viewer_scoped`, `admin_map_scoped`, `display_map_scoped`); anonymous public
    /// map uses [`Self::latest_device_fixes_for_public_map`] with SQL `LIMIT 500`.
    pub(crate) async fn latest_device_fixes(&self) -> Vec<DeviceFix> {
        let rows = sqlx::query(
            "SELECT f.id,
                    COALESCE(a.tail, f.tail_text) AS tail,
                    f.pilot_id,
                    p.name,
                    f.visibility,
                    COALESCE(f.club_id, a.club_id) AS club_id,
                    fx.t_ms, fx.lat, fx.lon, fx.alt, fx.alt_ref, fx.speed, fx.course, fx.accuracy,
                    COALESCE(f.trail_minutes, c.trail_minutes_default, $1) AS trail_minutes,
                    (a.id IS NOT NULL AND COALESCE(f.club_id, a.club_id) IS NOT NULL) AS is_club_aircraft,
                    (
                        f.club_id IS NULL
                        AND f.aircraft_id IS NULL
                        AND f.tail_text IS NOT NULL
                        AND p.club_id IS NULL
                        AND p.status <> 'guest'
                        AND p.account_id IS NOT NULL
                        AND f.owner_account_id = p.account_id
                        AND oa.id = f.owner_account_id
                        AND oa.email_verified_at IS NOT NULL
                        AND oa.suspended_at IS NULL
                    ) AS clubless_public_eligible,
                    f.last_fix_at
             FROM flights f
             LEFT JOIN aircraft a ON a.id = f.aircraft_id
             LEFT JOIN clubs c ON c.id = COALESCE(f.club_id, a.club_id)
             JOIN pilots p ON p.id = f.pilot_id
             LEFT JOIN accounts oa ON oa.id = f.owner_account_id
             JOIN LATERAL (
                 SELECT t_ms, lat, lon, alt, alt_ref, speed, course, accuracy
                 FROM fixes
                 WHERE flight_id = f.id
                 ORDER BY t_ms DESC, id DESC
                 LIMIT 1
             ) fx ON TRUE
             WHERE f.status = 'active'
               AND f.ended_at IS NULL
               AND COALESCE(a.tail, f.tail_text) IS NOT NULL",
        )
        .bind(crate::club::trail::DEFAULT_TRAIL_MINUTES)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        rows.into_iter()
            .filter_map(Self::row_to_device_fix)
            .collect()
    }

    pub async fn club_map_for_viewer(&self, viewer: &Viewer) -> Vec<TailLivePosition> {
        self.club_map_for_viewer_scoped(viewer).await
    }

    pub async fn public_map(&self, club_id: &str) -> Vec<TailLivePosition> {
        self.public_map_scoped(club_id).await
    }

    pub async fn admin_map(&self, admin_id: &str) -> Vec<TailLivePosition> {
        self.admin_map_scoped(admin_id).await
    }

    pub async fn admin_map_tails(&self, admin_id: &str) -> Vec<String> {
        let json: String =
            sqlx::query_scalar("SELECT tails_json FROM admin_map_prefs WHERE pilot_id = $1")
                .bind(admin_id)
                .fetch_optional(&self.pool)
                .await
                .ok()
                .flatten()
                .unwrap_or_else(|| "[]".to_string());
        serde_json::from_str(&json).unwrap_or_default()
    }

    pub async fn set_admin_map_tails(
        &self,
        admin_id: &str,
        tails: &[String],
    ) -> Result<(), DbError> {
        let json = serde_json::to_string(tails).unwrap_or_else(|_| "[]".to_string());
        sqlx::query(
            "INSERT INTO admin_map_prefs (pilot_id, tails_json) VALUES ($1, $2)
             ON CONFLICT(pilot_id) DO UPDATE SET tails_json = excluded.tails_json",
        )
        .bind(admin_id)
        .bind(json)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn create_device(
        &self,
        pilot_id: &str,
        label: &str,
    ) -> Result<(String, String), DbError> {
        let token = auth::new_device_token();
        let hash = digest_token(&token);
        let id = new_id();
        sqlx::query(
            "INSERT INTO devices (id, pilot_id, token_hash, label, created_at) VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(&id)
        .bind(pilot_id)
        .bind(&hash)
        .bind(label)
        .bind(now_ms())
        .execute(&self.pool)
        .await?;
        sqlx::query("INSERT INTO device_pair_tokens (device_id, token) VALUES ($1, $2)")
            .bind(&id)
            .bind(&token)
            .execute(&self.pool)
            .await?;
        Ok((id, token))
    }

    pub async fn add_checkout(
        &self,
        pilot_id: &str,
        type_code: &str,
        tail: Option<&str>,
        expires_at: Option<i64>,
    ) -> Result<(), CheckoutError> {
        self.add_checkout_typed(pilot_id, type_code, tail, expires_at)
            .await
    }

    pub async fn device_pair_token_for_pilot(
        &self,
        device_id: &str,
        pilot_id: &str,
    ) -> Option<String> {
        sqlx::query_scalar(
            "SELECT dpt.token FROM device_pair_tokens dpt
             JOIN devices d ON d.id = dpt.device_id
             WHERE dpt.device_id = $1 AND d.pilot_id = $2",
        )
        .bind(device_id)
        .bind(pilot_id)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten()
    }

    pub async fn list_my_devices(&self, pilot_id: &str) -> Vec<DeviceInfo> {
        let rows = sqlx::query("SELECT id, label, created_at FROM devices WHERE pilot_id = $1")
            .bind(pilot_id)
            .fetch_all(&self.pool)
            .await
            .unwrap_or_default();
        rows.into_iter()
            .filter_map(|r| {
                Some(DeviceInfo {
                    id: r.try_get(0).ok()?,
                    label: r.try_get(1).ok()?,
                    created_at: r.try_get(2).ok()?,
                })
            })
            .collect()
    }

    pub async fn list_my_flights(&self, pilot_id: &str) -> Vec<FlightSummary> {
        let rows = sqlx::query(
            "SELECT f.id, COALESCE(a.tail, f.tail_text), f.status, f.started_at, f.ended_at, f.visibility, f.show_pilot_name_public
             FROM flights f
             LEFT JOIN aircraft a ON a.id = f.aircraft_id
             WHERE f.pilot_id = $1 ORDER BY f.started_at DESC",
        )
        .bind(pilot_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        rows.into_iter()
            .filter_map(|r| {
                Some(FlightSummary {
                    id: r.try_get(0).ok()?,
                    tail: r.try_get(1).ok()?,
                    status: r.try_get(2).ok()?,
                    started_at: r.try_get(3).ok()?,
                    ended_at: r.try_get(4).ok()?,
                    visibility: r.try_get(5).ok()?,
                    show_pilot_name_public: r.try_get::<bool, _>(6).ok()?,
                })
            })
            .collect()
    }

    pub async fn delete_my_flight(
        &self,
        pilot_id: &str,
        flight_id: &str,
    ) -> Result<(), DeleteError> {
        let owner: String = match sqlx::query_scalar("SELECT pilot_id FROM flights WHERE id = $1")
            .bind(flight_id)
            .fetch_optional(&self.pool)
            .await
        {
            Ok(Some(o)) => o,
            Ok(None) => return Err(DeleteError::NotFound),
            Err(e) => return Err(DeleteError::Db(e)),
        };
        if owner != pilot_id {
            return Err(DeleteError::Forbidden);
        }
        sqlx::query("DELETE FROM flights WHERE id = $1")
            .bind(flight_id)
            .execute(&self.pool)
            .await
            .map_err(DeleteError::Db)?;
        Ok(())
    }

    pub async fn upsert_type(&self, club_id: &str, code: &str) -> Result<String, DbError> {
        if let Some(id) = sqlx::query_scalar::<_, String>(
            "SELECT id FROM aircraft_types WHERE club_id = $1 AND code = $2",
        )
        .bind(club_id)
        .bind(code)
        .fetch_optional(&self.pool)
        .await?
        {
            return Ok(id);
        }
        let id = new_id();
        sqlx::query("INSERT INTO aircraft_types (id, club_id, code) VALUES ($1, $2, $3)")
            .bind(&id)
            .bind(club_id)
            .bind(code)
            .execute(&self.pool)
            .await?;
        Ok(id)
    }

    pub async fn upsert_aircraft(
        &self,
        club_id: &str,
        tail: &str,
        type_code: &str,
        active: bool,
    ) -> Result<String, DbError> {
        let type_id: String =
            sqlx::query_scalar("SELECT id FROM aircraft_types WHERE club_id = $1 AND code = $2")
                .bind(club_id)
                .bind(type_code)
                .fetch_one(&self.pool)
                .await?;
        if let Some(id) = sqlx::query_scalar::<_, String>(
            "SELECT id FROM aircraft WHERE club_id = $1 AND tail = $2",
        )
        .bind(club_id)
        .bind(tail)
        .fetch_optional(&self.pool)
        .await?
        {
            sqlx::query("UPDATE aircraft SET type_id = $1, active = $2 WHERE id = $3")
                .bind(&type_id)
                .bind(active)
                .bind(&id)
                .execute(&self.pool)
                .await?;
            return Ok(id);
        }
        let id = new_id();
        sqlx::query(
            "INSERT INTO aircraft (id, club_id, tail, type_id, active) VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(&id)
        .bind(club_id)
        .bind(tail)
        .bind(&type_id)
        .bind(active)
        .execute(&self.pool)
        .await?;
        Ok(id)
    }

    pub async fn list_pending_pilots(&self, club_id: &str) -> Vec<PilotRow> {
        let rows = sqlx::query(
            "SELECT id, club_id, name, email, license_no, status, role, locale
             FROM pilots WHERE status = 'pending' AND club_id = $1",
        )
        .bind(club_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        rows.into_iter()
            .filter_map(|r| {
                Some(PilotRow {
                    id: r.try_get(0).ok()?,
                    club_id: r.try_get(1).ok()?,
                    name: r.try_get(2).ok()?,
                    email: r.try_get(3).ok()?,
                    license_no: r.try_get(4).ok()?,
                    status: r.try_get(5).ok()?,
                    role: r.try_get(6).ok()?,
                    locale: r.try_get(7).ok()?,
                })
            })
            .collect()
    }

    pub async fn list_types(&self, club_id: &str) -> Vec<TypeRow> {
        let rows =
            sqlx::query("SELECT id, code FROM aircraft_types WHERE club_id = $1 ORDER BY code")
                .bind(club_id)
                .fetch_all(&self.pool)
                .await
                .unwrap_or_default();
        rows.into_iter()
            .filter_map(|r| {
                Some(TypeRow {
                    id: r.try_get(0).ok()?,
                    code: r.try_get(1).ok()?,
                })
            })
            .collect()
    }

    pub async fn list_aircraft(&self, club_id: &str) -> Vec<AircraftRow> {
        let rows = sqlx::query(
            "SELECT a.id, a.tail, t.code, a.active
             FROM aircraft a JOIN aircraft_types t ON t.id = a.type_id
             WHERE a.club_id = $1 ORDER BY a.tail",
        )
        .bind(club_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        rows.into_iter()
            .filter_map(|r| {
                Some(AircraftRow {
                    id: r.try_get(0).ok()?,
                    tail: r.try_get(1).ok()?,
                    type_code: r.try_get(2).ok()?,
                    active: r.try_get::<bool, _>(3).ok()?,
                })
            })
            .collect()
    }

    pub async fn list_all_pilots(&self, club_id: &str) -> Vec<PilotRow> {
        let rows = sqlx::query(
            "SELECT id, club_id, name, email, license_no, status, role, locale
             FROM pilots WHERE club_id = $1 ORDER BY email",
        )
        .bind(club_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        rows.into_iter()
            .filter_map(|r| {
                Some(PilotRow {
                    id: r.try_get(0).ok()?,
                    club_id: r.try_get(1).ok()?,
                    name: r.try_get(2).ok()?,
                    email: r.try_get(3).ok()?,
                    license_no: r.try_get(4).ok()?,
                    status: r.try_get(5).ok()?,
                    role: r.try_get(6).ok()?,
                    locale: r.try_get(7).ok()?,
                })
            })
            .collect()
    }

    pub async fn list_checkouts(&self, club_id: &str) -> Vec<CheckoutRow> {
        let rows = sqlx::query(
            "SELECT c.id, c.pilot_id, p.name, p.email, t.code, a.tail, c.expires_at
             FROM checkouts c
             JOIN pilots p ON p.id = c.pilot_id
             JOIN aircraft_types t ON t.id = c.type_id
             LEFT JOIN aircraft a ON a.id = c.aircraft_id
             WHERE t.club_id = $1
             ORDER BY p.email, t.code",
        )
        .bind(club_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        rows.into_iter()
            .filter_map(|r| {
                Some(CheckoutRow {
                    id: r.try_get(0).ok()?,
                    pilot_id: r.try_get(1).ok()?,
                    pilot_name: r.try_get(2).ok()?,
                    pilot_email: r.try_get(3).ok()?,
                    type_code: r.try_get(4).ok()?,
                    tail: r.try_get(5).ok()?,
                    expires_at: r.try_get(6).ok()?,
                })
            })
            .collect()
    }

    pub async fn pilot_club_id_opt(&self, pilot_id: &str) -> Result<Option<String>, DbError> {
        let opt: Option<Option<String>> =
            sqlx::query_scalar("SELECT club_id FROM pilots WHERE id = $1")
                .bind(pilot_id)
                .fetch_optional(&self.pool)
                .await?;
        Ok(opt.flatten())
    }

    pub async fn pilot_club_id(&self, pilot_id: &str) -> Result<String, DbError> {
        self.pilot_club_id_opt(pilot_id)
            .await?
            .ok_or(sqlx::Error::RowNotFound)
    }

    pub async fn pilot_identity(&self, pilot_id: &str) -> Option<PilotIdentity> {
        let row = sqlx::query(
            "SELECT p.id, p.club_id, p.account_id, p.status, COALESCE(a.suspended_at IS NOT NULL, FALSE)
             FROM pilots p
             LEFT JOIN accounts a ON a.id = p.account_id
             WHERE p.id = $1",
        )
        .bind(pilot_id)
        .fetch_optional(&self.pool)
        .await
        .ok()??;
        Some(PilotIdentity {
            id: row.try_get(0).ok()?,
            club_id: row.try_get(1).ok().flatten(),
            account_id: row.try_get(2).ok().flatten(),
            status: row.try_get(3).ok()?,
            account_suspended: row.try_get::<bool, _>(4).unwrap_or(false),
        })
    }

    pub async fn device_account_suspended(&self, device_id: &str) -> bool {
        sqlx::query_scalar::<_, bool>(
            "SELECT (a.suspended_at IS NOT NULL)
             FROM devices d
             JOIN pilots p ON p.id = d.pilot_id
             JOIN accounts a ON a.id = p.account_id
             WHERE d.id = $1",
        )
        .bind(device_id)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten()
        .unwrap_or(false)
    }

    pub async fn club_checkin_settings(&self, club_id: &str) -> Result<(String, i64), DbError> {
        let row = sqlx::query(
            "SELECT checkin_hmac_secret, checkin_valid_minutes FROM clubs WHERE id = $1",
        )
        .bind(club_id)
        .fetch_one(&self.pool)
        .await?;
        let secret: String = row.try_get(0)?;
        let minutes: i32 = row.try_get(1)?;
        let minutes = i64::from(minutes);
        let secret = if secret.is_empty() {
            self.ensure_checkin_secret(club_id).await?
        } else {
            secret
        };
        Ok((secret, minutes.max(1)))
    }

    pub async fn ensure_checkin_secret(&self, club_id: &str) -> Result<String, DbError> {
        if let Ok(env) = std::env::var("FLIGHT_CLUB_CHECKIN_SECRET") {
            if !env.is_empty() {
                sqlx::query("UPDATE clubs SET checkin_hmac_secret = $1 WHERE id = $2")
                    .bind(&env)
                    .bind(club_id)
                    .execute(&self.pool)
                    .await?;
                return Ok(env);
            }
        }
        let secret = new_device_token();
        sqlx::query("UPDATE clubs SET checkin_hmac_secret = $1 WHERE id = $2")
            .bind(&secret)
            .bind(club_id)
            .execute(&self.pool)
            .await?;
        Ok(secret)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn insert_checkin_row(
        &self,
        club_id: &str,
        pilot_id: Option<&str>,
        device_id: Option<&str>,
        time_step: i64,
        token_digest: &str,
        now: i64,
        expires_at: Option<i64>,
        outcome: &str,
        fail_reason: Option<&str>,
    ) -> Result<String, DbError> {
        let id = new_id();
        sqlx::query(
            "INSERT INTO checkins (id, club_id, pilot_id, device_id, time_step, token_digest, created_at, expires_at, outcome, fail_reason)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(&id)
        .bind(club_id)
        .bind(pilot_id)
        .bind(device_id)
        .bind(time_step)
        .bind(token_digest)
        .bind(now)
        .bind(expires_at)
        .bind(outcome)
        .bind(fail_reason)
        .execute(&self.pool)
        .await?;
        Ok(id)
    }

    pub async fn mint_checkin_qr_token(&self, club_id: &str, now: i64) -> Result<String, DbError> {
        let (secret, _) = self.club_checkin_settings(club_id).await?;
        let step = checkin::current_step(now);
        Ok(checkin::mint_checkin_token(&secret, club_id, step))
    }

    /// True when the browser landing already consumed this QR token (single-use handoff).
    pub async fn qr_token_landing_consumed(&self, token_digest: &str) -> bool {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM checkins
             WHERE token_digest = $1 AND outcome = 'ok' AND fail_reason = 'landing_claim'",
        )
        .bind(token_digest)
        .fetch_one(&self.pool)
        .await
        .unwrap_or(0);
        count > 0
    }

    async fn checkin_replay(
        &self,
        pilot_id: &str,
        device_id: Option<&str>,
        token_digest: &str,
    ) -> Result<bool, DbError> {
        let count: i64 = if let Some(dev) = device_id {
            sqlx::query_scalar(
                "SELECT COUNT(*) FROM checkins WHERE outcome = 'ok' AND pilot_id = $1 AND device_id = $2 AND token_digest = $3",
            )
            .bind(pilot_id)
            .bind(dev)
            .bind(token_digest)
            .fetch_one(&self.pool)
            .await?
        } else {
            sqlx::query_scalar(
                "SELECT COUNT(*) FROM checkins WHERE outcome = 'ok' AND pilot_id = $1 AND device_id IS NULL AND token_digest = $2",
            )
            .bind(pilot_id)
            .bind(token_digest)
            .fetch_one(&self.pool)
            .await?
        };
        Ok(count > 0)
    }

    pub async fn submit_checkin(
        &self,
        pilot_id: &str,
        device_id: Option<&str>,
        token: &str,
        now: i64,
    ) -> Result<CheckinRecord, CheckinReject> {
        let token = token.trim();
        let Some(ident) = self.pilot_identity(pilot_id).await else {
            return Err(CheckinReject::WrongClub);
        };
        if ident.account_suspended {
            return Err(CheckinReject::WrongClub);
        }
        // Only unattached, club-scoped guest rows may be re-scoped across clubs;
        // personal (club_id NULL) and account-bound pilots must never be mutated here.
        let is_unattached_guest =
            ident.status == "guest" && ident.account_id.is_none() && ident.club_id.is_some();

        // Check if this is a handoff token
        if checkin::is_handoff_token(token) {
            // Validate the handoff token without consuming it so a rejected cross-club
            // check-in leaves the token unconsumed for a legitimate club user.
            let (club_id, _handoff_pilot_id, _) = self.validate_handoff_token(token, now).await?;
            let digest = checkin::token_digest(token);

            let (effective_pilot_id, effective_device_id) =
                if ident.club_id.as_deref() == Some(club_id.as_str()) || is_unattached_guest {
                    (pilot_id.to_string(), device_id.map(str::to_string))
                } else if let Some(ref aid) = ident.account_id {
                    if let Some(target) = self.active_club_pilot_for_account(aid, &club_id).await {
                        let kept_dev = match device_id {
                            Some(d)
                                if self.device_pilot_id(d).await.as_deref()
                                    == Some(target.id.as_str()) =>
                            {
                                Some(d.to_string())
                            }
                            _ => None,
                        };
                        (target.id, kept_dev)
                    } else {
                        if let Some(ref pc) = ident.club_id {
                            let _ = self
                                .insert_checkin_row(
                                    pc,
                                    Some(pilot_id),
                                    device_id,
                                    0,
                                    &digest,
                                    now,
                                    None,
                                    "fail",
                                    Some("wrong_club"),
                                )
                                .await;
                        }
                        return Err(CheckinReject::WrongClub);
                    }
                } else {
                    if let Some(ref pc) = ident.club_id {
                        let _ = self
                            .insert_checkin_row(
                                pc,
                                Some(pilot_id),
                                device_id,
                                0,
                                &digest,
                                now,
                                None,
                                "fail",
                                Some("wrong_club"),
                            )
                            .await;
                    }
                    return Err(CheckinReject::WrongClub);
                };

            let (club_id, _handoff_pilot_id, _) = self.consume_handoff_token(token, now).await?;

            // If the pilot is an unattached guest and the handoff token is for a different club,
            // reattach the guest row to the token's club.
            if is_unattached_guest && ident.club_id.as_deref() != Some(club_id.as_str()) {
                let updated = sqlx::query(
                    "UPDATE pilots SET club_id = $1
                     WHERE id = $2 AND status = 'guest' AND account_id IS NULL AND club_id IS NOT NULL",
                )
                .bind(&club_id)
                .bind(pilot_id)
                .execute(&self.pool)
                .await
                .map_err(|_| CheckinReject::WrongClub)?;
                if updated.rows_affected() != 1 {
                    return Err(CheckinReject::WrongClub);
                }

                // Also update guest_sessions if they exist
                let _ =
                    sqlx::query("UPDATE guest_sessions SET club_id = $1 WHERE guest_pilot_id = $2")
                        .bind(&club_id)
                        .bind(pilot_id)
                        .execute(&self.pool)
                        .await;
            }

            // Get the checkin settings for the token's club
            let (_, valid_min) = self
                .club_checkin_settings(&club_id)
                .await
                .map_err(|_| CheckinReject::ForgedHmac)?;

            let expires = now + valid_min * 60_000;
            let id = self
                .insert_checkin_row(
                    &club_id,
                    Some(&effective_pilot_id),
                    effective_device_id.as_deref(),
                    0,
                    &digest,
                    now,
                    Some(expires),
                    "ok",
                    None,
                )
                .await
                .map_err(|_| CheckinReject::ForgedHmac)?;

            return Ok(CheckinRecord {
                id,
                created_at: now,
                expires_at: expires,
                pilot_id: effective_pilot_id,
                club_id,
            });
        }

        // Regular QR token flow
        let token_club = checkin::parse_checkin_token_club_id(token);
        let digest = checkin::token_digest(token);
        let (effective_pilot_id, effective_device_id, verify_club) = if is_unattached_guest {
            let vc = token_club
                .clone()
                .or_else(|| ident.club_id.clone())
                .ok_or(CheckinReject::Format)?;
            (pilot_id.to_string(), device_id.map(str::to_string), vc)
        } else if let Some(ref tc) = token_club {
            if ident.club_id.as_deref() == Some(tc.as_str()) {
                (
                    pilot_id.to_string(),
                    device_id.map(str::to_string),
                    tc.clone(),
                )
            } else if let Some(ref aid) = ident.account_id {
                if let Some(target) = self.active_club_pilot_for_account(aid, tc).await {
                    let kept_dev = match device_id {
                        Some(d)
                            if self.device_pilot_id(d).await.as_deref()
                                == Some(target.id.as_str()) =>
                        {
                            Some(d.to_string())
                        }
                        _ => None,
                    };
                    (target.id, kept_dev, target.club_id)
                } else {
                    if let Some(ref pc) = ident.club_id {
                        let _ = self
                            .insert_checkin_row(
                                pc,
                                Some(pilot_id),
                                device_id,
                                0,
                                &digest,
                                now,
                                None,
                                "fail",
                                Some("wrong_club"),
                            )
                            .await;
                    }
                    return Err(CheckinReject::WrongClub);
                }
            } else {
                if let Some(ref pc) = ident.club_id {
                    let _ = self
                        .insert_checkin_row(
                            pc,
                            Some(pilot_id),
                            device_id,
                            0,
                            &digest,
                            now,
                            None,
                            "fail",
                            Some("wrong_club"),
                        )
                        .await;
                }
                return Err(CheckinReject::WrongClub);
            }
        } else if let Some(ref pc) = ident.club_id {
            (
                pilot_id.to_string(),
                device_id.map(str::to_string),
                pc.clone(),
            )
        } else {
            return Err(CheckinReject::Format);
        };

        let (secret, valid_min) = self
            .club_checkin_settings(&verify_club)
            .await
            .map_err(|_| CheckinReject::ForgedHmac)?;
        macro_rules! fail_checkin {
            ($reason:expr, $err:expr) => {{
                let _ = self
                    .insert_checkin_row(
                        &verify_club,
                        Some(&effective_pilot_id),
                        effective_device_id.as_deref(),
                        0,
                        &digest,
                        now,
                        None,
                        "fail",
                        Some($reason),
                    )
                    .await;
                return Err($err);
            }};
        }
        let (club_id, step) = match checkin::verify_checkin_token(&secret, token, now) {
            Ok(v) => v,
            Err(CheckinTokenError::Format) => fail_checkin!("format", CheckinReject::Format),
            Err(CheckinTokenError::Forged) => {
                fail_checkin!("forged_hmac", CheckinReject::ForgedHmac)
            }
            Err(CheckinTokenError::OldStep) => fail_checkin!("old_step", CheckinReject::OldStep),
        };

        // The browser landing consumes the QR token before handing off to the app.
        // A later POST with that same q-token must be rejected as used.
        let landing_consumed: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM checkins
             WHERE token_digest = $1 AND outcome = 'ok' AND fail_reason = 'landing_claim'",
        )
        .bind(&digest)
        .fetch_one(&self.pool)
        .await
        .unwrap_or(0);
        if landing_consumed > 0 {
            fail_checkin!("replay", CheckinReject::Replay);
        }

        // For unattached guests, allow re-scoping to the QR club; non-guest rows must match.
        if club_id != verify_club
            || (is_unattached_guest && ident.club_id.as_deref() != Some(club_id.as_str()))
        {
            if is_unattached_guest {
                let updated = sqlx::query(
                    "UPDATE pilots SET club_id = $1
                     WHERE id = $2 AND status = 'guest' AND account_id IS NULL AND club_id IS NOT NULL",
                )
                .bind(&club_id)
                .bind(pilot_id)
                .execute(&self.pool)
                .await
                .map_err(|_| CheckinReject::WrongClub)?;
                if updated.rows_affected() != 1 {
                    return Err(CheckinReject::WrongClub);
                }

                // Update guest_sessions if they exist
                let _ =
                    sqlx::query("UPDATE guest_sessions SET club_id = $1 WHERE guest_pilot_id = $2")
                        .bind(&club_id)
                        .bind(pilot_id)
                        .execute(&self.pool)
                        .await;
            } else {
                fail_checkin!("wrong_club", CheckinReject::WrongClub);
            }
        }

        if self
            .checkin_replay(&effective_pilot_id, effective_device_id.as_deref(), &digest)
            .await
            .unwrap_or(false)
        {
            fail_checkin!("replay", CheckinReject::Replay);
        }
        let expires = now + valid_min * 60_000;
        let id = self
            .insert_checkin_row(
                &club_id,
                Some(&effective_pilot_id),
                effective_device_id.as_deref(),
                step,
                &digest,
                now,
                Some(expires),
                "ok",
                None,
            )
            .await
            .map_err(|_| CheckinReject::ForgedHmac)?;
        Ok(CheckinRecord {
            id,
            created_at: now,
            expires_at: expires,
            pilot_id: effective_pilot_id,
            club_id,
        })
    }

    #[allow(dead_code)]
    pub async fn consume_checkin(
        &self,
        pilot_id: &str,
        device_id: &str,
        club_id: &str,
        now: i64,
    ) -> Result<bool, DbError> {
        let checkin_id: Option<String> = sqlx::query_scalar(
            "SELECT id FROM checkins
             WHERE outcome = 'ok' AND pilot_id = $1 AND club_id = $2
               AND consumed_at IS NULL AND expires_at IS NOT NULL AND expires_at > $3
               AND (device_id IS NULL OR device_id = $4)
             ORDER BY created_at DESC LIMIT 1",
        )
        .bind(pilot_id)
        .bind(club_id)
        .bind(now)
        .bind(device_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(id) = checkin_id else {
            return Ok(false);
        };
        sqlx::query("UPDATE checkins SET consumed_at = $1 WHERE id = $2 AND consumed_at IS NULL")
            .bind(now)
            .bind(&id)
            .execute(&self.pool)
            .await?;
        Ok(true)
    }

    pub async fn issue_open_checkin(
        &self,
        pilot_id: &str,
        device_id: &str,
        club_id: &str,
        now: i64,
    ) -> Result<(), DbError> {
        let (_, valid_min) = self.club_checkin_settings(club_id).await?;
        let expires = now + valid_min * 60_000;
        let digest = checkin::token_digest(&format!("internal:{pilot_id}:{now}"));
        let _ = self
            .insert_checkin_row(
                club_id,
                Some(pilot_id),
                Some(device_id),
                checkin::current_step(now),
                &digest,
                now,
                Some(expires),
                "ok",
                None,
            )
            .await?;
        Ok(())
    }

    /// Mint a new handoff token for browser-to-app check-in handoff
    pub async fn mint_handoff_token(
        &self,
        club_id: &str,
        pilot_id: &str,
        device_id: Option<&str>,
        now: i64,
    ) -> Result<String, DbError> {
        use crate::club::auth::new_device_token;

        let token = format!(
            "{}.{}.{}",
            checkin::HANDOFF_TOKEN_PREFIX.trim_end_matches('.'),
            club_id,
            new_device_token()
        );
        let hash = digest_token(&token);
        let expires_at = now + checkin::HANDOFF_TOKEN_TTL_SEC * 1000;

        sqlx::query(
            "INSERT INTO checkin_handoff_tokens
             (id, token_hash, club_id, pilot_id, device_id, created_at, expires_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(new_id())
        .bind(&hash)
        .bind(club_id)
        .bind(pilot_id)
        .bind(device_id)
        .bind(now)
        .bind(expires_at)
        .execute(&self.pool)
        .await?;

        Ok(token)
    }

    /// Validate and consume a handoff token
    pub async fn consume_handoff_token(
        &self,
        token: &str,
        now: i64,
    ) -> Result<(String, String, Option<String>), CheckinReject> {
        let (club_id, pilot_id, device_id) = self.validate_handoff_token(token, now).await?;
        let hash = digest_token(token);

        // Mark as consumed atomically
        let updated = sqlx::query(
            "UPDATE checkin_handoff_tokens
             SET consumed_at = $1, consumed_by_device_id = $2
             WHERE token_hash = $3 AND consumed_at IS NULL",
        )
        .bind(now)
        .bind(device_id.as_deref().unwrap_or(""))
        .bind(&hash)
        .execute(&self.pool)
        .await
        .map_err(|_| CheckinReject::ForgedHmac)?;
        if updated.rows_affected() == 0 {
            return Err(CheckinReject::UsedClaim);
        }

        Ok((club_id, pilot_id, device_id))
    }

    /// Check if a handoff token exists and is valid (without consuming)
    pub async fn validate_handoff_token(
        &self,
        token: &str,
        now: i64,
    ) -> Result<(String, String, Option<String>), CheckinReject> {
        let Some(token_club_id) = checkin::parse_handoff_token_club_id(token) else {
            return Err(CheckinReject::Format);
        };

        let hash = digest_token(token);

        let row = sqlx::query(
            "SELECT club_id, pilot_id, device_id, expires_at, consumed_at
             FROM checkin_handoff_tokens
             WHERE token_hash = $1
             ORDER BY created_at DESC LIMIT 1",
        )
        .bind(&hash)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| CheckinReject::ForgedHmac)?;

        let Some(row) = row else {
            return Err(CheckinReject::Format);
        };

        let club_id: String = row.try_get(0).map_err(|_| CheckinReject::ForgedHmac)?;
        let pilot_id: String = row.try_get(1).map_err(|_| CheckinReject::ForgedHmac)?;
        let device_id: Option<String> = row.try_get(2).ok().flatten();
        let expires_at: i64 = row.try_get(3).map_err(|_| CheckinReject::ForgedHmac)?;
        let consumed_at: Option<i64> = row.try_get(4).ok().flatten();

        if consumed_at.is_some() {
            return Err(CheckinReject::UsedClaim);
        }

        if now > expires_at {
            return Err(CheckinReject::ExpiredClaim);
        }

        if club_id != token_club_id {
            return Err(CheckinReject::ClubMismatch);
        }

        Ok((club_id, pilot_id, device_id))
    }

    pub async fn display_map(
        &self,
        display_club_id: &str,
        admin_creator_id: &str,
    ) -> Vec<TailLivePosition> {
        self.display_map_scoped(display_club_id, admin_creator_id)
            .await
    }

    pub async fn seed_demo_if_empty(&self) -> Result<(), DbError> {
        let club_id = self.default_club_id().await?;
        let exists: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM pilots WHERE email = 'admin@demo.test'")
                .fetch_one(&self.pool)
                .await?;
        if exists > 0 {
            let t = now_ms();
            sqlx::query(
                "UPDATE pilots SET email_verified_at = COALESCE(email_verified_at, $1)
                 WHERE email IN ('admin@demo.test', 'pilot@demo.test')",
            )
            .bind(t)
            .execute(&self.pool)
            .await?;
            let _ = self
                .set_club_ops_contact_emails(&club_id, &["ops@demo.test".to_string()])
                .await;
            self.ensure_e2e_join_club(t).await?;
            self.ensure_e2e_locale_pilot(&club_id, t).await?;
            // Ensure demo club has a base aerodrome
            let base = self.club_base_aerodrome(&club_id).await?;
            if base.icao.is_none() || base.lat.is_none() || base.lon.is_none() {
                let (icao, lat, lon) = crate::club::db_kiosk_pg::validate_base_aerodrome(
                    Some("SCTB"),
                    Some(-33.456),
                    Some(-70.548),
                )
                .unwrap();
                let _ = self
                    .set_club_base_aerodrome(&club_id, &icao, lat, lon)
                    .await;
            }
            return Ok(());
        }
        let admin_id = new_id();
        let pilot_id = new_id();
        let pending_id = new_id();
        let hash = auth::hash_password("password12").map_err(|_| DbError::protocol("hash"))?;
        let t = now_ms();
        sqlx::query(
            "INSERT INTO pilots (id, club_id, name, email, license_no, status, role, password_hash,
             email_verified_at, created_at) VALUES
             ($1, $4, 'Demo Admin', 'admin@demo.test', 'ADM-1', 'approved', 'admin', $5, $6, $6),
             ($2, $4, 'Demo Pilot', 'pilot@demo.test', 'P-1', 'approved', 'pilot', $5, $6, $6),
             ($3, $4, 'Demo Pending', 'pending@demo.test', 'P-2', 'pending', 'pilot', $5, NULL, $6)",
        )
        .bind(&admin_id)
        .bind(&pilot_id)
        .bind(&pending_id)
        .bind(&club_id)
        .bind(&hash)
        .bind(t)
        .execute(&self.pool)
        .await?;
        for code in ["DA20-C1", "C152"] {
            self.upsert_type(&club_id, code).await?;
        }
        for tail in ["N101", "N202", "N303"] {
            self.upsert_aircraft(&club_id, tail, "C152", true).await?;
        }
        self.add_checkout(&pilot_id, "C152", None, None)
            .await
            .map_err(|e| DbError::protocol(format!("checkout: {e:?}")))?;
        self.add_checkout(&admin_id, "C152", None, None)
            .await
            .map_err(|e| DbError::protocol(format!("checkout: {e:?}")))?;
        let (dev_pilot, _) = self.create_device(&pilot_id, "Pilot phone").await?;
        let (dev_admin, _) = self.create_device(&admin_id, "Admin tablet").await?;
        self.issue_open_checkin(&pilot_id, &dev_pilot, &club_id, t)
            .await?;
        self.issue_open_checkin(&admin_id, &dev_admin, &club_id, t)
            .await?;
        let seed_flight_err =
            |e: StartFlightError| DbError::protocol(format!("seed_demo flight: {e:?}"));
        let started_t = t - 20 * 60_000;
        let pub_id = self
            .start_flight(
                &pilot_id,
                &dev_pilot,
                "N101",
                FlightVisibility::Public,
                true,
                started_t,
            )
            .await
            .map_err(seed_flight_err)?;
        let club_f = self
            .start_flight(
                &admin_id,
                &dev_admin,
                "N202",
                FlightVisibility::Club,
                false,
                started_t,
            )
            .await
            .map_err(seed_flight_err)?;
        let mut pub_fixes = Vec::with_capacity(21);
        let mut club_fixes = Vec::with_capacity(21);
        for i in 0..=20i64 {
            let frac = i as f64 / 20.0;
            let arc = (frac * std::f64::consts::PI).sin();
            let fix_t = started_t + i * 60_000;
            pub_fixes.push(LiveFix {
                t: fix_t,
                lat: -33.448 + frac * 0.055 + arc * 0.012,
                lon: -70.540 + frac * 0.048 - arc * 0.010,
                alt: Some(900.0 + i as f64 * 15.0),
                alt_ref: None,
                speed: Some(32.0),
                course: Some(45.0),
                accuracy: Some(6.0),
            });
            club_fixes.push(LiveFix {
                t: fix_t,
                lat: -33.464 - frac * 0.055 - arc * 0.014,
                lon: -70.556 - frac * 0.052 + arc * 0.012,
                alt: Some(950.0 + i as f64 * 12.0),
                alt_ref: None,
                speed: Some(30.0),
                course: Some(225.0),
                accuracy: Some(6.0),
            });
        }
        self.append_fixes(&pub_id, &dev_pilot, &pub_fixes).await?;
        self.append_fixes(&club_f, &dev_admin, &club_fixes).await?;
        let base = self.club_base_aerodrome(&club_id).await?;
        if base.icao.is_none() || base.lat.is_none() || base.lon.is_none() {
            let (icao, lat, lon) = crate::club::db_kiosk_pg::validate_base_aerodrome(
                Some("SCTB"),
                Some(-33.456),
                Some(-70.548),
            )
            .unwrap();
            let _ = self
                .set_club_base_aerodrome(&club_id, &icao, lat, lon)
                .await;
        }
        let _ = self
            .set_club_ops_contact_emails(&club_id, &["ops@demo.test".to_string()])
            .await;
        self.ensure_e2e_join_club(t).await?;
        self.ensure_e2e_locale_pilot(&club_id, t).await?;
        Ok(())
    }

    /// Dedicated pilot for `e2e/locale-persist.spec.ts`.
    /// Saved locale wins over Accept-Language, and Playwright shares one database,
    /// so that spec must not write `admin@demo.test`.
    async fn ensure_e2e_locale_pilot(&self, club_id: &str, now: i64) -> Result<(), DbError> {
        let email = "locale-persist@demo.test";
        let exists: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM pilots WHERE club_id = $1 AND lower(email) = lower($2)",
        )
        .bind(club_id)
        .bind(email)
        .fetch_one(&self.pool)
        .await?;
        if exists > 0 {
            return Ok(());
        }
        let id = new_id();
        let hash = auth::hash_password("password12").map_err(|_| DbError::protocol("hash"))?;
        sqlx::query(
            "INSERT INTO pilots (id, club_id, name, email, license_no, status, role, password_hash,
             email_verified_at, created_at) VALUES
             ($1, $2, 'E2E Locale', $3, 'LOC-1', 'approved', 'pilot', $4, $5, $5)",
        )
        .bind(&id)
        .bind(club_id)
        .bind(email)
        .bind(&hash)
        .bind(now)
        .execute(&self.pool)
        .await?;
        self.ensure_membership_row(&id, club_id, "pilot", "active")
            .await?;
        Ok(())
    }

    /// Extra live club for Playwright account-join (admin@demo is not a member).
    async fn ensure_e2e_join_club(&self, now: i64) -> Result<(), DbError> {
        let slug = "e2e-join";
        let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM clubs WHERE slug = $1")
            .bind(slug)
            .fetch_one(&self.pool)
            .await?;
        if exists > 0 {
            return Ok(());
        }
        let id = new_id();
        sqlx::query(
            "INSERT INTO clubs (id, name, slug, created_at, status, email_verified_at,
             checkin_window_hours, latitude, longitude, show_public_tracks)
             VALUES ($1, 'E2E Join Club', $2, $3, 'live', $3, 12, -33.4489, -70.6693, TRUE)",
        )
        .bind(&id)
        .bind(slug)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Debug)]
pub enum RegisterError {
    WeakPassword,
    EmailExists,
    Hash,
    Db(#[allow(dead_code)] sqlx::Error),
}

#[derive(Debug)]
pub enum LoginError {
    Invalid,
    Throttled,
    ClubUnavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartFlightError {
    NoTail,
    InvalidTail,
    NotCleared { tail: String, type_code: String },
    NoCheckin,
    AlreadyActive,
    DeviceMismatch,
    ClubVisibilityRequiresClub,
}

#[derive(Debug)]
pub enum CheckoutError {
    UnknownTail,
    UnknownType,
    Db(#[allow(dead_code)] sqlx::Error),
}

impl From<sqlx::Error> for CheckoutError {
    fn from(e: sqlx::Error) -> Self {
        Self::Db(e)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckinRecord {
    pub id: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub pilot_id: String,
    pub club_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckinReject {
    Format,
    ForgedHmac,
    OldStep,
    WrongClub,
    Replay,
    ExpiredClaim,
    UsedClaim,
    ClubMismatch,
}

#[derive(Debug)]
pub enum PatchError {
    NotFound,
    Forbidden,
    ClubVisibilityRequiresClub,
}

#[derive(Debug)]
pub enum EndError {
    NotFound,
    Forbidden,
    NotActive,
}

#[derive(Debug)]
pub enum DeleteError {
    NotFound,
    Forbidden,
    Db(#[allow(dead_code)] sqlx::Error),
}

#[derive(Clone, Serialize)]
pub struct TailInfo {
    pub id: String,
    pub tail: String,
    pub type_code: String,
}

#[derive(Clone, Serialize)]
pub struct DeviceInfo {
    pub id: String,
    pub label: String,
    pub created_at: i64,
}

#[derive(Clone, Serialize)]
pub struct TypeRow {
    pub id: String,
    pub code: String,
}

#[derive(Clone, Serialize)]
pub struct AircraftRow {
    pub id: String,
    pub tail: String,
    pub type_code: String,
    pub active: bool,
}

#[derive(Clone, Serialize)]
pub struct CheckoutRow {
    pub id: String,
    pub pilot_id: String,
    pub pilot_name: String,
    pub pilot_email: String,
    pub type_code: String,
    pub tail: Option<String>,
    pub expires_at: Option<i64>,
}

#[derive(Clone, Serialize)]
pub struct FlightSummary {
    pub id: String,
    pub tail: String,
    pub status: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub visibility: String,
    pub show_pilot_name_public: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::club::auth::SESSION_TTL_SEC;
    use crate::club::visibility::{FlightVisibility, PilotRole, PilotStatus, Viewer};
    use serial_test::serial;

    async fn seed(db: &ClubDb) -> (String, String, String, String) {
        let club = db.default_club_id().await.unwrap();
        let type_id = db.upsert_type(&club, "C152").await.unwrap();
        let _ = type_id;
        let ac = db
            .upsert_aircraft(&club, "N123", "C152", true)
            .await
            .unwrap();
        let pilot_a = db
            .register(&club, "Alice", "a@test", "L1", "password12")
            .await
            .unwrap();
        db.approve_pilot(&pilot_a).await.unwrap();
        db.mark_email_verified(&pilot_a, now_ms()).await.unwrap();
        let pilot_b = db
            .register(&club, "Bob", "b@test", "L2", "password12")
            .await
            .unwrap();
        db.approve_pilot(&pilot_b).await.unwrap();
        db.mark_email_verified(&pilot_b, now_ms()).await.unwrap();
        db.add_checkout(&pilot_a, "C152", None, None).await.unwrap();
        db.add_checkout(&pilot_b, "C152", None, None).await.unwrap();
        (club, pilot_a, pilot_b, ac)
    }

    #[serial]
    #[tokio::test]
    async fn seed_demo_adds_locale_persist_pilot_and_leaves_admin_locale_unset() {
        let db = ClubDb::open_test().await.unwrap();
        db.seed_demo_if_empty().await.unwrap();
        let club = db.default_club_id().await.unwrap();

        let locale_pilot = sqlx::query(
            "SELECT status, role, locale FROM pilots
             WHERE club_id = $1 AND lower(email) = lower('locale-persist@demo.test')",
        )
        .bind(&club)
        .fetch_one(&db.pool)
        .await
        .unwrap();
        let status: String = locale_pilot.try_get(0).unwrap();
        let role: String = locale_pilot.try_get(1).unwrap();
        let locale: Option<String> = locale_pilot.try_get(2).unwrap();
        assert_eq!(status, "approved");
        assert_eq!(role, "pilot");
        assert_eq!(locale, None);

        let admin_locale: Option<String> = sqlx::query_scalar(
            "SELECT locale FROM pilots WHERE club_id = $1 AND lower(email) = lower('admin@demo.test')",
        )
        .bind(&club)
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert_eq!(admin_locale, None);

        db.seed_demo_if_empty().await.unwrap();
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM pilots WHERE lower(email) = lower('locale-persist@demo.test')",
        )
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert_eq!(count, 1);

        let now = now_ms();
        db.login_password(
            &club,
            "locale-persist@demo.test",
            "password12",
            now,
            "127.0.0.1",
        )
        .await
        .expect("locale pilot can sign in");
    }

    async fn pilot_device_with_checkin(db: &ClubDb, pilot_id: &str, club_id: &str) -> String {
        let dev = db.create_device(pilot_id, "phone").await.unwrap().0;
        db.issue_open_checkin(pilot_id, &dev, club_id, now_ms())
            .await
            .unwrap();
        dev
    }

    #[serial]
    #[serial]
    #[tokio::test]
    async fn wrong_type_checkout_blocks_tail() {
        let db = ClubDb::open_test().await.unwrap();
        let club = db.default_club_id().await.unwrap();
        db.upsert_type(&club, "DA20").await.unwrap();
        db.upsert_type(&club, "C152").await.unwrap();
        db.upsert_aircraft(&club, "N1", "C152", true).await.unwrap();
        let a = db
            .register(&club, "A", "a@test", "", "password12")
            .await
            .unwrap();
        db.approve_pilot(&a).await.unwrap();
        db.add_checkout(&a, "DA20", None, None).await.unwrap();
        let tails = db.me_tails(&a, now_ms()).await.unwrap();
        assert!(tails.is_empty());
    }

    #[serial]
    #[tokio::test]
    async fn checkout_expired_blocks_start() {
        let db = ClubDb::open_test().await.unwrap();
        let club = db.default_club_id().await.unwrap();
        db.upsert_type(&club, "C152").await.unwrap();
        db.upsert_aircraft(&club, "N123", "C152", true)
            .await
            .unwrap();
        let a = db
            .register(&club, "A", "a@test", "", "password12")
            .await
            .unwrap();
        db.approve_pilot(&a).await.unwrap();
        let expired = now_ms() - 1000;
        db.add_checkout(&a, "C152", None, Some(expired))
            .await
            .unwrap();
        let tails = db.me_tails(&a, now_ms()).await.unwrap();
        assert!(tails.is_empty());
    }

    #[serial]
    #[tokio::test]
    async fn checkout_blocks_inactive_tail() {
        let db = ClubDb::open_test().await.unwrap();
        let club = db.default_club_id().await.unwrap();
        db.upsert_type(&club, "DA20").await.unwrap();
        db.upsert_aircraft(&club, "N999", "DA20", false)
            .await
            .unwrap();
        let p = db
            .register(&club, "P", "p@test", "", "password12")
            .await
            .unwrap();
        db.approve_pilot(&p).await.unwrap();
        db.add_checkout(&p, "DA20", None, None).await.unwrap();
        let tails = db.me_tails(&p, now_ms()).await.unwrap();
        assert!(tails.is_empty());
    }

    #[serial]
    #[tokio::test]
    async fn visibility_private_hidden_on_club_map() {
        let db = ClubDb::open_test().await.unwrap();
        let (club, a, b, _ac) = seed(&db).await;
        let dev = pilot_device_with_checkin(&db, &a, &club).await;
        let fid = db
            .start_flight(&a, &dev, "N123", FlightVisibility::Private, false, now_ms())
            .await
            .unwrap();
        let fix = LiveFix {
            t: now_ms(),
            lat: -33.4,
            lon: -70.6,
            alt: Some(1.0),
            alt_ref: None,
            speed: None,
            course: None,
            accuracy: Some(5.0),
        };
        db.append_fix(&fid, &dev, &fix).await.unwrap();
        let viewer_b = Viewer::Pilot {
            id: b.clone(),
            status: PilotStatus::Approved,
            role: PilotRole::Pilot,
        };
        let map = db.club_map_for_viewer(&viewer_b).await;
        assert!(map.is_empty());
        let viewer_a = Viewer::Pilot {
            id: a.clone(),
            status: PilotStatus::Approved,
            role: PilotRole::Pilot,
        };
        assert_eq!(db.club_map_for_viewer(&viewer_a).await.len(), 1);
    }

    #[serial]
    #[tokio::test]
    async fn admin_tail_filter_does_not_change_pilot_map() {
        let db = ClubDb::open_test().await.unwrap();
        let (club, a, _b, _ac) = seed(&db).await;
        db.upsert_aircraft(&club, "N456", "C152", true)
            .await
            .unwrap();
        db.add_checkout(&a, "C152", Some("N456"), None)
            .await
            .unwrap();
        let dev = pilot_device_with_checkin(&db, &a, &club).await;
        let f1 = db
            .start_flight(&a, &dev, "N123", FlightVisibility::Club, false, now_ms())
            .await
            .unwrap();
        db.end_flight(&a, &f1, now_ms()).await.unwrap();
        let t2 = now_ms() + 1;
        db.issue_open_checkin(&a, &dev, &club, t2).await.unwrap();
        let f2 = db
            .start_flight(&a, &dev, "N456", FlightVisibility::Club, false, t2)
            .await
            .unwrap();
        let fix = LiveFix {
            t: now_ms(),
            lat: -33.4,
            lon: -70.6,
            alt: None,
            alt_ref: None,
            speed: None,
            course: None,
            accuracy: Some(5.0),
        };
        db.append_fix(&f2, &dev, &fix).await.unwrap();
        db.set_admin_map_tails(&a, &["N123".to_string()])
            .await
            .unwrap();
        let admin_map = db.admin_map(&a).await;
        assert!(admin_map.is_empty());
        let pilot_map = db
            .club_map_for_viewer(&Viewer::Pilot {
                id: a.clone(),
                status: PilotStatus::Approved,
                role: PilotRole::Pilot,
            })
            .await;
        assert_eq!(pilot_map.len(), 1);
        assert_eq!(pilot_map[0].tail, "N456");
    }

    #[serial]
    #[tokio::test]
    async fn pending_pilot_club_map_empty() {
        let db = ClubDb::open_test().await.unwrap();
        let (_club, _a, _b, _ac) = seed(&db).await;
        let pending = db
            .register(
                &db.default_club_id().await.unwrap(),
                "P",
                "p2@test",
                "",
                "password12",
            )
            .await
            .unwrap();
        let viewer = Viewer::Pilot {
            id: pending,
            status: PilotStatus::Pending,
            role: PilotRole::Pilot,
        };
        assert!(db.club_map_for_viewer(&viewer).await.is_empty());
    }

    #[serial]
    #[tokio::test]
    async fn public_map_anonymous_no_name_without_flag() {
        let db = ClubDb::open_test().await.unwrap();
        let (club, a, _b, _ac) = seed(&db).await;
        let dev = pilot_device_with_checkin(&db, &a, &club).await;
        let fid = db
            .start_flight(&a, &dev, "N123", FlightVisibility::Public, false, now_ms())
            .await
            .unwrap();
        db.append_fix(
            &fid,
            &dev,
            &LiveFix {
                t: now_ms(),
                lat: 1.0,
                lon: 2.0,
                alt: None,
                alt_ref: None,
                speed: None,
                course: None,
                accuracy: Some(5.0),
            },
        )
        .await
        .unwrap();
        let map = db.public_map(&club).await;
        assert_eq!(map.len(), 1);
        assert!(map[0].pilot_name.is_none());
    }

    async fn seed_second_club(db: &ClubDb, slug: &str) -> String {
        let id = crate::club::auth::new_id();
        sqlx::query(
            "INSERT INTO clubs (id, name, slug, created_at, status, email_verified_at, latitude, longitude, show_public_tracks)
             VALUES ($1, $2, $3, $4, 'live', $4, -33.0, -70.0, TRUE)",
        )
        .bind(&id)
        .bind("Club B")
        .bind(slug)
        .bind(now_ms())
        .execute(&db.pool)
        .await
        .unwrap();
        id
    }

    #[serial]
    #[tokio::test]
    async fn admin_map_hides_other_club_public_name_without_opt_in() {
        let db = ClubDb::open_test().await.unwrap();
        let (club_a, pilot_a, _pilot_b, _ac) = seed(&db).await;
        sqlx::query("UPDATE clubs SET latitude = -33.0, longitude = -70.0 WHERE id = $1")
            .bind(&club_a)
            .execute(&db.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE pilots SET role = 'admin' WHERE id = $1")
            .bind(&pilot_a)
            .execute(&db.pool)
            .await
            .unwrap();
        let slug_b = format!("club-b-{}", &crate::club::auth::new_id()[..8]);
        let club_b = seed_second_club(&db, &slug_b).await;
        db.upsert_type(&club_b, "C152").await.unwrap();
        db.upsert_aircraft(&club_b, "N999", "C152", true)
            .await
            .unwrap();
        let pilot_b = db
            .register(&club_b, "Cross", "cross@test", "L9", "password12")
            .await
            .unwrap();
        db.approve_pilot(&pilot_b).await.unwrap();
        db.mark_email_verified(&pilot_b, now_ms()).await.unwrap();
        db.add_checkout(&pilot_b, "C152", None, None).await.unwrap();
        let dev = pilot_device_with_checkin(&db, &pilot_b, &club_b).await;
        let fid = db
            .start_flight(
                &pilot_b,
                &dev,
                "N999",
                FlightVisibility::Public,
                false,
                now_ms(),
            )
            .await
            .unwrap();
        db.append_fix(
            &fid,
            &dev,
            &LiveFix {
                t: now_ms(),
                lat: -33.05,
                lon: -70.05,
                alt: Some(1200.0),
                alt_ref: Some("wgs84_ellipsoid".to_string()),
                speed: None,
                course: None,
                accuracy: Some(5.0),
            },
        )
        .await
        .unwrap();
        let map = db.admin_map(&pilot_a).await;
        let row = map
            .iter()
            .find(|r| r.tail == "N999")
            .expect("cross club tail");
        assert!(row.pilot_name.is_none());
    }

    #[serial]
    #[tokio::test]
    async fn club_map_hides_other_pilot_name_without_opt_in() {
        let db = ClubDb::open_test().await.unwrap();
        let (club, a, b, _ac) = seed(&db).await;
        let dev = pilot_device_with_checkin(&db, &a, &club).await;
        let fid = db
            .start_flight(&a, &dev, "N123", FlightVisibility::Club, false, now_ms())
            .await
            .unwrap();
        db.append_fix(
            &fid,
            &dev,
            &LiveFix {
                t: now_ms(),
                lat: 1.0,
                lon: 2.0,
                alt: None,
                alt_ref: None,
                speed: None,
                course: None,
                accuracy: Some(5.0),
            },
        )
        .await
        .unwrap();
        let viewer_b = Viewer::Pilot {
            id: b.clone(),
            status: PilotStatus::Approved,
            role: PilotRole::Pilot,
        };
        let map_b = db.club_map_for_viewer(&viewer_b).await;
        assert_eq!(map_b.len(), 1);
        assert!(map_b[0].pilot_name.is_none());
        let viewer_a = Viewer::Pilot {
            id: a.clone(),
            status: PilotStatus::Approved,
            role: PilotRole::Pilot,
        };
        let map_a = db.club_map_for_viewer(&viewer_a).await;
        assert_eq!(map_a[0].pilot_name.as_deref(), Some("Alice"));
    }

    #[serial]
    #[tokio::test]
    async fn mid_flight_visibility_change_affects_access() {
        let db = ClubDb::open_test().await.unwrap();
        let (club, a, b, _ac) = seed(&db).await;
        let dev = pilot_device_with_checkin(&db, &a, &club).await;
        let fid = db
            .start_flight(&a, &dev, "N123", FlightVisibility::Club, false, now_ms())
            .await
            .unwrap();
        let viewer_b = Viewer::Pilot {
            id: b.clone(),
            status: PilotStatus::Approved,
            role: PilotRole::Pilot,
        };
        assert!(db.flight_visible_to(&viewer_b, &fid).await.is_some());
        db.patch_flight(&a, &fid, Some(FlightVisibility::Private), None)
            .await
            .unwrap();
        assert!(db.flight_visible_to(&viewer_b, &fid).await.is_none());
    }

    #[serial]
    #[tokio::test]
    async fn checkin_required_to_start_flight() {
        let db = ClubDb::open_test().await.unwrap();
        let (club, a, _, _) = seed(&db).await;
        let dev = db.create_device(&a, "phone").await.unwrap().0;
        assert!(matches!(
            db.start_flight(&a, &dev, "N123", FlightVisibility::Club, false, now_ms())
                .await,
            Err(StartFlightError::NoCheckin)
        ));
        db.issue_open_checkin(&a, &dev, &club, now_ms())
            .await
            .unwrap();
        assert!(db
            .start_flight(&a, &dev, "N123", FlightVisibility::Club, false, now_ms())
            .await
            .is_ok());
    }

    #[serial]
    #[tokio::test]
    async fn checkin_expired_blocks_start() {
        let db = ClubDb::open_test().await.unwrap();
        let (club, a, _, _) = seed(&db).await;
        let dev = db.create_device(&a, "phone").await.unwrap().0;
        let t = now_ms();
        db.issue_open_checkin(&a, &dev, &club, t).await.unwrap();
        sqlx::query("UPDATE checkins SET expires_at = $1 WHERE pilot_id = $2")
            .bind(t - 1)
            .bind(&a)
            .execute(&db.pool)
            .await
            .unwrap();
        assert!(matches!(
            db.start_flight(&a, &dev, "N123", FlightVisibility::Club, false, t)
                .await,
            Err(StartFlightError::NoCheckin)
        ));
    }

    #[serial]
    #[tokio::test]
    async fn checkin_consumed_on_start_not_reused() {
        let db = ClubDb::open_test().await.unwrap();
        let (club, a, _, _) = seed(&db).await;
        let dev = db.create_device(&a, "phone").await.unwrap().0;
        let t = now_ms();
        db.issue_open_checkin(&a, &dev, &club, t).await.unwrap();
        db.start_flight(&a, &dev, "N123", FlightVisibility::Club, false, t)
            .await
            .unwrap();
        assert!(matches!(
            db.start_flight(&a, &dev, "N123", FlightVisibility::Club, false, t + 1)
                .await,
            Err(StartFlightError::NoCheckin) | Err(StartFlightError::AlreadyActive)
        ));
    }

    #[serial]
    #[tokio::test]
    async fn checkin_token_replay_rejected() {
        let db = ClubDb::open_test().await.unwrap();
        let (club, a, _, _) = seed(&db).await;
        let dev = db.create_device(&a, "phone").await.unwrap().0;
        let t = now_ms();
        let token = db.mint_checkin_qr_token(&club, t).await.unwrap();
        db.submit_checkin(&a, Some(&dev), &token, t).await.unwrap();
        assert_eq!(
            db.submit_checkin(&a, Some(&dev), &token, t).await,
            Err(CheckinReject::Replay)
        );
    }

    #[serial]
    #[tokio::test]
    async fn checkin_old_step_rejected() {
        let db = ClubDb::open_test().await.unwrap();
        let (club, a, _, _) = seed(&db).await;
        let dev = db.create_device(&a, "phone").await.unwrap().0;
        let t = now_ms();
        let step = crate::club::checkin::current_step(t);
        let (secret, _) = db.club_checkin_settings(&club).await.unwrap();
        let old = crate::club::checkin::mint_checkin_token(&secret, &club, step - 2);
        assert_eq!(
            db.submit_checkin(&a, Some(&dev), &old, t).await,
            Err(CheckinReject::OldStep)
        );
    }

    #[serial]
    #[tokio::test]
    async fn checkin_forged_hmac_rejected() {
        let db = ClubDb::open_test().await.unwrap();
        let (club, a, _, _) = seed(&db).await;
        let dev = db.create_device(&a, "phone").await.unwrap().0;
        let t = now_ms();
        let step = crate::club::checkin::current_step(t);
        let bad = format!("v1.{club}.{step}.{}", "0".repeat(64));
        assert_eq!(
            db.submit_checkin(&a, Some(&dev), &bad, t).await,
            Err(CheckinReject::ForgedHmac)
        );
    }

    #[serial]
    #[tokio::test]
    async fn checkin_wrong_club_in_token_rejected() {
        let db = ClubDb::open_test().await.unwrap();
        let (club, a, _, _) = seed(&db).await;
        let dev = db.create_device(&a, "phone").await.unwrap().0;
        let t = now_ms();
        let (secret, _) = db.club_checkin_settings(&club).await.unwrap();
        let step = crate::club::checkin::current_step(t);
        let other_club = "00000000000000000000000000000000";
        let tok = crate::club::checkin::mint_checkin_token(&secret, other_club, step);
        assert_eq!(
            db.submit_checkin(&a, Some(&dev), &tok, t).await,
            Err(CheckinReject::WrongClub)
        );
    }

    #[serial]
    #[tokio::test]
    async fn checkin_happy_path_then_start() {
        let db = ClubDb::open_test().await.unwrap();
        let (club, a, _, _) = seed(&db).await;
        let dev = db.create_device(&a, "phone").await.unwrap().0;
        let t = now_ms();
        let token = db.mint_checkin_qr_token(&club, t).await.unwrap();
        db.submit_checkin(&a, Some(&dev), &token, t).await.unwrap();
        assert!(db
            .start_flight(&a, &dev, "N123", FlightVisibility::Club, false, t)
            .await
            .is_ok());
    }

    #[serial]
    #[tokio::test]
    async fn checkin_expires_at_uses_club_valid_minutes() {
        let db = ClubDb::open_test().await.unwrap();
        let (club, a, _, _) = seed(&db).await;
        let dev = db.create_device(&a, "phone").await.unwrap().0;
        sqlx::query("UPDATE clubs SET checkin_valid_minutes = 45 WHERE id = $1")
            .bind(&club)
            .execute(&db.pool)
            .await
            .unwrap();
        let t = 1_700_000_123_000_i64;
        let token = db.mint_checkin_qr_token(&club, t).await.unwrap();
        let rec = db.submit_checkin(&a, Some(&dev), &token, t).await.unwrap();
        assert_eq!(rec.created_at, t);
        assert_eq!(rec.expires_at, t + 45 * 60_000);
        let row = sqlx::query("SELECT created_at, expires_at FROM checkins WHERE id = $1")
            .bind(&rec.id)
            .fetch_one(&db.pool)
            .await
            .unwrap();
        let stored: (i64, i64) = (row.get(0), row.get(1));
        assert_eq!(stored.0 + 45 * 60_000, stored.1);
    }

    #[serial]
    #[tokio::test]
    async fn pilot_session_ttl_is_milliseconds() {
        let db = ClubDb::open_test().await.unwrap();
        let (club, _, _, _) = seed(&db).await;
        let t = now_ms();
        let (_, row) = db.login(&club, "a@test", "password12", t).await.unwrap();
        let exp: i64 =
            sqlx::query_scalar("SELECT expires_at FROM pilot_sessions WHERE pilot_id = $1")
                .bind(&row.id)
                .fetch_one(&db.pool)
                .await
                .unwrap();
        assert!(exp >= t + SESSION_TTL_SEC * 1000);
        assert!(exp < t + SESSION_TTL_SEC * 1000 + 60_000);
    }

    #[serial]
    #[tokio::test]
    async fn start_flight_rejects_foreign_device() {
        let db = ClubDb::open_test().await.unwrap();
        let (club, a, b, _) = seed(&db).await;
        let dev_a = db.create_device(&a, "a-phone").await.unwrap().0;
        let dev_b = db.create_device(&b, "b-phone").await.unwrap().0;
        let t = now_ms();
        let qr = db.mint_checkin_qr_token(&club, t).await.unwrap();
        db.submit_checkin(&b, Some(&dev_b), &qr, t).await.unwrap();
        assert_eq!(
            db.start_flight(&b, &dev_a, "N123", FlightVisibility::Club, false, t)
                .await,
            Err(StartFlightError::DeviceMismatch)
        );
    }

    #[serial]
    #[tokio::test]
    async fn display_map_omits_private_flights() {
        let db = ClubDb::open_test().await.unwrap();
        let (club, a, _, _) = seed(&db).await;
        let admin = a.clone();
        let dev = db.create_device(&a, "phone").await.unwrap().0;
        let t = now_ms();
        let qr = db.mint_checkin_qr_token(&club, t).await.unwrap();
        db.submit_checkin(&a, Some(&dev), &qr, t).await.unwrap();
        let fid = db
            .start_flight(&a, &dev, "N123", FlightVisibility::Private, false, t)
            .await
            .unwrap();
        db.append_fix(
            &fid,
            &dev,
            &LiveFix {
                t,
                lat: -33.4,
                lon: -70.6,
                alt: Some(500.0),
                speed: None,
                course: None,
                accuracy: None,
                alt_ref: None,
            },
        )
        .await
        .unwrap();
        assert!(db.display_map(&club, &admin).await.is_empty());
    }

    async fn empty_club_with_approved_pilot(db: &ClubDb) -> (String, String) {
        let club = db.default_club_id().await.unwrap();
        let p = db
            .register(&club, "P", "p@test", "L1", "password12")
            .await
            .unwrap();
        db.approve_pilot(&p).await.unwrap();
        (club, p)
    }

    #[serial]
    #[tokio::test]
    async fn access_request_approve_then_start() {
        let db = ClubDb::open_test().await.unwrap();
        let (club, p) = empty_club_with_approved_pilot(&db).await;
        let admin = db
            .register(&club, "A", "admin@test", "", "password12")
            .await
            .unwrap();
        db.approve_pilot(&admin).await.unwrap();
        sqlx::query("UPDATE pilots SET role = 'admin' WHERE id = $1")
            .bind(&admin)
            .execute(&db.pool)
            .await
            .unwrap();
        db.ensure_membership_row(&admin, &club, "admin", "approved")
            .await
            .unwrap();
        let dev = db.create_device(&p, "phone").await.unwrap().0;
        db.issue_open_checkin(&p, &dev, &club, now_ms())
            .await
            .unwrap();
        let rid = db
            .create_access_request(&p, "CC-ABC", None, Some("C152"), now_ms())
            .await
            .unwrap();
        db.approve_access_request(&admin, &rid, None, now_ms())
            .await
            .unwrap();
        let tails = db.me_tails(&p, now_ms()).await.unwrap();
        assert!(tails.iter().any(|t| t.tail == "CC-ABC"));
        db.issue_open_checkin(&p, &dev, &club, now_ms())
            .await
            .unwrap();
        assert!(db
            .start_flight(&p, &dev, "CC-ABC", FlightVisibility::Club, false, now_ms())
            .await
            .is_ok());
    }

    #[serial]
    #[tokio::test]
    async fn access_request_reject_blocks_start() {
        let db = ClubDb::open_test().await.unwrap();
        let (club, p) = empty_club_with_approved_pilot(&db).await;
        let admin = db
            .register(&club, "A", "admin@test", "", "password12")
            .await
            .unwrap();
        db.approve_pilot(&admin).await.unwrap();
        sqlx::query("UPDATE pilots SET role = 'admin' WHERE id = $1")
            .bind(&admin)
            .execute(&db.pool)
            .await
            .unwrap();
        db.ensure_membership_row(&admin, &club, "admin", "approved")
            .await
            .unwrap();
        let dev = db.create_device(&p, "phone").await.unwrap().0;
        db.issue_open_checkin(&p, &dev, &club, now_ms())
            .await
            .unwrap();
        let rid = db
            .create_access_request(&p, "CC-XYZ", None, Some("DA20"), now_ms())
            .await
            .unwrap();
        db.reject_access_request(&admin, &rid, "not yet", now_ms())
            .await
            .unwrap();
        let list = db.list_pilot_access_requests(&p).await;
        assert_eq!(list[0].status, "rejected");
        assert_eq!(list[0].reject_reason.as_deref(), Some("not yet"));
        db.upsert_type(&club, "DA20").await.unwrap();
        db.upsert_aircraft(&club, "CC-XYZ", "DA20", true)
            .await
            .unwrap();
        assert!(matches!(
            db.start_flight(&p, &dev, "CC-XYZ", FlightVisibility::Club, false, now_ms())
                .await,
            Err(StartFlightError::NotCleared { .. })
        ));
    }

    #[serial]
    #[tokio::test]
    async fn pending_access_request_cannot_start_without_checkout() {
        let db = ClubDb::open_test().await.unwrap();
        let (club, p) = empty_club_with_approved_pilot(&db).await;
        let dev = db.create_device(&p, "phone").await.unwrap().0;
        db.issue_open_checkin(&p, &dev, &club, now_ms())
            .await
            .unwrap();
        db.create_access_request(&p, "CC-NOP", None, Some("T1"), now_ms())
            .await
            .unwrap();
        db.upsert_type(&club, "T1").await.unwrap();
        db.upsert_aircraft(&club, "CC-NOP", "T1", true)
            .await
            .unwrap();
        assert!(matches!(
            db.start_flight(&p, &dev, "CC-NOP", FlightVisibility::Club, false, now_ms())
                .await,
            Err(StartFlightError::NotCleared { .. })
        ));
    }

    #[serial]
    #[tokio::test]
    async fn add_checkout_unknown_tail_errors() {
        let db = ClubDb::open_test().await.unwrap();
        let (club, a) = empty_club_with_approved_pilot(&db).await;
        db.upsert_type(&club, "C152").await.unwrap();
        assert!(matches!(
            db.add_checkout(&a, "C152", Some("NOPE"), None).await,
            Err(CheckoutError::UnknownTail)
        ));
    }

    #[test]
    fn window_throttle_caps_keys_and_evicts_soonest_expiring_for_signup() {
        let default_wt = WindowThrottle::default();
        assert_eq!(default_wt.max_keys(), crate::THROTTLE_MAX_KEYS);
        assert_eq!(
            default_wt.policy(),
            crate::OverflowPolicy::EvictSoonestExpiring
        );

        let cap = 3;
        let wt = WindowThrottle::with_max_keys(cap);
        let w = ACCOUNT_SIGNUP_WINDOW_SECS;
        let t0 = 50_000_u64;

        // Fill cap with under-limit keys (limit=3): ip-1 has oldest newest timestamp (t0 + 6),
        // so it expires soonest and is evicted first (saturated keys are pinned by L-87).
        assert!(wt.allow("198.51.100.2", t0 + 1, 3, w));
        assert!(wt.allow("198.51.100.1", t0 + 5, 3, w));
        assert!(wt.allow("198.51.100.1", t0 + 6, 3, w));
        assert!(wt.allow("198.51.100.3", t0 + 30, 3, w));
        assert!(wt.allow("198.51.100.2", t0 + 50, 3, w));
        assert_eq!(wt.len(), cap);

        // A new signup IP at cap is admitted; len stays == cap; soonest-expiring ip-1 is evicted.
        assert!(wt.allow("198.51.100.4", t0 + 60, 3, w));
        assert_eq!(wt.len(), cap);

        // Surviving IPs keep their existing counts.
        assert!(wt.allow("198.51.100.2", t0 + 61, 3, w)); // 3rd hit -> pinned
        assert!(!wt.allow("198.51.100.2", t0 + 61, 3, w));
        assert!(wt.allow("198.51.100.3", t0 + 61, 3, w)); // 2nd hit
        assert!(wt.allow("198.51.100.3", t0 + 61, 3, w)); // 3rd hit -> pinned
        assert!(!wt.allow("198.51.100.3", t0 + 61, 3, w));

        // Evicted ip-1 starts a fresh window on its next attempt (full 3 attempts, evicting
        // under-limit 198.51.100.4 while preserving pinned .2 and .3).
        assert!(wt.allow("198.51.100.1", t0 + 62, 3, w));
        assert!(wt.allow("198.51.100.1", t0 + 62, 3, w));
        assert!(wt.allow("198.51.100.1", t0 + 62, 3, w));
        assert!(!wt.allow("198.51.100.1", t0 + 62, 3, w));
        assert_eq!(wt.len(), cap);

        // After the 10-minute window passes, pruning clears expired keys cleanly.
        assert!(wt.allow("198.51.100.99", t0 + 62 + w, 3, w));
        assert_eq!(wt.len(), 1);
    }
}
