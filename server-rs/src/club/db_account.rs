//! Global accounts, account sessions, club join, and migration test hooks.

use crate::club::{
    auth::{self, digest_token, new_id, new_session_id, SESSION_TTL_SEC},
    db::{now_ms, ClubDb, DbError, LoginError, PilotRow, RegisterError},
    membership_status::{membership_role_is_admin, MembershipStatus},
};
use sqlx::Row;

pub const ACCOUNT_MAGIC_TTL_MS: i64 = 15 * 60 * 1000;

pub const PASSWORD_RESET_PURPOSE: &str = "password_reset";
pub const PASSWORD_RESET_TTL_MS: i64 = 30 * 60 * 1000;
pub const PASSWORD_RESET_WINDOW_MS: i64 = 60 * 60 * 1000;
pub const PASSWORD_RESET_MAX_PER_EMAIL: i64 = 5;
pub const PASSWORD_RESET_MAX_PER_IP: i64 = 20;
/// Hard cap on rows kept in `password_reset_send_log` after pruning expired ones.
pub const PASSWORD_RESET_LOG_CAP: i64 = 4096;

#[derive(Debug, Clone)]
pub struct PasswordResetIssued {
    pub raw_token: String,
    pub email: String,
    pub locale: String,
}

#[derive(Debug, Clone)]
pub struct PasswordResetView {
    #[allow(dead_code)]
    pub account_id: String,
    #[allow(dead_code)]
    pub email: String,
    pub invalid: bool,
    pub expired: bool,
    pub used: bool,
}

impl PasswordResetView {
    fn invalid() -> Self {
        Self {
            account_id: String::new(),
            email: String::new(),
            invalid: true,
            expired: false,
            used: false,
        }
    }

    pub fn can_confirm(&self) -> bool {
        !self.invalid && !self.expired && !self.used
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordResetError {
    Invalid,
    Expired,
    Used,
    WeakPassword,
    CommonPassword,
    TooLong,
    Db,
}

pub(crate) fn normalize_reset_email(email: &str) -> String {
    let mut out = email.trim().to_ascii_lowercase();
    if out.len() > 254 {
        out.truncate(254);
        while !out.is_char_boundary(out.len()) {
            out.pop();
        }
    }
    out
}

fn reset_retry_after(oldest_ts_ms: i64, now: i64) -> u64 {
    let retry_at = oldest_ts_ms.saturating_add(PASSWORD_RESET_WINDOW_MS);
    let delta_ms = retry_at.saturating_sub(now).max(1);
    ((delta_ms + 999) / 1000) as u64
}

#[derive(Debug, Clone)]
pub struct AccountRow {
    pub id: String,
    pub email: String,
    pub email_verified_at: Option<i64>,
    #[allow(dead_code)]
    pub global_role: String,
    pub suspended_at: Option<i64>,
    pub locale: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MembershipRow {
    pub id: String,
    #[allow(dead_code)]
    pub pilot_id: String,
    pub club_id: String,
    pub club_slug: Option<String>,
    pub club_name: Option<String>,
    pub role: String,
    pub status: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountSignupError {
    WeakPassword,
    CommonPassword,
    TooLong,
    WrongPassword,
    AuthRequired,
    #[allow(dead_code)]
    EmailExists,
    Db,
}

pub const ACCOUNT_PASSWORD_RECENT_AUTH_MS: i64 = 15 * 60 * 1000;

pub const ACCOUNT_SESSION_AUTH_MAGIC: &str = "magic";
pub const ACCOUNT_SESSION_AUTH_PASSWORD: &str = "password";

#[derive(Debug, Clone)]
pub struct AccountMagicRedeem {
    pub account: AccountRow,
    /// `true` when the token was issued with a client request nonce and redemption presented it.
    pub nonce_matched: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountJoinError {
    EmailExists,
    #[allow(dead_code)]
    WeakPassword,
    ClubClosed,
    ClubSuspended,
    AccountSuspended,
    NotFound,
    Db,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountLeaveError {
    NotFound,
    LastAdmin,
    AccountGone,
    Db,
}

#[derive(Debug, Clone)]
pub struct AccountLeaveOutcome {
    #[allow(dead_code)]
    pub club_id: String,
    pub pilot_id: String,
    #[allow(dead_code)]
    pub membership_id: String,
}

/// Acquire the per-account transaction-scoped advisory lock shared between account deletion
/// (`delete_account_in_tx`) and every membership creation/activation/leave path
/// (`pg_advisory_xact_lock(hashtext('account-delete:{account_id}'))`), and verify the account
/// row still exists (`FOR SHARE`).
///
/// Lock ordering rule (prevents deadlocks across all membership/delete paths):
/// 1. `pg_advisory_xact_lock(hashtext('account-delete:{account_id}'))`
/// 2. `accounts` row lock (`FOR SHARE` / `FOR UPDATE`)
/// 3. `clubs` row lock (`FOR UPDATE`, when needed for last-admin / invite checks)
/// 4. `magic_login_tokens` / `pilots` / `club_memberships` row locks
pub(crate) async fn lock_account_for_membership_change(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    account_id: &str,
) -> Result<bool, DbError> {
    let lock_key = format!("account-delete:{account_id}");
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(&lock_key)
        .execute(&mut **tx)
        .await?;
    let row: Option<String> = sqlx::query_scalar("SELECT id FROM accounts WHERE id = $1 FOR SHARE")
        .bind(account_id)
        .fetch_optional(&mut **tx)
        .await?;
    Ok(row.is_some())
}

#[derive(Debug)]
pub enum AccountDeleteError {
    NotFound,
    WrongPassword,
    AuthRequired,
    HasMemberships(Vec<MembershipRow>),
    Db,
}

#[derive(Debug, Clone, Default)]
pub struct DeletedAccountArtifacts {
    pub personal_device_ids: Vec<String>,
    #[allow(dead_code)]
    pub clubless_flight_ids: Vec<String>,
}

impl ClubDb {
    pub async fn account_id_for_email(&self, email: &str) -> Option<String> {
        self.account_by_email(email).await.map(|a| a.id)
    }

    pub async fn account_by_email(&self, email: &str) -> Option<AccountRow> {
        let row = sqlx::query(
            "SELECT id, email, email_verified_at, global_role, suspended_at, locale
             FROM accounts WHERE lower(email) = lower($1)",
        )
        .bind(email.trim())
        .fetch_optional(&self.pool)
        .await
        .ok()??;
        Some(row_to_account(&row))
    }

    pub async fn account_by_id(&self, account_id: &str) -> Option<AccountRow> {
        let row = sqlx::query(
            "SELECT id, email, email_verified_at, global_role, suspended_at, locale
             FROM accounts WHERE id = $1",
        )
        .bind(account_id)
        .fetch_optional(&self.pool)
        .await
        .ok()??;
        Some(row_to_account(&row))
    }

    /// Link pilots created without accounts (e.g. demo seed after migrations) to `accounts` +
    /// `club_memberships`, copying password hashes for account login in e2e/CI.
    pub async fn backfill_accounts_from_pilots(&self) -> Result<(), DbError> {
        let now = now_ms();
        let mut tx = self.pool.begin().await?;
        let rows = sqlx::query(
            "SELECT id, club_id, email, password_hash, role, status, created_at, email_verified_at
             FROM pilots
             WHERE account_id IS NULL
               AND club_id IS NOT NULL
               AND trim(email) <> ''
               AND email NOT LIKE 'guest-%@guest.invalid'
               AND (status <> 'guest' OR email NOT LIKE 'guest-%@guest.invalid')",
        )
        .fetch_all(&mut *tx)
        .await?;
        for row in rows {
            let pilot_id: String = row.try_get("id")?;
            let club_id: String = row.try_get("club_id")?;
            let email: String = row.try_get("email")?;
            let password_hash: String = row.try_get("password_hash").unwrap_or_default();
            let role: String = row.try_get("role")?;
            let status: String = row.try_get("status")?;
            let pilot_created: i64 = row.try_get("created_at").unwrap_or(now);
            let pilot_verified: Option<i64> = row.try_get("email_verified_at").ok();
            let email = email.trim().to_ascii_lowercase();
            if status == "guest" {
                continue;
            }
            let account_id: String = if let Some(acct) =
                sqlx::query_scalar("SELECT id FROM accounts WHERE lower(email) = lower($1)")
                    .bind(&email)
                    .fetch_optional(&mut *tx)
                    .await?
            {
                acct
            } else {
                let id = new_id();
                let verified_at: Option<i64> = sqlx::query_scalar(
                    "SELECT max(email_verified_at) FROM pilots WHERE lower(trim(email)) = $1",
                )
                .bind(&email)
                .fetch_optional(&mut *tx)
                .await?
                .flatten();
                sqlx::query(
                    "INSERT INTO accounts (id, email, password_hash, created_at, email_verified_at)
                     VALUES ($1, $2, NULL, $3, $4)",
                )
                .bind(&id)
                .bind(&email)
                .bind(pilot_created)
                .bind(verified_at)
                .execute(&mut *tx)
                .await?;
                id
            };
            let squat_password = pilot_verified.is_none() && !password_hash.trim().is_empty();
            if status == "approved"
                && pilot_verified.is_some()
                && !password_hash.trim().is_empty()
                && !squat_password
            {
                let _ = sqlx::query(
                    "UPDATE accounts SET password_hash = coalesce(nullif(trim(password_hash), ''), $1)
                     WHERE id = $2 AND email_verified_at IS NOT NULL
                       AND coalesce(trim(password_hash), '') = ''",
                )
                .bind(password_hash.trim())
                .bind(&account_id)
                .execute(&mut *tx)
                .await;
            }
            sqlx::query("UPDATE pilots SET account_id = $1 WHERE id = $2")
                .bind(&account_id)
                .bind(&pilot_id)
                .execute(&mut *tx)
                .await?;
            let _ = squat_password;
            let membership_role = if membership_role_is_admin(&role) {
                "admin"
            } else if role == "staff" {
                "staff"
            } else {
                "pilot"
            };
            let membership_status = match status.as_str() {
                "approved" => "active",
                "suspended" => "suspended",
                _ => "pending",
            };
            let member_id = new_id();
            sqlx::query(
                "INSERT INTO club_memberships (id, pilot_id, club_id, role, status, created_at)
                 VALUES ($1, $2, $3, $4, $5, $6)
                 ON CONFLICT (pilot_id, club_id) DO UPDATE SET
                   status = CASE
                     WHEN club_memberships.status IN ('active', 'suspended') THEN club_memberships.status
                     ELSE EXCLUDED.status
                   END,
                   role = club_memberships.role",
            )
            .bind(&member_id)
            .bind(&pilot_id)
            .bind(&club_id)
            .bind(membership_role)
            .bind(membership_status)
            .bind(pilot_created)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Create or return existing account by email (random id on create).
    pub async fn ensure_account_for_email(
        &self,
        email: &str,
        password: Option<&str>,
        now: i64,
    ) -> Result<String, AccountSignupError> {
        let email = email.trim().to_ascii_lowercase();
        if !email.contains('@') {
            return Err(AccountSignupError::Db);
        }
        if let Some(p) = password.filter(|s| !s.is_empty()) {
            if p.len() < 8 {
                return Err(AccountSignupError::WeakPassword);
            }
        }
        if let Some(existing) = self.account_by_email(&email).await {
            return Ok(existing.id);
        }
        let id = new_id();
        let ins = sqlx::query(
            "INSERT INTO accounts (id, email, password_hash, created_at)
             VALUES ($1, $2, NULL, $3)",
        )
        .bind(&id)
        .bind(&email)
        .bind(now)
        .execute(&self.pool)
        .await;
        match ins {
            Ok(_) => {
                if let Err(error) = super::demo_library::try_seed_account_demo(self, &id, now).await
                {
                    eprintln!("warn: account demo library seed failed for {id}: {error}");
                }
                Ok(id)
            }
            Err(e) => {
                if let Some(db_err) = e.as_database_error() {
                    if db_err.code() == Some(std::borrow::Cow::Borrowed("23505")) {
                        return self
                            .account_id_for_email(&email)
                            .await
                            .ok_or(AccountSignupError::Db);
                    }
                }
                Err(AccountSignupError::Db)
            }
        }
    }

    #[allow(dead_code)]
    pub async fn create_account(
        &self,
        email: &str,
        _password: Option<&str>,
        now: i64,
    ) -> Result<String, AccountSignupError> {
        self.ensure_account_for_email(email, None, now).await
    }

    #[allow(dead_code)]
    pub async fn issue_account_magic_signup(
        &self,
        email: &str,
        password: Option<&str>,
        signup_nonce: Option<&str>,
        now: i64,
    ) -> Result<String, DbError> {
        self.issue_account_magic_signup_with_club(email, password, signup_nonce, None, None, now)
            .await
    }

    pub async fn issue_account_magic_signup_with_club(
        &self,
        email: &str,
        password: Option<&str>,
        signup_nonce: Option<&str>,
        request_nonce: Option<&str>,
        club_id: Option<&str>,
        now: i64,
    ) -> Result<String, DbError> {
        let pending_password_hash: Option<String> = match password.filter(|p| !p.is_empty()) {
            Some(p) => Some(auth::hash_password(p).map_err(|_| DbError::protocol("hash"))?),
            None => None,
        };
        let signup_nonce_hash = signup_nonce.filter(|s| !s.is_empty()).map(digest_token);
        let request_nonce_hash = request_nonce.filter(|s| !s.is_empty()).map(digest_token);
        let club_id = club_id.map(str::trim).filter(|s| !s.is_empty());
        let email_lc = email.trim().to_ascii_lowercase();
        sqlx::query(
            "UPDATE magic_login_tokens SET used_at = $1
             WHERE lower(email) = $2 AND purpose = 'account_signup' AND used_at IS NULL",
        )
        .bind(now)
        .bind(&email_lc)
        .execute(&self.pool)
        .await?;
        let raw = auth::new_share_token();
        let token_hash = digest_token(&raw);
        let id = new_id();
        let expires = now + ACCOUNT_MAGIC_TTL_MS;
        let account_id: Option<String> = self.account_by_email(email).await.map(|a| a.id);
        sqlx::query(
            "INSERT INTO magic_login_tokens (id, email, token_hash, created_at, expires_at, purpose, account_id, pending_password_hash, signup_nonce_hash, club_id, request_nonce_hash)
             VALUES ($1, $2, $3, $4, $5, 'account_signup', $6, $7, $8, $9, $10)",
        )
        .bind(&id)
        .bind(&email_lc)
        .bind(&token_hash)
        .bind(now)
        .bind(expires)
        .bind(account_id.as_deref())
        .bind(pending_password_hash.as_deref())
        .bind(signup_nonce_hash.as_deref())
        .bind(club_id)
        .bind(request_nonce_hash.as_deref())
        .execute(&self.pool)
        .await?;
        Ok(raw)
    }

    pub async fn issue_account_magic_login(
        &self,
        email: &str,
        request_nonce: Option<&str>,
        now: i64,
    ) -> Result<Option<String>, DbError> {
        let Some(acct) = self.account_by_email(email).await else {
            return Ok(None);
        };
        if acct.suspended_at.is_some() {
            return Ok(None);
        }
        let raw = auth::new_share_token();
        let token_hash = digest_token(&raw);
        let request_nonce_hash = request_nonce.map(digest_token);
        let id = new_id();
        let expires = now + ACCOUNT_MAGIC_TTL_MS;
        sqlx::query(
            "INSERT INTO magic_login_tokens (id, email, token_hash, created_at, expires_at, purpose, account_id, request_nonce_hash)
             VALUES ($1, $2, $3, $4, $5, 'account_login', $6, $7)",
        )
        .bind(&id)
        .bind(email.trim().to_ascii_lowercase())
        .bind(&token_hash)
        .bind(now)
        .bind(expires)
        .bind(&acct.id)
        .bind(request_nonce_hash.as_deref())
        .execute(&self.pool)
        .await?;
        Ok(Some(raw))
    }

    pub async fn peek_magic_token_purpose(&self, raw_token: &str) -> Option<String> {
        let token_hash = digest_token(raw_token.trim());
        sqlx::query_scalar("SELECT purpose FROM magic_login_tokens WHERE token_hash = $1")
            .bind(&token_hash)
            .fetch_optional(&self.pool)
            .await
            .ok()
            .flatten()
    }

    pub async fn peek_account_magic_web(
        &self,
        raw_token: &str,
        now: i64,
    ) -> crate::club::magic_web::MagicTokenView {
        let token_hash = digest_token(raw_token.trim());
        let row = sqlx::query(
            "SELECT email, expires_at, used_at, purpose, request_nonce_hash
             FROM magic_login_tokens WHERE token_hash = $1",
        )
        .bind(&token_hash)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten();
        let Some(row) = row else {
            return crate::club::magic_web::MagicTokenView {
                email: String::new(),
                purpose: String::new(),
                invalid: true,
                expired: false,
                used: false,
                app_bound: false,
            };
        };
        let email: String = row.try_get(0).unwrap_or_default();
        let expires_at: i64 = row.try_get(1).unwrap_or(0);
        let used_at: Option<i64> = row.try_get(2).ok().flatten();
        let purpose: String = row.try_get(3).unwrap_or_default();
        let _request_nonce_hash: Option<String> = row.try_get(4).ok().flatten();
        let browser_account = matches!(purpose.as_str(), "account_signup" | "account_login");
        let membership_invite = matches!(
            purpose.as_str(),
            crate::club::db_memberships_admin::ADMIN_INVITE_PURPOSE
                | crate::club::db_memberships_admin::PILOT_INVITE_PURPOSE
        );
        if !browser_account && !membership_invite {
            return crate::club::magic_web::MagicTokenView {
                email,
                purpose,
                invalid: true,
                expired: false,
                used: false,
                app_bound: false,
            };
        }
        crate::club::magic_web::MagicTokenView {
            email,
            purpose,
            invalid: false,
            expired: now > expires_at,
            used: used_at.is_some(),
            // A stored request nonce proves the requesting app (`nonceMatched`).
            // It does not bind the link to that device.
            app_bound: false,
        }
    }

    fn signup_nonce_matches(token_nonce: Option<&str>, cookie_nonce: Option<&str>) -> bool {
        match (token_nonce, cookie_nonce.filter(|s| !s.is_empty())) {
            (Some(tn), Some(cn)) => Self::stored_nonce_hash_matches(tn, cn),
            _ => false,
        }
    }

    fn stored_nonce_hash_matches(stored_hash: &str, client_nonce: &str) -> bool {
        let dig = digest_token(client_nonce);
        stored_hash.len() == dig.len()
            && subtle::ConstantTimeEq::ct_eq(stored_hash.as_bytes(), dig.as_bytes()).into()
    }

    pub async fn consume_account_magic(
        &self,
        raw_token: &str,
        signup_nonce: Option<&str>,
        client_request_nonce: Option<&str>,
        now: i64,
    ) -> Result<AccountMagicRedeem, crate::club::db_auth_pg::MagicConsumeError> {
        use crate::club::db_auth_pg::MagicConsumeError;
        let token_hash = digest_token(raw_token.trim());
        let row = sqlx::query(
            "SELECT id, email, expires_at, used_at, purpose, account_id, pending_password_hash, signup_nonce_hash, club_id, request_nonce_hash
             FROM magic_login_tokens WHERE token_hash = $1",
        )
        .bind(&token_hash)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| MagicConsumeError::Invalid)?;
        let Some(row) = row else {
            return Err(MagicConsumeError::Invalid);
        };
        let id: String = row.try_get(0).map_err(|_| MagicConsumeError::Invalid)?;
        let email: String = row.try_get(1).map_err(|_| MagicConsumeError::Invalid)?;
        let expires_at: i64 = row.try_get(2).map_err(|_| MagicConsumeError::Invalid)?;
        let used_at: Option<i64> = row.try_get(3).map_err(|_| MagicConsumeError::Invalid)?;
        let purpose: String = row.try_get(4).unwrap_or_default();
        let account_id: Option<String> = row.try_get(5).ok();
        let pending_password_hash: Option<String> = row.try_get(6).ok().flatten();
        let token_signup_nonce_hash: Option<String> = row.try_get(7).ok().flatten();
        let token_club_id: Option<String> = row.try_get(8).ok().flatten();
        let token_request_nonce_hash: Option<String> = row.try_get(9).ok().flatten();
        if purpose != "account_signup" && purpose != "account_login" {
            return Err(MagicConsumeError::Invalid);
        }
        if used_at.is_some() {
            return Err(MagicConsumeError::Used);
        }
        if now > expires_at {
            return Err(MagicConsumeError::Expired);
        }
        // Missing nonce still redeems: whichever device opens the link may sign in.
        // A presented nonce that does not match is rejected and does not consume the token.
        let nonce_matched = if let Some(ref stored) = token_request_nonce_hash {
            if let Some(cn) = client_request_nonce.filter(|s| !s.is_empty()) {
                if !Self::stored_nonce_hash_matches(stored, cn) {
                    return Err(MagicConsumeError::NonceMismatch);
                }
                true
            } else {
                false
            }
        } else {
            false
        };
        let updated = sqlx::query(
            "UPDATE magic_login_tokens SET used_at = $1 WHERE id = $2 AND used_at IS NULL",
        )
        .bind(now)
        .bind(&id)
        .execute(&self.pool)
        .await
        .map_err(|_| MagicConsumeError::Invalid)?;
        if updated.rows_affected() == 0 {
            return Err(MagicConsumeError::Used);
        }
        let (acct_id, newly_created) = if let Some(aid) = account_id {
            (aid, false)
        } else if let Some(row) = self.account_by_email(&email).await {
            (row.id, false)
        } else {
            let aid = new_id();
            sqlx::query(
                "INSERT INTO accounts (id, email, created_at, email_verified_at)
                 VALUES ($1, $2, $3, $4)",
            )
            .bind(&aid)
            .bind(email.trim().to_ascii_lowercase())
            .bind(now)
            .bind(if purpose.as_str() == "account_signup" {
                Some(now)
            } else {
                None
            })
            .execute(&self.pool)
            .await
            .map_err(|_| MagicConsumeError::Invalid)?;
            (aid, true)
        };
        let was_unverified: bool =
            sqlx::query_scalar("SELECT email_verified_at IS NULL FROM accounts WHERE id = $1")
                .bind(&acct_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(|_| MagicConsumeError::Invalid)?
                .unwrap_or(false);
        if purpose == "account_signup" || purpose == "account_login" {
            if was_unverified {
                sqlx::query("UPDATE accounts SET password_hash = NULL WHERE id = $1")
                    .bind(&acct_id)
                    .execute(&self.pool)
                    .await
                    .map_err(|_| MagicConsumeError::Invalid)?;
                sqlx::query("DELETE FROM account_sessions WHERE account_id = $1")
                    .bind(&acct_id)
                    .execute(&self.pool)
                    .await
                    .map_err(|_| MagicConsumeError::Invalid)?;
            }
            sqlx::query(
                "UPDATE accounts SET email_verified_at = coalesce(email_verified_at, $1) WHERE id = $2",
            )
            .bind(now)
            .bind(&acct_id)
            .execute(&self.pool)
            .await
            .map_err(|_| MagicConsumeError::Invalid)?;
            if was_unverified {
                let apply_pending = pending_password_hash
                    .as_deref()
                    .filter(|h| !h.is_empty())
                    .filter(|_| {
                        purpose == "account_signup"
                            && (nonce_matched
                                || Self::signup_nonce_matches(
                                    token_signup_nonce_hash.as_deref(),
                                    signup_nonce,
                                ))
                    });
                if let Some(hash) = apply_pending {
                    sqlx::query("UPDATE accounts SET password_hash = $1 WHERE id = $2")
                        .bind(hash)
                        .bind(&acct_id)
                        .execute(&self.pool)
                        .await
                        .map_err(|_| MagicConsumeError::Invalid)?;
                }
            }
        }
        let acct = self
            .account_by_id(&acct_id)
            .await
            .ok_or(MagicConsumeError::Invalid)?;
        if acct.suspended_at.is_some() {
            return Err(MagicConsumeError::Invalid);
        }
        if purpose == "account_signup" {
            if let Some(club_id) = token_club_id.as_deref().filter(|s| !s.is_empty()) {
                let allow_club_join = newly_created
                    || was_unverified
                    || token_signup_nonce_hash.is_none()
                    || Self::signup_nonce_matches(token_signup_nonce_hash.as_deref(), signup_nonce);
                if allow_club_join {
                    let _ = self
                        .join_club_with_account(&acct.id, club_id, "", "", now)
                        .await;
                }
            }
        }
        if newly_created
            || (was_unverified
                && (purpose.as_str() == "account_signup" || purpose == "account_login"))
        {
            if let Err(error) =
                super::demo_library::try_seed_account_demo(self, &acct_id, now).await
            {
                eprintln!("warn: account demo library seed failed for {acct_id}: {error}");
            }
        }
        Ok(AccountMagicRedeem {
            account: acct,
            nonce_matched,
        })
    }

    #[allow(dead_code)]
    pub async fn create_account_session(
        &self,
        account_id: &str,
        active_membership_id: Option<&str>,
        now: i64,
    ) -> Result<String, DbError> {
        self.create_account_session_auth(
            account_id,
            active_membership_id,
            now,
            ACCOUNT_SESSION_AUTH_PASSWORD,
        )
        .await
    }

    pub async fn create_account_session_auth(
        &self,
        account_id: &str,
        active_membership_id: Option<&str>,
        now: i64,
        auth_method: &str,
    ) -> Result<String, DbError> {
        let session_id = new_session_id();
        let session_db_id = digest_token(&session_id);
        let exp = now + SESSION_TTL_SEC * 1000;
        sqlx::query(
            "INSERT INTO account_sessions (id, account_id, active_membership_id, expires_at, created_at, auth_method)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(&session_db_id)
        .bind(account_id)
        .bind(active_membership_id)
        .bind(exp)
        .bind(now)
        .bind(auth_method)
        .execute(&self.pool)
        .await?;
        Ok(session_id)
    }

    fn validate_account_password_new(password: &str) -> Result<(), AccountSignupError> {
        if password.len() < 8 {
            return Err(AccountSignupError::WeakPassword);
        }
        if password.len() > auth::ACCOUNT_PASSWORD_MAX_CHARS {
            return Err(AccountSignupError::TooLong);
        }
        #[allow(clippy::needless_as_bytes)]
        if password.as_bytes().len() > auth::ACCOUNT_PASSWORD_MAX_BYTES {
            return Err(AccountSignupError::TooLong);
        }
        if auth::password_is_common(password) {
            return Err(AccountSignupError::CommonPassword);
        }
        Ok(())
    }

    pub async fn account_session_is_fresh(&self, session_raw: &str, now: i64) -> bool {
        let session_db_id = auth::digest_token(session_raw);
        let created: Option<i64> =
            sqlx::query_scalar("SELECT created_at FROM account_sessions WHERE id = $1")
                .bind(&session_db_id)
                .fetch_optional(&self.pool)
                .await
                .ok()
                .flatten();
        created.is_some_and(|c| c > 0 && now.saturating_sub(c) <= ACCOUNT_PASSWORD_RECENT_AUTH_MS)
    }

    pub async fn account_session_magic_fresh(&self, session_raw: &str, now: i64) -> bool {
        if !self.account_session_is_fresh(session_raw, now).await {
            return false;
        }
        let session_db_id = auth::digest_token(session_raw);
        let method: Option<String> =
            sqlx::query_scalar("SELECT auth_method FROM account_sessions WHERE id = $1")
                .bind(&session_db_id)
                .fetch_optional(&self.pool)
                .await
                .ok()
                .flatten();
        method.as_deref() == Some(ACCOUNT_SESSION_AUTH_MAGIC)
    }

    pub async fn set_account_password(
        &self,
        account_id: &str,
        new_password: &str,
        now: i64,
        current_password: Option<&str>,
        keep_session_raw: Option<&str>,
    ) -> Result<(), AccountSignupError> {
        Self::validate_account_password_new(new_password)?;
        let verified: Option<i64> =
            sqlx::query_scalar("SELECT email_verified_at FROM accounts WHERE id = $1")
                .bind(account_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(|_| AccountSignupError::Db)?
                .flatten();
        if verified.is_none() {
            return Err(AccountSignupError::Db);
        }
        let existing_hash: Option<String> =
            sqlx::query_scalar("SELECT password_hash FROM accounts WHERE id = $1")
                .bind(account_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(|_| AccountSignupError::Db)?
                .flatten();
        let session_fresh = if let Some(raw) = keep_session_raw {
            self.account_session_is_fresh(raw, now).await
        } else {
            false
        };
        let magic_fresh = if let Some(raw) = keep_session_raw {
            self.account_session_magic_fresh(raw, now).await
        } else {
            false
        };
        let has_password = existing_hash.as_deref().is_some_and(|h| !h.is_empty());
        let current_ok = existing_hash
            .as_deref()
            .is_some_and(|hash| current_password.is_some_and(|p| auth::verify_password(p, hash)));
        if has_password {
            if current_password.is_some_and(|p| !p.is_empty()) && !current_ok {
                return Err(AccountSignupError::WrongPassword);
            }
            if !current_ok && !magic_fresh {
                return if current_password.is_some() {
                    Err(AccountSignupError::WrongPassword)
                } else {
                    Err(AccountSignupError::AuthRequired)
                };
            }
        } else if !session_fresh {
            return Err(AccountSignupError::AuthRequired);
        }
        let hash = auth::hash_password(new_password).map_err(|_| AccountSignupError::Db)?;
        let keep_id = keep_session_raw.map(auth::digest_token);
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AccountSignupError::Db)?;
        sqlx::query("UPDATE accounts SET password_hash = $1 WHERE id = $2")
            .bind(&hash)
            .bind(account_id)
            .execute(&mut *tx)
            .await
            .map_err(|_| AccountSignupError::Db)?;
        if let Some(keep) = keep_id.as_deref() {
            sqlx::query(
                "UPDATE account_sessions SET auth_method = $1 WHERE id = $2 AND account_id = $3",
            )
            .bind(ACCOUNT_SESSION_AUTH_PASSWORD)
            .bind(keep)
            .bind(account_id)
            .execute(&mut *tx)
            .await
            .map_err(|_| AccountSignupError::Db)?;
            sqlx::query("DELETE FROM account_sessions WHERE account_id = $1 AND id <> $2")
                .bind(account_id)
                .bind(keep)
                .execute(&mut *tx)
                .await
                .map_err(|_| AccountSignupError::Db)?;
        } else {
            sqlx::query("DELETE FROM account_sessions WHERE account_id = $1")
                .bind(account_id)
                .execute(&mut *tx)
                .await
                .map_err(|_| AccountSignupError::Db)?;
        }
        sqlx::query(
            "DELETE FROM pilot_sessions WHERE pilot_id IN (SELECT id FROM pilots WHERE account_id = $1)",
        )
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|_| AccountSignupError::Db)?;
        sqlx::query(
            "UPDATE magic_login_tokens SET used_at = $1
             WHERE purpose = $2 AND used_at IS NULL AND account_id = $3",
        )
        .bind(now)
        .bind(PASSWORD_RESET_PURPOSE)
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|_| AccountSignupError::Db)?;
        tx.commit().await.map_err(|_| AccountSignupError::Db)?;
        Ok(())
    }

    /// Reserve one password-reset request. `Ok(None)` means the caller may continue.
    /// `Ok(Some(retry_after_secs))` means the email or IP window, or the table cap, is full.
    ///
    /// The check and insert run under transaction-scoped advisory locks for this email and
    /// this IP, so parallel bursts cannot pass the same limit twice. Rows older than the
    /// one-hour window are deleted before the cap is applied, and that prune is kept even
    /// when the request is refused.
    pub async fn reserve_password_reset_send(
        &self,
        email: &str,
        ip: &str,
        now: i64,
    ) -> Result<Option<u64>, DbError> {
        let email = normalize_reset_email(email);
        let cutoff = now - PASSWORD_RESET_WINDOW_MS;
        let mut tx = self.pool.begin().await?;
        // Fixed order: table cap, then this email, then this IP.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
            .bind("password-reset-send-log")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
            .bind(format!("password-reset-email:{email}"))
            .execute(&mut *tx)
            .await?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
            .bind(format!("password-reset-ip:{ip}"))
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM password_reset_send_log WHERE ts <= $1")
            .bind(cutoff)
            .execute(&mut *tx)
            .await?;
        let total: i64 = sqlx::query_scalar("SELECT COUNT(*)::bigint FROM password_reset_send_log")
            .fetch_one(&mut *tx)
            .await?;
        if total >= PASSWORD_RESET_LOG_CAP {
            let oldest: Option<i64> =
                sqlx::query_scalar("SELECT MIN(ts) FROM password_reset_send_log")
                    .fetch_one(&mut *tx)
                    .await?;
            tx.commit().await?;
            return Ok(Some(reset_retry_after(oldest.unwrap_or(now), now)));
        }
        let email_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*)::bigint FROM password_reset_send_log WHERE email = $1",
        )
        .bind(&email)
        .fetch_one(&mut *tx)
        .await?;
        if email_count >= PASSWORD_RESET_MAX_PER_EMAIL {
            let oldest: Option<i64> =
                sqlx::query_scalar("SELECT MIN(ts) FROM password_reset_send_log WHERE email = $1")
                    .bind(&email)
                    .fetch_one(&mut *tx)
                    .await?;
            tx.commit().await?;
            return Ok(Some(reset_retry_after(oldest.unwrap_or(now), now)));
        }
        let ip_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*)::bigint FROM password_reset_send_log WHERE ip = $1",
        )
        .bind(ip)
        .fetch_one(&mut *tx)
        .await?;
        if ip_count >= PASSWORD_RESET_MAX_PER_IP {
            let oldest: Option<i64> =
                sqlx::query_scalar("SELECT MIN(ts) FROM password_reset_send_log WHERE ip = $1")
                    .bind(ip)
                    .fetch_one(&mut *tx)
                    .await?;
            tx.commit().await?;
            return Ok(Some(reset_retry_after(oldest.unwrap_or(now), now)));
        }
        sqlx::query("INSERT INTO password_reset_send_log (email, ip, ts) VALUES ($1, $2, $3)")
            .bind(&email)
            .bind(ip)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(None)
    }

    /// Issue a reset token when the account has a user-set password.
    /// Missing accounts and accounts without a password take the same steps
    /// (random token, SHA-256, lookup, one write) and return `None`.
    pub async fn issue_password_reset(
        &self,
        email: &str,
        now: i64,
    ) -> Result<Option<PasswordResetIssued>, DbError> {
        let _ = auth::verify_password(email, auth::DUMMY_PASSWORD_HASH);
        let email_lc = normalize_reset_email(email);
        let raw = auth::new_password_reset_token();
        let token_hash = digest_token(&raw);
        let row = sqlx::query(
            "SELECT id, email, coalesce(password_hash, ''), email_verified_at, suspended_at, locale
             FROM accounts WHERE lower(email) = $1",
        )
        .bind(&email_lc)
        .fetch_optional(&self.pool)
        .await?;
        let eligible = row.as_ref().and_then(|row| {
            let hash: String = row.try_get(2).unwrap_or_default();
            let verified: Option<i64> = row.try_get(3).ok().flatten();
            let suspended: Option<i64> = row.try_get(4).ok().flatten();
            if hash.trim().is_empty() || verified.is_none() || suspended.is_some() {
                return None;
            }
            let id: String = row.try_get(0).ok()?;
            let stored_email: String = row.try_get(1).ok()?;
            let locale: String = row
                .try_get::<Option<String>, _>(5)
                .ok()
                .flatten()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "es".to_string());
            Some((id, stored_email, locale))
        });
        if let Some((id, stored_email, locale)) = eligible {
            let mut tx = self.pool.begin().await?;
            sqlx::query(
                "UPDATE magic_login_tokens SET used_at = $1
                 WHERE lower(email) = $2 AND purpose = $3 AND used_at IS NULL",
            )
            .bind(now)
            .bind(&email_lc)
            .bind(PASSWORD_RESET_PURPOSE)
            .execute(&mut *tx)
            .await?;
            let token_id = new_id();
            let expires = now + PASSWORD_RESET_TTL_MS;
            sqlx::query(
                "INSERT INTO magic_login_tokens
                    (id, email, token_hash, created_at, expires_at, purpose, account_id)
                 VALUES ($1, $2, $3, $4, $5, $6, $7)",
            )
            .bind(&token_id)
            .bind(&email_lc)
            .bind(&token_hash)
            .bind(now)
            .bind(expires)
            .bind(PASSWORD_RESET_PURPOSE)
            .bind(&id)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            return Ok(Some(PasswordResetIssued {
                raw_token: raw,
                email: stored_email,
                locale,
            }));
        }
        sqlx::query(
            "UPDATE magic_login_tokens SET used_at = used_at
             WHERE token_hash = $1 AND purpose = $2",
        )
        .bind(&token_hash)
        .bind(PASSWORD_RESET_PURPOSE)
        .execute(&self.pool)
        .await?;
        Ok(None)
    }

    pub async fn peek_password_reset(&self, raw_token: &str, now: i64) -> PasswordResetView {
        let token_hash = digest_token(raw_token.trim());
        let row = sqlx::query(
            "SELECT account_id, email, expires_at, used_at, purpose
             FROM magic_login_tokens WHERE token_hash = $1",
        )
        .bind(&token_hash)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten();
        let Some(row) = row else {
            return PasswordResetView::invalid();
        };
        let purpose: String = row.try_get(4).unwrap_or_default();
        if purpose != PASSWORD_RESET_PURPOSE {
            return PasswordResetView::invalid();
        }
        let account_id: String = row.try_get(0).ok().flatten().unwrap_or_default();
        let email: String = row.try_get(1).unwrap_or_default();
        let expires_at: i64 = row.try_get(2).unwrap_or(0);
        let used_at: Option<i64> = row.try_get(3).ok().flatten();
        PasswordResetView {
            account_id,
            email,
            invalid: false,
            expired: now > expires_at,
            used: used_at.is_some(),
        }
    }

    /// Set the password from a single-use reset token and revoke every session.
    /// A weak or common password does not mark the token used.
    pub async fn consume_password_reset(
        &self,
        raw_token: &str,
        new_password: &str,
        now: i64,
    ) -> Result<AccountRow, PasswordResetError> {
        Self::validate_account_password_new(new_password).map_err(|err| match err {
            AccountSignupError::WeakPassword => PasswordResetError::WeakPassword,
            AccountSignupError::CommonPassword => PasswordResetError::CommonPassword,
            AccountSignupError::TooLong => PasswordResetError::TooLong,
            _ => PasswordResetError::Db,
        })?;
        let hash = auth::hash_password(new_password).map_err(|_| PasswordResetError::Db)?;
        let token_hash = digest_token(raw_token.trim());
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| PasswordResetError::Db)?;
        let row = sqlx::query(
            "SELECT id, account_id, expires_at, used_at, purpose
             FROM magic_login_tokens WHERE token_hash = $1 FOR UPDATE",
        )
        .bind(&token_hash)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| PasswordResetError::Db)?;
        let Some(row) = row else {
            return Err(PasswordResetError::Invalid);
        };
        let id: String = row.try_get(0).map_err(|_| PasswordResetError::Invalid)?;
        let account_id: Option<String> = row.try_get(1).ok().flatten();
        let expires_at: i64 = row.try_get(2).map_err(|_| PasswordResetError::Invalid)?;
        let used_at: Option<i64> = row.try_get(3).ok().flatten();
        let purpose: String = row.try_get(4).unwrap_or_default();
        if purpose != PASSWORD_RESET_PURPOSE {
            return Err(PasswordResetError::Invalid);
        }
        if used_at.is_some() {
            return Err(PasswordResetError::Used);
        }
        if now > expires_at {
            return Err(PasswordResetError::Expired);
        }
        let Some(account_id) = account_id.filter(|s| !s.is_empty()) else {
            return Err(PasswordResetError::Invalid);
        };
        let suspended: Option<i64> =
            sqlx::query_scalar("SELECT suspended_at FROM accounts WHERE id = $1")
                .bind(&account_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|_| PasswordResetError::Db)?
                .flatten();
        if suspended.is_some() {
            return Err(PasswordResetError::Invalid);
        }
        let updated = sqlx::query(
            "UPDATE magic_login_tokens SET used_at = $1 WHERE id = $2 AND used_at IS NULL",
        )
        .bind(now)
        .bind(&id)
        .execute(&mut *tx)
        .await
        .map_err(|_| PasswordResetError::Db)?;
        if updated.rows_affected() == 0 {
            return Err(PasswordResetError::Used);
        }
        sqlx::query("UPDATE accounts SET password_hash = $1 WHERE id = $2")
            .bind(&hash)
            .bind(&account_id)
            .execute(&mut *tx)
            .await
            .map_err(|_| PasswordResetError::Db)?;
        sqlx::query("DELETE FROM account_sessions WHERE account_id = $1")
            .bind(&account_id)
            .execute(&mut *tx)
            .await
            .map_err(|_| PasswordResetError::Db)?;
        sqlx::query(
            "DELETE FROM pilot_sessions WHERE pilot_id IN (SELECT id FROM pilots WHERE account_id = $1)",
        )
        .bind(&account_id)
        .execute(&mut *tx)
        .await
        .map_err(|_| PasswordResetError::Db)?;
        tx.commit().await.map_err(|_| PasswordResetError::Db)?;
        self.account_by_id(&account_id)
            .await
            .ok_or(PasswordResetError::Db)
    }

    pub async fn pilot_for_active_membership(&self, membership_id: &str) -> Option<PilotRow> {
        let row = sqlx::query(
            "SELECT m.pilot_id, m.status, m.club_id FROM club_memberships m WHERE m.id = $1",
        )
        .bind(membership_id)
        .fetch_optional(&self.pool)
        .await
        .ok()??;
        let pilot_id: String = row.try_get(0).ok()?;
        let mem_status: String = row.try_get(1).ok()?;
        if !MembershipStatus::parse(&mem_status).allows_club_api() {
            return None;
        }
        let row = sqlx::query(
            "SELECT id, club_id, name, email, license_no, status, role, locale
             FROM pilots WHERE id = $1 AND club_id IS NOT NULL",
        )
        .bind(&pilot_id)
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
            locale: row.try_get(7).ok().flatten(),
        })
    }

    /// Look up the account's personal (club-less) pilot id without creating one.
    pub async fn personal_pilot_id_for_account(&self, account_id: &str) -> Option<String> {
        sqlx::query_scalar(
            "SELECT p.id
             FROM pilots p
             JOIN accounts a ON a.id = p.account_id
             WHERE p.account_id = $1
               AND p.club_id IS NULL
               AND a.suspended_at IS NULL",
        )
        .bind(account_id)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten()
    }

    /// Lazily, idempotently, and race-safely create or return the account's personal pilot row
    /// (`club_id IS NULL`). Uses the partial unique index `idx_pilots_personal_account`.
    pub async fn ensure_personal_pilot(
        &self,
        account_id: &str,
        now: i64,
    ) -> Result<String, DbError> {
        let acct = self
            .account_by_id(account_id)
            .await
            .ok_or_else(|| DbError::protocol("missing account"))?;
        if acct.suspended_at.is_some() {
            return Err(DbError::protocol("account suspended"));
        }
        if let Some(existing) = self.personal_pilot_id_for_account(account_id).await {
            return Ok(existing);
        }
        let display = acct.email.split('@').next().unwrap_or("Pilot");
        let pilot_id = new_id();
        sqlx::query(
            "INSERT INTO pilots (id, club_id, account_id, name, email, license_no, status, role, password_hash, email_verified_at, created_at)
             VALUES ($1, NULL, $2, $3, $4, '', 'personal', 'pilot', '', $5, $6)
             ON CONFLICT (account_id) WHERE club_id IS NULL DO NOTHING",
        )
        .bind(&pilot_id)
        .bind(account_id)
        .bind(display)
        .bind(acct.email.trim().to_ascii_lowercase())
        .bind(acct.email_verified_at)
        .bind(now)
        .execute(&self.pool)
        .await?;
        self.personal_pilot_id_for_account(account_id)
            .await
            .ok_or_else(|| DbError::protocol("personal pilot missing"))
    }

    /// Resolve an account's per-club pilot row if and only if the account is not suspended
    /// and holds an ACTIVE membership (`club_memberships.status IN ('active','approved')`) in `club_id`.
    pub async fn active_club_pilot_for_account(
        &self,
        account_id: &str,
        club_id: &str,
    ) -> Option<PilotRow> {
        let row = sqlx::query(
            "SELECT p.id, p.club_id, p.name, p.email, p.license_no, p.status, p.role, p.locale
             FROM club_memberships m
             JOIN pilots p ON p.id = m.pilot_id
             JOIN accounts a ON a.id = p.account_id
             WHERE p.account_id = $1
               AND m.club_id = $2
               AND p.club_id = $2
               AND m.status IN ('active', 'approved')
               AND a.suspended_at IS NULL
             LIMIT 1",
        )
        .bind(account_id)
        .bind(club_id)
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
            locale: row.try_get(7).ok().flatten(),
        })
    }

    pub async fn account_login_password(
        &self,
        email: &str,
        password: &str,
        now: i64,
        ip: &str,
    ) -> Result<(String, AccountRow), LoginError> {
        self.login_throttled(ip, now).await?;
        self.login_throttled_email(email, now).await?;
        let Some(acct) = self.account_by_email(email).await else {
            let _ = auth::verify_password(password, auth::DUMMY_PASSWORD_HASH);
            let _ = self.record_login_attempt(ip, email, now).await;
            return Err(LoginError::Invalid);
        };
        if acct.suspended_at.is_some() {
            return Err(LoginError::Invalid);
        }
        if acct.email_verified_at.is_none() {
            let _ = auth::verify_password(password, auth::DUMMY_PASSWORD_HASH);
            let _ = self.record_login_attempt(ip, email, now).await;
            return Err(LoginError::Invalid);
        }
        let hash: Option<String> =
            sqlx::query_scalar("SELECT password_hash FROM accounts WHERE id = $1")
                .bind(&acct.id)
                .fetch_optional(&self.pool)
                .await
                .map_err(|_| LoginError::Invalid)?
                .flatten();
        let Some(hash) = hash.filter(|h| !h.is_empty()) else {
            let _ = auth::verify_password(password, auth::DUMMY_PASSWORD_HASH);
            let _ = self.record_login_attempt(ip, email, now).await;
            return Err(LoginError::Invalid);
        };
        if !auth::verify_password(password, &hash) {
            let _ = self.record_login_attempt(ip, email, now).await;
            return Err(LoginError::Invalid);
        }
        let session_id = self
            .create_account_session_auth(&acct.id, None, now, ACCOUNT_SESSION_AUTH_PASSWORD)
            .await
            .map_err(|_| LoginError::Invalid)?;
        Ok((session_id, acct))
    }

    pub async fn logout_account_session(&self, session_id: &str) -> Result<(), DbError> {
        let session_db_id = digest_token(session_id);
        sqlx::query("DELETE FROM account_sessions WHERE id = $1")
            .bind(&session_db_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn account_from_session(
        &self,
        session_id: &str,
        now: i64,
    ) -> Option<(AccountRow, Option<String>)> {
        let session_db_id = digest_token(session_id);
        let row = sqlx::query(
            "SELECT a.id, a.email, a.email_verified_at, a.global_role, a.suspended_at, a.locale, s.active_membership_id
             FROM account_sessions s
             JOIN accounts a ON a.id = s.account_id
             WHERE s.id = $1 AND s.expires_at > $2",
        )
        .bind(&session_db_id)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .ok()??;
        let acct = AccountRow {
            id: row.try_get(0).ok()?,
            email: row.try_get(1).ok()?,
            email_verified_at: row.try_get(2).ok()?,
            global_role: row.try_get(3).ok()?,
            suspended_at: row.try_get(4).ok()?,
            locale: row.try_get(5).ok().flatten(),
        };
        if acct.suspended_at.is_some() {
            return None;
        }
        let mem: Option<String> = row.try_get(6).ok()?;
        Some((acct, mem))
    }

    /// Sliding renewal for active `account_sessions` (`fv_account_session`): extends
    /// `expires_at` in place without rotating the session id or altering `created_at`,
    /// throttled to at most once every `SESSION_RENEW_THROTTLE_SEC`.
    pub async fn maybe_renew_account_session(
        &self,
        session_id: &str,
        now: i64,
    ) -> Result<bool, DbError> {
        let session_db_id = digest_token(session_id);
        let new_exp = now + SESSION_TTL_SEC * 1000;
        let renew_before = new_exp - auth::SESSION_RENEW_THROTTLE_SEC * 1000;
        let row = sqlx::query(
            "SELECT s.expires_at, a.suspended_at
             FROM account_sessions s
             JOIN accounts a ON a.id = s.account_id
             WHERE s.id = $1",
        )
        .bind(&session_db_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(false);
        };
        let expires_at: i64 = row.try_get(0)?;
        let suspended_at: Option<i64> = row.try_get(1).ok().flatten();
        if suspended_at.is_some() || expires_at <= now || expires_at > renew_before {
            return Ok(false);
        }
        let updated = sqlx::query(
            "UPDATE account_sessions SET expires_at = $1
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

    /// When landing on a club staff URL right after account password login, pick an active
    /// membership so `session_pilot` can resolve without an extra switch-club round trip.
    pub async fn maybe_auto_select_membership_for_landing(
        &self,
        account_session_id: &str,
        account_id: &str,
        landing: &str,
        now: i64,
    ) {
        let needs_club = landing.starts_with("/club-screen")
            || landing.starts_with("/club-admin")
            || landing.starts_with("/club-pilot");
        if !needs_club {
            return;
        }
        if self
            .account_from_session(account_session_id, now)
            .await
            .and_then(|(_, mem)| mem)
            .is_some()
        {
            return;
        }
        let memberships = self.list_account_memberships(account_id).await;
        let active: Vec<_> = memberships
            .into_iter()
            .filter(|m| {
                crate::club::membership_status::MembershipStatus::parse(&m.status).allows_club_api()
            })
            .collect();
        let prefer_admin =
            landing.starts_with("/club-screen") || landing.starts_with("/club-admin");
        let pick = if prefer_admin {
            active.iter().find(|m| m.role == "admin").or(active.first())
        } else {
            active.first()
        };
        if let Some(m) = pick {
            let _ = self
                .set_active_membership(account_session_id, &m.id, now)
                .await;
        }
    }

    pub async fn set_active_membership(
        &self,
        account_session_id: &str,
        membership_id: &str,
        now: i64,
    ) -> Result<PilotRow, DbError> {
        let session_db_id = digest_token(account_session_id);
        let acct = self
            .account_from_session(account_session_id, now)
            .await
            .ok_or_else(|| DbError::protocol("no session"))?;
        let (account, _) = acct;
        if account.email_verified_at.is_none() {
            return Err(DbError::protocol("email not verified"));
        }
        let row = sqlx::query(
            "SELECT m.id, m.pilot_id, m.club_id, m.role, m.status
             FROM club_memberships m
             JOIN pilots p ON p.id = m.pilot_id
             WHERE m.id = $1 AND p.account_id = $2",
        )
        .bind(membership_id)
        .bind(&account.id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Err(DbError::protocol("membership not found"));
        };
        let status: String = row.try_get(4)?;
        if !MembershipStatus::parse(&status).allows_club_api() {
            return Err(DbError::protocol("membership not active"));
        }
        let club_id: String = row.try_get(2)?;
        if self.club_operational(&club_id).await.is_err() {
            return Err(DbError::protocol("club unavailable"));
        }
        sqlx::query(
            "UPDATE account_sessions SET active_membership_id = $1, compat_pilot_session = NULL WHERE id = $2",
        )
        .bind(membership_id)
        .bind(&session_db_id)
        .execute(&self.pool)
        .await?;
        let pilot_id: String = row.try_get(1)?;
        let pilot = sqlx::query(
            "SELECT id, club_id, name, email, license_no, status, role, locale FROM pilots WHERE id = $1",
        )
        .bind(&pilot_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(PilotRow {
            id: pilot.try_get(0)?,
            club_id: pilot.try_get(1)?,
            name: pilot.try_get(2)?,
            email: pilot.try_get(3)?,
            license_no: pilot.try_get(4)?,
            status: pilot.try_get(5)?,
            role: pilot.try_get(6)?,
            locale: pilot.try_get(7)?,
        })
    }

    pub async fn list_account_memberships(&self, account_id: &str) -> Vec<MembershipRow> {
        let rows = sqlx::query(
            "SELECT m.id, m.pilot_id, m.club_id, c.slug, c.name, m.role, m.status
             FROM club_memberships m
             JOIN pilots p ON p.id = m.pilot_id
             JOIN clubs c ON c.id = m.club_id
             WHERE p.account_id = $1
             ORDER BY lower(c.name)",
        )
        .bind(account_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        rows.into_iter()
            .filter_map(|r| {
                Some(MembershipRow {
                    id: r.try_get(0).ok()?,
                    pilot_id: r.try_get(1).ok()?,
                    club_id: r.try_get(2).ok()?,
                    club_slug: r.try_get(3).ok(),
                    club_name: r.try_get(4).ok()?,
                    role: r.try_get(5).ok()?,
                    status: r.try_get(6).ok()?,
                })
            })
            .collect()
    }

    pub async fn join_club_with_account(
        &self,
        account_id: &str,
        club_id: &str,
        name: &str,
        license_no: &str,
        now: i64,
    ) -> Result<String, AccountJoinError> {
        let mut tx = self.pool.begin().await.map_err(|_| AccountJoinError::Db)?;
        if !lock_account_for_membership_change(&mut tx, account_id)
            .await
            .map_err(|_| AccountJoinError::Db)?
        {
            let _ = tx.rollback().await;
            return Err(AccountJoinError::NotFound);
        }
        let acct_row = sqlx::query(
            "SELECT id, email, email_verified_at, global_role, suspended_at, locale
             FROM accounts WHERE id = $1",
        )
        .bind(account_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AccountJoinError::Db)?;
        let Some(acct) = acct_row.map(|r| row_to_account(&r)) else {
            let _ = tx.rollback().await;
            return Err(AccountJoinError::NotFound);
        };
        if acct.suspended_at.is_some() {
            let _ = tx.rollback().await;
            return Err(AccountJoinError::AccountSuspended);
        }
        if acct.email_verified_at.is_none() {
            let _ = tx.rollback().await;
            return Err(AccountJoinError::Db);
        }
        let club_row =
            sqlx::query("SELECT status, email_verified_at, suspended_at FROM clubs WHERE id = $1")
                .bind(club_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|_| AccountJoinError::Db)?;
        if let Some(row) = club_row {
            let status: String = row.try_get(0).unwrap_or_default();
            let email_verified_at: Option<i64> = row.try_get(1).ok().flatten();
            let suspended_at: Option<i64> = row.try_get(2).ok().flatten();
            if suspended_at.is_some() {
                let _ = tx.rollback().await;
                return Err(AccountJoinError::ClubSuspended);
            }
            if status != "live" || email_verified_at.is_none() {
                let _ = tx.rollback().await;
                return Err(AccountJoinError::ClubClosed);
            }
        } else {
            let _ = tx.rollback().await;
            return Err(AccountJoinError::ClubClosed);
        }
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT m.id FROM club_memberships m
             JOIN pilots p ON p.id = m.pilot_id
             WHERE (p.account_id = $1 OR lower(p.email) = lower($3)) AND m.club_id = $2",
        )
        .bind(account_id)
        .bind(club_id)
        .bind(&acct.email)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AccountJoinError::Db)?;
        if existing.is_some() {
            let _ = tx.rollback().await;
            return Err(AccountJoinError::EmailExists);
        }
        let existing_pilot: Option<String> = sqlx::query_scalar(
            "SELECT id FROM pilots WHERE club_id = $1 AND lower(email) = lower($2)",
        )
        .bind(club_id)
        .bind(&acct.email)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AccountJoinError::Db)?;
        if existing_pilot.is_some() {
            let _ = tx.rollback().await;
            return Err(AccountJoinError::EmailExists);
        }
        let pilot_id = new_id();
        let member_id = new_id();
        let display = if name.trim().is_empty() {
            acct.email.split('@').next().unwrap_or("Pilot")
        } else {
            name.trim()
        };
        let pilot_verified = acct.email_verified_at.unwrap_or(now);
        let ins_pilot = sqlx::query(
            "INSERT INTO pilots (id, club_id, account_id, name, email, license_no, status, role, password_hash, email_verified_at, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, 'pending', 'pilot', '', $7, $8)",
        )
        .bind(&pilot_id)
        .bind(club_id)
        .bind(account_id)
        .bind(display)
        .bind(&acct.email)
        .bind(license_no.trim())
        .bind(pilot_verified)
        .bind(now)
        .execute(&mut *tx)
        .await;
        if let Err(e) = ins_pilot {
            let _ = tx.rollback().await;
            if let Some(db_err) = e.as_database_error() {
                if db_err.code() == Some(std::borrow::Cow::Borrowed("23505")) {
                    return Err(AccountJoinError::EmailExists);
                }
            }
            return Err(AccountJoinError::Db);
        }
        sqlx::query(
            "INSERT INTO club_memberships (id, pilot_id, club_id, role, status, created_at)
             VALUES ($1, $2, $3, 'pilot', 'pending', $4)",
        )
        .bind(&member_id)
        .bind(&pilot_id)
        .bind(club_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|_| AccountJoinError::Db)?;
        tx.commit().await.map_err(|_| AccountJoinError::Db)?;
        Ok(member_id)
    }

    pub async fn register_into_account(
        &self,
        club_id: &str,
        name: &str,
        email: &str,
        license_no: &str,
        password: &str,
        now: i64,
    ) -> Result<(String, String), RegisterError> {
        if password.len() < 8 {
            return Err(RegisterError::WeakPassword);
        }
        let email = email.trim().to_ascii_lowercase();
        if self.account_by_email(&email).await.is_none() {
            self.ensure_account_for_email(&email, None, now)
                .await
                .map_err(|e| match e {
                    AccountSignupError::WeakPassword
                    | AccountSignupError::TooLong
                    | AccountSignupError::CommonPassword => RegisterError::WeakPassword,
                    AccountSignupError::Db | AccountSignupError::EmailExists => {
                        RegisterError::Db(DbError::protocol("account"))
                    }
                    AccountSignupError::WrongPassword | AccountSignupError::AuthRequired => {
                        RegisterError::Db(DbError::protocol("account"))
                    }
                })?;
        }
        let acct = self.account_by_email(&email).await;
        let (pilot_account_id, pilot_password_hash) = match acct.as_ref() {
            Some(a) if a.email_verified_at.is_some() => (Some(a.id.clone()), String::new()),
            Some(a) => (
                Some(a.id.clone()),
                auth::hash_password(password).map_err(|_| RegisterError::Hash)?,
            ),
            None => (
                None,
                auth::hash_password(password).map_err(|_| RegisterError::Hash)?,
            ),
        };
        let pilot_id = new_id();
        let member_id = new_id();
        let mut tx = self.pool.begin().await.map_err(RegisterError::Db)?;
        if let Some(ref aid) = pilot_account_id {
            if !lock_account_for_membership_change(&mut tx, aid)
                .await
                .map_err(RegisterError::Db)?
            {
                let _ = tx.rollback().await;
                return Err(RegisterError::Db(DbError::protocol("account not found")));
            }
        }
        let existing_pilot: Option<String> = sqlx::query_scalar(
            "SELECT id FROM pilots WHERE club_id = $1 AND lower(email) = lower($2)",
        )
        .bind(club_id)
        .bind(&email)
        .fetch_optional(&mut *tx)
        .await
        .map_err(RegisterError::Db)?;
        if existing_pilot.is_some() {
            let _ = tx.rollback().await;
            return Err(RegisterError::EmailExists);
        }
        sqlx::query(
            "INSERT INTO pilots (id, club_id, account_id, name, email, license_no, status, role, password_hash, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, 'pending', 'pilot', $7, $8)",
        )
        .bind(&pilot_id)
        .bind(club_id)
        .bind(pilot_account_id.as_deref())
        .bind(name.trim())
        .bind(&email)
        .bind(license_no.trim())
        .bind(pilot_password_hash)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(RegisterError::Db)?;
        sqlx::query(
            "INSERT INTO club_memberships (id, pilot_id, club_id, role, status, created_at)
             VALUES ($1, $2, $3, 'pilot', 'pending', $4)",
        )
        .bind(&member_id)
        .bind(&pilot_id)
        .bind(club_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(RegisterError::Db)?;
        tx.commit().await.map_err(RegisterError::Db)?;
        Ok((pilot_id, member_id))
    }

    /// Compat: mint or reuse `pilot_sessions` for the active pilot (switch-club / legacy callers).
    #[allow(dead_code)] // exercised by integration tests; not used on hot viewer path (N-6).
    pub async fn pilot_session_for_account(
        &self,
        account_session_id: &str,
        now: i64,
    ) -> Option<(String, PilotRow)> {
        let session_db_id = auth::digest_token(account_session_id);
        let (_, active_mem) = self.account_from_session(account_session_id, now).await?;
        let mem_id = active_mem?;
        let row =
            sqlx::query("SELECT m.pilot_id, m.status FROM club_memberships m WHERE m.id = $1")
                .bind(&mem_id)
                .fetch_optional(&self.pool)
                .await
                .ok()??;
        let pilot_id: String = row.try_get(0).ok()?;
        let mem_status: String = row.try_get(1).ok()?;
        if !MembershipStatus::parse(&mem_status).allows_club_api() {
            return None;
        }
        if let Some(reuse_hash) = sqlx::query_scalar::<_, Option<String>>(
            "SELECT compat_pilot_session FROM account_sessions WHERE id = $1",
        )
        .bind(&session_db_id)
        .fetch_optional(&self.pool)
        .await
        .ok()
        .flatten()
        .flatten()
        {
            if let Some(pilot) = self.pilot_from_pilot_session_db_id(&reuse_hash, now).await {
                if pilot.id == pilot_id {
                    return Some((String::new(), pilot));
                }
            }
        }
        let session = self.create_pilot_session(&pilot_id, now).await.ok()?;
        let pilot_session_db_id = auth::digest_token(&session);
        let _ = sqlx::query("UPDATE account_sessions SET compat_pilot_session = $1 WHERE id = $2")
            .bind(&pilot_session_db_id)
            .bind(&session_db_id)
            .execute(&self.pool)
            .await;
        let pilot = self.pilot_from_session(&session, now).await?;
        Some((session, pilot))
    }

    pub async fn membership_club_id(&self, membership_id: &str) -> Result<Option<String>, DbError> {
        sqlx::query_scalar("SELECT club_id FROM club_memberships WHERE id = $1")
            .bind(membership_id)
            .fetch_optional(&self.pool)
            .await
    }

    pub async fn approve_membership(&self, membership_id: &str, now: i64) -> Result<(), DbError> {
        let pre_account_id: Option<String> = sqlx::query_scalar(
            "SELECT p.account_id
             FROM club_memberships m
             JOIN pilots p ON p.id = m.pilot_id
             WHERE m.id = $1",
        )
        .bind(membership_id)
        .fetch_optional(&self.pool)
        .await?
        .flatten();

        let mut tx = self.pool.begin().await?;
        if let Some(ref aid) = pre_account_id {
            if !lock_account_for_membership_change(&mut tx, aid).await? {
                let _ = tx.rollback().await;
                return Err(DbError::protocol("missing account"));
            }
        }
        let row = sqlx::query(
            "SELECT m.pilot_id, m.club_id, m.status, p.account_id, a.email_verified_at, p.email_verified_at
             FROM club_memberships m
             JOIN pilots p ON p.id = m.pilot_id
             LEFT JOIN accounts a ON a.id = p.account_id
             WHERE m.id = $1
             FOR UPDATE OF m",
        )
        .bind(membership_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            return Err(DbError::protocol("missing membership"));
        };
        let pilot_id: String = row.try_get(0)?;
        let club_id: String = row.try_get(1)?;
        let cur_status: String = row.try_get(2)?;
        let cur_account_id: Option<String> = row.try_get(3).ok().flatten();
        let account_verified: Option<i64> = row.try_get(4).ok().flatten();
        let pilot_verified: Option<i64> = row.try_get(5).ok().flatten();
        if pre_account_id.is_some() && cur_account_id != pre_account_id {
            return Err(DbError::protocol("missing account"));
        }
        if pre_account_id.is_none() {
            if let Some(ref aid) = cur_account_id {
                if !lock_account_for_membership_change(&mut tx, aid).await? {
                    return Err(DbError::protocol("missing account"));
                }
            }
        }
        if cur_status != "pending" {
            return Err(DbError::protocol("membership not pending"));
        }
        if account_verified.is_none() || pilot_verified.is_none() {
            return Err(DbError::protocol("email not verified"));
        }
        let updated = sqlx::query(
            "UPDATE club_memberships SET status = 'active' WHERE id = $1 AND status = 'pending'",
        )
        .bind(membership_id)
        .execute(&mut *tx)
        .await?;
        if updated.rows_affected() == 0 {
            return Err(DbError::protocol("membership not pending"));
        }
        sqlx::query(
            "UPDATE pilots SET status = 'approved', role = role, password_hash = '' WHERE id = $1",
        )
        .bind(&pilot_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        let _ = (club_id, now);
        Ok(())
    }

    pub async fn set_account_suspended(&self, account_id: &str, now: i64) -> Result<bool, DbError> {
        let r = sqlx::query(
            "UPDATE accounts SET suspended_at = $1 WHERE id = $2 AND suspended_at IS NULL",
        )
        .bind(now)
        .bind(account_id)
        .execute(&self.pool)
        .await?;
        if r.rows_affected() > 0 {
            sqlx::query("DELETE FROM account_sessions WHERE account_id = $1")
                .bind(account_id)
                .execute(&self.pool)
                .await?;
            sqlx::query(
                "DELETE FROM pilot_sessions WHERE pilot_id IN (SELECT id FROM pilots WHERE account_id = $1)",
            )
            .bind(account_id)
            .execute(&self.pool)
            .await?;
        }
        Ok(r.rows_affected() > 0)
    }

    pub async fn clear_account_suspended(&self, account_id: &str) -> Result<bool, DbError> {
        let r = sqlx::query(
            "UPDATE accounts SET suspended_at = NULL WHERE id = $1 AND suspended_at IS NOT NULL",
        )
        .bind(account_id)
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Permanently delete an account and all of its personal (club-less) data in one Postgres
    /// transaction.
    ///
    /// Security & retention semantics:
    /// - Re-authenticates the caller using the exact same rules as `set_account_password`:
    ///   - Accounts with a password require either a valid password OR a fresh magic-link session
    ///     (`<= 15 min`, `auth_method = 'magic'`); supplying a non-empty wrong password always
    ///     fails with `WrongPassword`.
    ///   - Passwordless accounts require a fresh session (`<= 15 min`).
    /// - Accounts that still hold ANY `club_memberships` row are rejected cleanly with
    ///   `HasMemberships(memberships)` (HTTP `409 {"error":"leave_clubs_first", ...}`), leaving
    ///   all club data and the account intact.
    /// - Never deletes club-owned records: any historical club `flights.owner_account_id` or
    ///   `pilots.account_id` (where `club_id IS NOT NULL`) is detached (`SET NULL`) so club flight
    ///   logs and fleet history stay intact.
    /// - Deletes in FK-safe child-first order: personal flights' `fixes`, `flight_devices`,
    ///   `flight_shares`, club-less `flights`, personal `checkins`, `checkin_handoff_tokens`,
    ///   `checkouts`, `device_pair_tokens`, personal `devices`, `admin_map_prefs`,
    ///   `access_requests`, `guest_sessions`, `webauthn_credentials`, `pilot_sessions`,
    ///   `magic_login_tokens`, `account_sessions`, personal `pilots`, and `accounts`.
    ///   Platform anti-abuse/audit tables (`login_attempts`, `magic_send_log`, `email_suppressions`,
    ///   `club_delete_tombstones` via `ON DELETE SET NULL`) are preserved.
    pub async fn delete_account(
        &self,
        account_id: &str,
        session_raw: &str,
        password: Option<&str>,
        now: i64,
    ) -> Result<DeletedAccountArtifacts, AccountDeleteError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AccountDeleteError::Db)?;
        match Self::delete_account_in_tx(&mut tx, account_id, session_raw, password, now).await {
            Ok(artifacts) => {
                tx.commit().await.map_err(|_| AccountDeleteError::Db)?;
                Ok(artifacts)
            }
            Err(err) => {
                let _ = tx.rollback().await;
                Err(err)
            }
        }
    }

    #[cfg_attr(test, allow(dead_code))]
    pub(crate) async fn delete_account_in_tx(
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        account_id: &str,
        session_raw: &str,
        password: Option<&str>,
        now: i64,
    ) -> Result<DeletedAccountArtifacts, AccountDeleteError> {
        if !lock_account_for_membership_change(tx, account_id)
            .await
            .map_err(|_| AccountDeleteError::Db)?
        {
            return Err(AccountDeleteError::NotFound);
        }

        let acct_row = sqlx::query(
            "SELECT email, password_hash, suspended_at FROM accounts WHERE id = $1 FOR UPDATE",
        )
        .bind(account_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| AccountDeleteError::Db)?;
        let Some(acct_row) = acct_row else {
            return Err(AccountDeleteError::NotFound);
        };
        let email: String = acct_row.try_get(0).map_err(|_| AccountDeleteError::Db)?;
        let existing_hash: Option<String> = acct_row.try_get(1).ok().flatten();
        let suspended_at: Option<i64> = acct_row.try_get(2).ok().flatten();
        if suspended_at.is_some() {
            return Err(AccountDeleteError::NotFound);
        }

        let session_db_id = digest_token(session_raw);
        let sess_row = sqlx::query(
            "SELECT created_at, auth_method
             FROM account_sessions
             WHERE id = $1 AND account_id = $2 AND expires_at > $3",
        )
        .bind(&session_db_id)
        .bind(account_id)
        .bind(now)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| AccountDeleteError::Db)?;
        let Some(sess_row) = sess_row else {
            return Err(AccountDeleteError::NotFound);
        };
        let sess_created: i64 = sess_row.try_get(0).unwrap_or(0);
        let sess_method: String = sess_row.try_get(1).unwrap_or_default();
        let session_fresh =
            sess_created > 0 && now.saturating_sub(sess_created) <= ACCOUNT_PASSWORD_RECENT_AUTH_MS;
        let magic_fresh = session_fresh && sess_method == ACCOUNT_SESSION_AUTH_MAGIC;

        let has_password = existing_hash.as_deref().is_some_and(|h| !h.is_empty());
        let password_ok = existing_hash
            .as_deref()
            .is_some_and(|hash| password.is_some_and(|p| auth::verify_password(p, hash)));
        if has_password {
            if password.is_some_and(|p| !p.is_empty()) && !password_ok {
                return Err(AccountDeleteError::WrongPassword);
            }
            if !password_ok && !magic_fresh {
                return if password.is_some() {
                    Err(AccountDeleteError::WrongPassword)
                } else {
                    Err(AccountDeleteError::AuthRequired)
                };
            }
        } else if !session_fresh {
            return Err(AccountDeleteError::AuthRequired);
        }

        // L-95: only active (active/approved) or pending memberships block account deletion;
        // removed/suspended/rejected/left rows do not block and are cleaned up below while
        // preserving club-owned pilot/flight history.
        let membership_rows = sqlx::query(
            "SELECT m.id, m.pilot_id, m.club_id, c.slug, c.name, m.role, m.status
             FROM club_memberships m
             JOIN pilots p ON p.id = m.pilot_id
             JOIN clubs c ON c.id = m.club_id
             WHERE p.account_id = $1
               AND m.status IN ('active', 'approved', 'pending')
             ORDER BY lower(c.name)",
        )
        .bind(account_id)
        .fetch_all(&mut **tx)
        .await
        .map_err(|_| AccountDeleteError::Db)?;
        if !membership_rows.is_empty() {
            let memberships = membership_rows
                .into_iter()
                .filter_map(|r| {
                    Some(MembershipRow {
                        id: r.try_get(0).ok()?,
                        pilot_id: r.try_get(1).ok()?,
                        club_id: r.try_get(2).ok()?,
                        club_slug: r.try_get(3).ok(),
                        club_name: r.try_get(4).ok()?,
                        role: r.try_get(5).ok()?,
                        status: r.try_get(6).ok()?,
                    })
                })
                .collect();
            return Err(AccountDeleteError::HasMemberships(memberships));
        }

        // Remove non-blocking historical membership rows (suspended/removed/rejected/left)
        // for this account before detaching its club pilot rows.
        sqlx::query(
            "DELETE FROM club_memberships
             WHERE pilot_id IN (SELECT id FROM pilots WHERE account_id = $1 AND club_id IS NOT NULL)
               AND status NOT IN ('active', 'approved', 'pending')",
        )
        .bind(account_id)
        .execute(&mut **tx)
        .await
        .map_err(|_| AccountDeleteError::Db)?;

        let personal_pilot_ids: Vec<String> =
            sqlx::query_scalar("SELECT id FROM pilots WHERE account_id = $1 AND club_id IS NULL")
                .bind(account_id)
                .fetch_all(&mut **tx)
                .await
                .map_err(|_| AccountDeleteError::Db)?;

        let personal_device_ids: Vec<String> = if personal_pilot_ids.is_empty() {
            Vec::new()
        } else {
            sqlx::query_scalar("SELECT id FROM devices WHERE pilot_id = ANY($1)")
                .bind(&personal_pilot_ids)
                .fetch_all(&mut **tx)
                .await
                .map_err(|_| AccountDeleteError::Db)?
        };

        let clubless_flight_ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM flights
             WHERE club_id IS NULL
               AND (owner_account_id = $1 OR pilot_id = ANY($2))",
        )
        .bind(account_id)
        .bind(&personal_pilot_ids)
        .fetch_all(&mut **tx)
        .await
        .map_err(|_| AccountDeleteError::Db)?;

        // Delete personal telemetry, flight-device links, shares, and club-less flights.
        sqlx::query("DELETE FROM fixes WHERE flight_id = ANY($1) OR device_id = ANY($2)")
            .bind(&clubless_flight_ids)
            .bind(&personal_device_ids)
            .execute(&mut **tx)
            .await
            .map_err(|_| AccountDeleteError::Db)?;

        sqlx::query("DELETE FROM flight_devices WHERE flight_id = ANY($1) OR device_id = ANY($2)")
            .bind(&clubless_flight_ids)
            .bind(&personal_device_ids)
            .execute(&mut **tx)
            .await
            .map_err(|_| AccountDeleteError::Db)?;

        sqlx::query("DELETE FROM flight_shares WHERE flight_id = ANY($1) OR created_by = ANY($2)")
            .bind(&clubless_flight_ids)
            .bind(&personal_pilot_ids)
            .execute(&mut **tx)
            .await
            .map_err(|_| AccountDeleteError::Db)?;

        sqlx::query("DELETE FROM flights WHERE id = ANY($1)")
            .bind(&clubless_flight_ids)
            .execute(&mut **tx)
            .await
            .map_err(|_| AccountDeleteError::Db)?;

        // Retain club-owned flights: detach owner_account_id without deleting club records.
        sqlx::query(
            "UPDATE flights SET owner_account_id = NULL WHERE owner_account_id = $1 AND club_id IS NOT NULL",
        )
        .bind(account_id)
        .execute(&mut **tx)
        .await
        .map_err(|_| AccountDeleteError::Db)?;

        // Personal pilot child rows (checkins, handoff tokens, checkouts, devices, prefs, auth).
        sqlx::query("DELETE FROM checkins WHERE pilot_id = ANY($1) OR device_id = ANY($2)")
            .bind(&personal_pilot_ids)
            .bind(&personal_device_ids)
            .execute(&mut **tx)
            .await
            .map_err(|_| AccountDeleteError::Db)?;

        sqlx::query("DELETE FROM checkin_handoff_tokens WHERE pilot_id = ANY($1)")
            .bind(&personal_pilot_ids)
            .execute(&mut **tx)
            .await
            .map_err(|_| AccountDeleteError::Db)?;

        sqlx::query("DELETE FROM checkouts WHERE pilot_id = ANY($1)")
            .bind(&personal_pilot_ids)
            .execute(&mut **tx)
            .await
            .map_err(|_| AccountDeleteError::Db)?;

        sqlx::query("DELETE FROM device_pair_tokens WHERE device_id = ANY($1)")
            .bind(&personal_device_ids)
            .execute(&mut **tx)
            .await
            .map_err(|_| AccountDeleteError::Db)?;

        sqlx::query("DELETE FROM devices WHERE id = ANY($1)")
            .bind(&personal_device_ids)
            .execute(&mut **tx)
            .await
            .map_err(|_| AccountDeleteError::Db)?;

        sqlx::query("DELETE FROM admin_map_prefs WHERE pilot_id = ANY($1)")
            .bind(&personal_pilot_ids)
            .execute(&mut **tx)
            .await
            .map_err(|_| AccountDeleteError::Db)?;

        sqlx::query(
            "UPDATE access_requests SET decided_by_pilot_id = NULL WHERE decided_by_pilot_id = ANY($1)",
        )
        .bind(&personal_pilot_ids)
        .execute(&mut **tx)
        .await
        .map_err(|_| AccountDeleteError::Db)?;

        sqlx::query("DELETE FROM access_requests WHERE pilot_id = ANY($1)")
            .bind(&personal_pilot_ids)
            .execute(&mut **tx)
            .await
            .map_err(|_| AccountDeleteError::Db)?;

        sqlx::query("UPDATE audit_log SET actor_pilot_id = NULL WHERE actor_pilot_id = ANY($1)")
            .bind(&personal_pilot_ids)
            .execute(&mut **tx)
            .await
            .map_err(|_| AccountDeleteError::Db)?;

        sqlx::query("DELETE FROM guest_sessions WHERE guest_pilot_id = ANY($1)")
            .bind(&personal_pilot_ids)
            .execute(&mut **tx)
            .await
            .map_err(|_| AccountDeleteError::Db)?;

        sqlx::query("DELETE FROM webauthn_credentials WHERE pilot_id = ANY($1)")
            .bind(&personal_pilot_ids)
            .execute(&mut **tx)
            .await
            .map_err(|_| AccountDeleteError::Db)?;

        // Revoke any pilot sessions for pilots still linked to this account before detaching them.
        sqlx::query(
            "DELETE FROM pilot_sessions WHERE pilot_id IN (SELECT id FROM pilots WHERE account_id = $1)",
        )
        .bind(account_id)
        .execute(&mut **tx)
        .await
        .map_err(|_| AccountDeleteError::Db)?;

        sqlx::query(
            "DELETE FROM magic_login_tokens
             WHERE account_id = $1 OR lower(email) = lower($2) OR pilot_id = ANY($3)",
        )
        .bind(account_id)
        .bind(&email)
        .bind(&personal_pilot_ids)
        .execute(&mut **tx)
        .await
        .map_err(|_| AccountDeleteError::Db)?;

        sqlx::query("DELETE FROM account_sessions WHERE account_id = $1")
            .bind(account_id)
            .execute(&mut **tx)
            .await
            .map_err(|_| AccountDeleteError::Db)?;

        // Detach any historical club pilot rows (never delete club-owned pilot history).
        sqlx::query(
            "UPDATE pilots SET account_id = NULL WHERE account_id = $1 AND club_id IS NOT NULL",
        )
        .bind(account_id)
        .execute(&mut **tx)
        .await
        .map_err(|_| AccountDeleteError::Db)?;

        sqlx::query("DELETE FROM pilots WHERE id = ANY($1)")
            .bind(&personal_pilot_ids)
            .execute(&mut **tx)
            .await
            .map_err(|_| AccountDeleteError::Db)?;

        sqlx::query("DELETE FROM accounts WHERE id = $1")
            .bind(account_id)
            .execute(&mut **tx)
            .await
            .map_err(|_| AccountDeleteError::Db)?;

        Ok(DeletedAccountArtifacts {
            personal_device_ids,
            clubless_flight_ids,
        })
    }

    /// Self-serve club departure (`DELETE /api/account/clubs/{slug}`).
    ///
    /// Lock order: advisory `account-delete:{account_id}` -> `accounts FOR SHARE` ->
    /// `clubs FOR UPDATE` -> `club_memberships FOR UPDATE`.
    /// - Returns `NotFound` identically for unknown slugs and clubs where the account has no
    ///   active/pending membership (no existence oracle).
    /// - Rejects the club's last active admin with `LastAdmin` (`409 {"error":"last_admin"}`).
    /// - Deletes the membership row, ends that club's `pilot_sessions` and clears
    ///   `account_sessions` pointers tied to that membership/pilot, marks the club pilot row
    ///   suspended/non-admin (preserving historical club flights), and records an `audit_log` row.
    pub async fn leave_club_by_slug(
        &self,
        account_id: &str,
        slug: &str,
        now: i64,
    ) -> Result<AccountLeaveOutcome, AccountLeaveError> {
        let slug = slug.trim();
        if slug.is_empty() {
            return Err(AccountLeaveError::NotFound);
        }
        let mut tx = self.pool.begin().await.map_err(|_| AccountLeaveError::Db)?;
        if !lock_account_for_membership_change(&mut tx, account_id)
            .await
            .map_err(|_| AccountLeaveError::Db)?
        {
            let _ = tx.rollback().await;
            return Err(AccountLeaveError::AccountGone);
        }
        let club_id: Option<String> =
            sqlx::query_scalar("SELECT id FROM clubs WHERE slug = $1 FOR UPDATE")
                .bind(slug)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|_| AccountLeaveError::Db)?;
        let Some(club_id) = club_id else {
            let _ = tx.rollback().await;
            return Err(AccountLeaveError::NotFound);
        };
        let row = sqlx::query(
            "SELECT m.id, m.pilot_id, m.role, m.status
             FROM club_memberships m
             JOIN pilots p ON p.id = m.pilot_id
             WHERE p.account_id = $1
               AND m.club_id = $2
               AND m.status IN ('active', 'approved', 'pending')
             LIMIT 1
             FOR UPDATE OF m",
        )
        .bind(account_id)
        .bind(&club_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AccountLeaveError::Db)?;
        let Some(row) = row else {
            let _ = tx.rollback().await;
            return Err(AccountLeaveError::NotFound);
        };
        let membership_id: String = row.try_get(0).map_err(|_| AccountLeaveError::Db)?;
        let pilot_id: String = row.try_get(1).map_err(|_| AccountLeaveError::Db)?;
        let current_role: String = row.try_get(2).map_err(|_| AccountLeaveError::Db)?;
        let current_status: String = row.try_get(3).map_err(|_| AccountLeaveError::Db)?;

        let admin_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*)::bigint FROM club_memberships
             WHERE club_id = $1 AND role = 'admin' AND status IN ('active', 'approved')",
        )
        .bind(&club_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| AccountLeaveError::Db)?;
        if Self::would_violate_last_admin(&current_role, &current_status, None, true, admin_count) {
            let _ = tx.rollback().await;
            return Err(AccountLeaveError::LastAdmin);
        }

        sqlx::query(
            "UPDATE account_sessions
             SET active_membership_id = NULL, compat_pilot_session = NULL
             WHERE account_id = $1 AND active_membership_id = $2",
        )
        .bind(account_id)
        .bind(&membership_id)
        .execute(&mut *tx)
        .await
        .map_err(|_| AccountLeaveError::Db)?;

        sqlx::query(
            "UPDATE account_sessions
             SET compat_pilot_session = NULL
             WHERE account_id = $1
               AND compat_pilot_session IN (SELECT id FROM pilot_sessions WHERE pilot_id = $2)",
        )
        .bind(account_id)
        .bind(&pilot_id)
        .execute(&mut *tx)
        .await
        .map_err(|_| AccountLeaveError::Db)?;

        sqlx::query("DELETE FROM pilot_sessions WHERE pilot_id = $1")
            .bind(&pilot_id)
            .execute(&mut *tx)
            .await
            .map_err(|_| AccountLeaveError::Db)?;

        sqlx::query("DELETE FROM club_memberships WHERE id = $1")
            .bind(&membership_id)
            .execute(&mut *tx)
            .await
            .map_err(|_| AccountLeaveError::Db)?;

        sqlx::query(
            "UPDATE pilots SET status = 'suspended', role = 'pilot' WHERE id = $1 AND club_id = $2",
        )
        .bind(&pilot_id)
        .bind(&club_id)
        .execute(&mut *tx)
        .await
        .map_err(|_| AccountLeaveError::Db)?;

        sqlx::query(
            "INSERT INTO audit_log (id, club_id, actor_pilot_id, action, entity_type, entity_id, detail, created_at)
             VALUES ($1, $2, $3, 'leave_club', 'membership', $4, $5, $6)",
        )
        .bind(new_id())
        .bind(&club_id)
        .bind(&pilot_id)
        .bind(&membership_id)
        .bind(&current_role)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|_| AccountLeaveError::Db)?;

        tx.commit().await.map_err(|_| AccountLeaveError::Db)?;
        Ok(AccountLeaveOutcome {
            club_id,
            pilot_id,
            membership_id,
        })
    }

    #[allow(dead_code)]
    pub async fn suspend_membership(&self, membership_id: &str) -> Result<bool, DbError> {
        let row = sqlx::query("SELECT pilot_id FROM club_memberships WHERE id = $1")
            .bind(membership_id)
            .fetch_optional(&self.pool)
            .await?;
        let Some(row) = row else {
            return Ok(false);
        };
        let pilot_id: String = row.try_get(0)?;
        let r = sqlx::query(
            "UPDATE club_memberships SET status = 'suspended' WHERE id = $1 AND status <> 'suspended'",
        )
        .bind(membership_id)
        .execute(&self.pool)
        .await?;
        if r.rows_affected() > 0 {
            let _ = sqlx::query(
                "UPDATE pilots SET status = 'suspended' WHERE id = $1 AND status = 'approved'",
            )
            .bind(&pilot_id)
            .execute(&self.pool)
            .await;
            let _ = self.revoke_pilot_live_sessions(&pilot_id).await;
        }
        Ok(r.rows_affected() > 0)
    }

    /// Idempotent: ensure Pablo-style account + CAS admin membership.
    pub async fn seed_account_cli(
        &self,
        email: &str,
        club_slug: &str,
        role: &str,
        dry_run: bool,
    ) -> Result<serde_json::Value, DbError> {
        let club_id: Option<String> = sqlx::query_scalar("SELECT id FROM clubs WHERE slug = $1")
            .bind(club_slug)
            .fetch_optional(&self.pool)
            .await?;
        let Some(club_id) = club_id else {
            return Ok(serde_json::json!({ "error": "club not found", "dryRun": dry_run }));
        };
        let existing_account = self.account_by_email(email).await;
        let account_exists = existing_account.is_some();
        let account_id = existing_account
            .as_ref()
            .map(|a| a.id.clone())
            .unwrap_or_else(new_id);
        let mut plan = serde_json::json!({
            "dryRun": dry_run,
            "email": email,
            "clubSlug": club_slug,
            "accountId": account_id,
            "actions": [],
        });
        if !account_exists {
            plan["actions"]
                .as_array_mut()
                .unwrap()
                .push(serde_json::json!("create account"));
        }
        let pilot: Option<String> = sqlx::query_scalar(
            "SELECT p.id FROM pilots p
             JOIN accounts a ON a.id = p.account_id
             WHERE lower(a.email) = lower($1) AND p.club_id = $2",
        )
        .bind(email)
        .bind(&club_id)
        .fetch_optional(&self.pool)
        .await?;
        let membership_role = if membership_role_is_admin(role) {
            "admin"
        } else {
            role
        };
        if pilot.is_none() {
            plan["actions"]
                .as_array_mut()
                .unwrap()
                .push(serde_json::json!("create pilot + membership"));
        } else {
            plan["actions"]
                .as_array_mut()
                .unwrap()
                .push(serde_json::json!("ensure active membership"));
        }
        if dry_run {
            return Ok(plan);
        }
        let now = now_ms();
        if !account_exists {
            sqlx::query(
                "INSERT INTO accounts (id, email, created_at, email_verified_at)
                 VALUES ($1, $2, $3, $3)",
            )
            .bind(&account_id)
            .bind(email.trim().to_ascii_lowercase())
            .bind(now)
            .execute(&self.pool)
            .await?;
        }
        let pilot_id = if let Some(pid) = pilot {
            pid
        } else {
            let pid = new_id();
            sqlx::query(
                "INSERT INTO pilots (id, club_id, account_id, name, email, license_no, status, role, password_hash, created_at)
                 VALUES ($1, $2, $3, $4, $5, '', 'approved', $6, '', $7)",
            )
            .bind(&pid)
            .bind(&club_id)
            .bind(&account_id)
            .bind("Admin")
            .bind(email.trim().to_ascii_lowercase())
            .bind(membership_role)
            .bind(now)
            .execute(&self.pool)
            .await?;
            let mid = new_id();
            sqlx::query(
                "INSERT INTO club_memberships (id, pilot_id, club_id, role, status, created_at)
                 VALUES ($1, $2, $3, $4, 'active', $5)
                 ON CONFLICT(pilot_id, club_id) DO UPDATE SET role = excluded.role, status = 'active'",
            )
            .bind(&mid)
            .bind(&pid)
            .bind(&club_id)
            .bind(membership_role)
            .bind(now)
            .execute(&self.pool)
            .await?;
            pid
        };
        sqlx::query(
            "UPDATE club_memberships SET status = 'active', role = $1
             WHERE pilot_id = $2 AND club_id = $3",
        )
        .bind(membership_role)
        .bind(&pilot_id)
        .bind(&club_id)
        .execute(&self.pool)
        .await?;
        sqlx::query("UPDATE pilots SET status = 'approved', role = $1 WHERE id = $2")
            .bind(membership_role)
            .bind(&pilot_id)
            .execute(&self.pool)
            .await?;
        plan["pilotId"] = serde_json::json!(pilot_id);
        plan["applied"] = serde_json::json!(true);
        Ok(plan)
    }
}

fn row_to_account(row: &sqlx::postgres::PgRow) -> AccountRow {
    AccountRow {
        id: row.try_get(0).unwrap_or_default(),
        email: row.try_get(1).unwrap_or_default(),
        email_verified_at: row.try_get(2).ok().flatten(),
        global_role: row.try_get(3).unwrap_or_default(),
        suspended_at: row.try_get(4).ok().flatten(),
        locale: row.try_get(5).ok().flatten(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::club::auth::hash_password;
    use serial_test::serial;

    #[serial]
    #[tokio::test]
    async fn migration_015_file_then_rerun_016_017() {
        let db = ClubDb::open_test().await.unwrap();
        let pilot_id = new_id();
        let club_id = db.default_club_id().await.unwrap();
        let now = now_ms();
        sqlx::query(
            "INSERT INTO pilots (id, club_id, name, email, license_no, status, role, password_hash, created_at)
             VALUES ($1, $2, 'P', 'mig-015@test', '', 'approved', 'pilot', '', $3)",
        )
        .bind(&pilot_id)
        .bind(&club_id)
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
        sqlx::query("DELETE FROM club_memberships")
            .execute(&db.pool)
            .await
            .unwrap();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("migrations/000015_backfill_club_memberships.sql");
        let sql = std::fs::read_to_string(&path).unwrap();
        sqlx::query(&sql).execute(&db.pool).await.unwrap();
        let n: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM club_memberships WHERE pilot_id = $1")
                .bind(&pilot_id)
                .fetch_one(&db.pool)
                .await
                .unwrap();
        assert_eq!(n, 1);
        crate::club::database::run_migrations(&db.pool)
            .await
            .expect("016/017 after 015");
        let locale_nullable: bool = sqlx::query_scalar(
            "SELECT is_nullable = 'YES' FROM information_schema.columns
             WHERE table_name = 'pilots' AND column_name = 'locale'",
        )
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert!(locale_nullable);
    }

    #[serial]
    #[tokio::test]
    async fn migrations_015_through_017_fresh_and_idempotent() {
        let db = ClubDb::open_test().await.unwrap();
        let memberships: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM club_memberships")
            .fetch_one(&db.pool)
            .await
            .unwrap();
        assert!(memberships >= 0);
        let accounts: bool = sqlx::query_scalar(
            "SELECT EXISTS(
                SELECT 1 FROM information_schema.columns
                WHERE table_name = 'accounts' AND column_name = 'locale'
            )",
        )
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert!(accounts);
        let pilot_locale_nullable: bool = sqlx::query_scalar(
            "SELECT is_nullable = 'YES' FROM information_schema.columns
             WHERE table_name = 'pilots' AND column_name = 'locale'",
        )
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert!(pilot_locale_nullable);
        crate::club::database::run_migrations(&db.pool)
            .await
            .expect("re-run migrations");
    }

    #[serial]
    #[tokio::test]
    async fn migration_accounts_idempotent_twice() {
        let db = ClubDb::open_test().await.unwrap();
        let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM accounts")
            .fetch_one(&db.pool)
            .await
            .unwrap();
        crate::club::database::run_migrations(&db.pool)
            .await
            .expect("re-run migrations");
        let after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM accounts")
            .fetch_one(&db.pool)
            .await
            .unwrap();
        assert_eq!(before, after);
    }

    #[serial]
    #[tokio::test]
    async fn same_email_two_clubs_one_account() {
        let db = ClubDb::open_test().await.unwrap();
        let club_a = db.default_club_id().await.unwrap();
        let club_b = {
            let cid = new_id();
            sqlx::query(
                "INSERT INTO clubs (id, name, slug, created_at, status, email_verified_at)
                 VALUES ($1, 'B Club', 'b-club', $2, 'live', $2)",
            )
            .bind(&cid)
            .bind(now_ms())
            .execute(&db.pool)
            .await
            .unwrap();
            cid
        };
        let email = "multi@test.local";
        let hash = hash_password("password12").unwrap();
        let now = now_ms();
        let aid = db.ensure_account_for_email(email, None, now).await.unwrap();
        sqlx::query("UPDATE accounts SET email_verified_at = $1 WHERE id = $2")
            .bind(now)
            .bind(&aid)
            .execute(&db.pool)
            .await
            .unwrap();
        let sess = db.create_account_session(&aid, None, now).await.unwrap();
        db.set_account_password(&aid, "password12", now, None, Some(&sess))
            .await
            .unwrap();
        for (club, name) in [(&club_a, "A"), (&club_b, "B")] {
            let pid = new_id();
            sqlx::query(
                "INSERT INTO pilots (id, club_id, account_id, name, email, license_no, status, role, password_hash, created_at)
                 VALUES ($1, $2, $3, $4, $5, '', 'approved', 'pilot', $6, $7)",
            )
            .bind(&pid)
            .bind(club)
            .bind(&aid)
            .bind(name)
            .bind(email)
            .bind(&hash)
            .bind(now)
            .execute(&db.pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO club_memberships (id, pilot_id, club_id, role, status, created_at)
                 VALUES ($1, $2, $3, 'pilot', 'active', $4) ON CONFLICT DO NOTHING",
            )
            .bind(new_id())
            .bind(&pid)
            .bind(club)
            .bind(now)
            .execute(&db.pool)
            .await
            .unwrap();
        }
        let accounts: i64 = sqlx::query_scalar(
            "SELECT COUNT(DISTINCT account_id) FROM pilots WHERE lower(email) = lower($1)",
        )
        .bind(email)
        .fetch_one(&db.pool)
        .await
        .unwrap();
        assert_eq!(accounts, 1);
        let mems = db.list_account_memberships(&aid).await;
        assert_eq!(mems.len(), 2);
    }

    #[serial]
    #[tokio::test]
    async fn magic_send_throttle_per_email() {
        let db = ClubDb::open_test().await.unwrap();
        let now = now_ms();
        let email = "throttle-magic@test";
        let ip = "203.0.113.77";
        for _ in 0..crate::club::db_auth_pg::MAGIC_SEND_MAX_PER_EMAIL {
            let _ = db.log_magic_send(email, ip, now).await;
        }
        assert!(!db.magic_send_allowed(email, ip, now).await);
    }

    #[serial]
    #[tokio::test]
    async fn ensure_account_idempotent_random_id() {
        let db = ClubDb::open_test().await.unwrap();
        let now = now_ms();
        let email = "rand-id@test";
        let id1 = db
            .ensure_account_for_email(email, Some("password12"), now)
            .await
            .unwrap();
        let id2 = db
            .ensure_account_for_email(email, Some("password12"), now)
            .await
            .unwrap();
        assert_eq!(id1, id2);
        assert_ne!(id1, email);
        assert_eq!(id1.len(), 32);
    }

    #[serial]
    #[tokio::test]
    async fn seed_account_cli_idempotent() {
        let db = ClubDb::open_test().await.unwrap();
        let club_slug = std::env::var("FLIGHT_CLUB_SLUG").unwrap_or_else(|_| "default".to_string());
        let dry = db
            .seed_account_cli("pablo@test", &club_slug, "admin", true)
            .await
            .unwrap();
        assert_eq!(dry["dryRun"], true);
        let apply = db
            .seed_account_cli("pablo@test", &club_slug, "admin", false)
            .await
            .unwrap();
        assert_eq!(apply["applied"], true);
        let again = db
            .seed_account_cli("pablo@test", &club_slug, "admin", false)
            .await
            .unwrap();
        assert!(again.get("applied").is_some());
    }
}
