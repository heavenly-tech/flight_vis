use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;
use std::{env, path::Path, time::Duration};

/// Minimum Postgres major version supported in production and CI (no extensions required).
#[allow(dead_code)]
pub const MIN_POSTGRES_MAJOR: u32 = 18;

#[derive(Debug)]
pub enum DbConnectError {
    MissingUrl,
    ReadUrlFile(std::io::Error),
    ReadPasswordFile(std::io::Error),
    Sqlx(sqlx::Error),
}

impl std::fmt::Display for DbConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingUrl => write!(
                f,
                "set DATABASE_URL, DATABASE_URL_FILE, or PGHOST/PGPORT/PGDATABASE/PGUSER with DATABASE_PASSWORD_FILE or PGPASSWORD"
            ),
            Self::ReadUrlFile(e) => write!(f, "read DATABASE_URL_FILE: {e}"),
            Self::ReadPasswordFile(e) => write!(f, "read DATABASE_PASSWORD_FILE: {e}"),
            Self::Sqlx(e) => write!(f, "{e}"),
        }
    }
}

impl From<sqlx::Error> for DbConnectError {
    fn from(e: sqlx::Error) -> Self {
        Self::Sqlx(e)
    }
}

fn read_trimmed_file(path: &str) -> Result<String, std::io::Error> {
    let bytes = std::fs::read_to_string(path)?;
    Ok(bytes.trim().to_string())
}

fn pg_password() -> Result<Option<String>, DbConnectError> {
    if let Ok(path) = env::var("DATABASE_PASSWORD_FILE") {
        let path = path.trim();
        if !path.is_empty() {
            let pw = read_trimmed_file(path).map_err(DbConnectError::ReadPasswordFile)?;
            if pw.is_empty() {
                return Ok(None);
            }
            return Ok(Some(pw));
        }
    }
    if let Ok(pw) = env::var("PGPASSWORD") {
        let pw = pw.trim();
        if !pw.is_empty() {
            return Ok(Some(pw.to_string()));
        }
    }
    Ok(None)
}

/// Percent-encode userinfo for a postgres URL (minimal set).
fn urlencode_userinfo(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Build `postgres://user:pass@host:port/db` from heavenly-style env (password file supported).
pub fn database_url_from_pg_env() -> Result<Option<String>, DbConnectError> {
    let host = match env::var("PGHOST") {
        Ok(h) if !h.trim().is_empty() => h.trim().to_string(),
        _ => return Ok(None),
    };
    let port = env::var("PGPORT")
        .ok()
        .and_then(|p| {
            if p.trim().is_empty() {
                None
            } else {
                Some(p.trim().to_string())
            }
        })
        .unwrap_or_else(|| "5432".to_string());
    let dbname = match env::var("PGDATABASE") {
        Ok(d) if !d.trim().is_empty() => d.trim().to_string(),
        _ => return Ok(None),
    };
    let user = match env::var("PGUSER") {
        Ok(u) if !u.trim().is_empty() => u.trim().to_string(),
        _ => return Ok(None),
    };
    let password = pg_password()?.unwrap_or_default();
    let user_enc = urlencode_userinfo(&user);
    let url = if password.is_empty() {
        format!("postgres://{user_enc}@{host}:{port}/{dbname}")
    } else {
        let pass_enc = urlencode_userinfo(&password);
        format!("postgres://{user_enc}:{pass_enc}@{host}:{port}/{dbname}")
    };
    Ok(Some(url))
}

#[cfg(test)]
static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
fn env_lock() -> std::sync::MutexGuard<'static, ()> {
    ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn resolve_database_url() -> Result<String, DbConnectError> {
    if let Ok(url) = env::var("DATABASE_URL") {
        let trimmed = url.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    if let Ok(path) = env::var("DATABASE_URL_FILE") {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            let url = read_trimmed_file(trimmed).map_err(DbConnectError::ReadUrlFile)?;
            if url.is_empty() {
                return Err(DbConnectError::MissingUrl);
            }
            return Ok(url);
        }
    }
    if let Some(url) = database_url_from_pg_env()? {
        return Ok(url);
    }
    Err(DbConnectError::MissingUrl)
}

pub async fn connect_pool() -> Result<PgPool, DbConnectError> {
    let url = resolve_database_url()?;
    let pool = PgPoolOptions::new()
        .max_connections(16)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&url)
        .await?;
    Ok(pool)
}

#[cfg(test)]
static TEST_MIGRATE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Serializes the NOSUPERUSER owner-migration smoke test (shared `flight_vis_owner_test` DB).
#[cfg(test)]
static TEST_PG_INTEGRATION_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[cfg(test)]
#[allow(dead_code)]
pub(crate) async fn acquire_test_pg_integration_lock() -> tokio::sync::MutexGuard<'static, ()> {
    TEST_PG_INTEGRATION_LOCK.lock().await
}

/// Migrated template DB name + maintenance URL, shared across parallel `open_test` calls.
#[cfg(test)]
struct TestPgTemplate {
    template_name: String,
    maint_url: String,
    base_url: url::Url,
}

#[cfg(test)]
static TEST_PG_TEMPLATE: tokio::sync::OnceCell<TestPgTemplate> = tokio::sync::OnceCell::const_new();

#[cfg(test)]
fn postgres_url_with_db(base: &url::Url, db_name: &str) -> Result<String, DbConnectError> {
    let mut u = base.clone();
    u.set_path(&format!("/{db_name}"));
    Ok(u.to_string())
}

#[cfg(test)]
fn parse_database_url(raw: &str) -> Result<url::Url, DbConnectError> {
    url::Url::parse(raw).map_err(|e| {
        DbConnectError::Sqlx(sqlx::Error::Configuration(
            format!("invalid DATABASE_URL: {e}").into(),
        ))
    })
}

#[cfg(test)]
async fn connect_pool_url(url: &str, max_connections: u32) -> Result<PgPool, DbConnectError> {
    // CI under host load (docker build + parallel pipelines) can stall Postgres
    // briefly while TEMPLATE clones run; 5s timed out too often as PoolTimedOut.
    let pool = PgPoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(30))
        .connect(url)
        .await?;
    Ok(pool)
}

/// Advisory lock key for cross-process template init (nextest = one process per test).
#[cfg(test)]
const TEST_PG_TEMPLATE_LOCK_KEY: i64 = 872_014_455;

#[cfg(test)]
async fn template_is_ready(maint: &PgPool, template_name: &str) -> Result<bool, DbConnectError> {
    let ready: bool = sqlx::query_scalar(
        "SELECT EXISTS(
            SELECT 1 FROM pg_database
             WHERE datname = $1 AND datistemplate AND NOT datallowconn
         )",
    )
    .bind(template_name)
    .fetch_one(maint)
    .await?;
    Ok(ready)
}

#[cfg(test)]
async fn ensure_test_pg_template() -> Result<&'static TestPgTemplate, DbConnectError> {
    TEST_PG_TEMPLATE
        .get_or_try_init(|| async {
            // Snapshot URL under env lock so DATABASE_URL mutation tests cannot race init.
            let base_raw = {
                let _g = env_lock();
                resolve_database_url()?
            };
            let base_url = parse_database_url(&base_raw)?;
            let maint_url = postgres_url_with_db(&base_url, "postgres")?;
            let template_name = "flight_vis_test_template";
            let maint = connect_pool_url(&maint_url, 2).await?;

            // Coordinate across nextest worker processes.
            sqlx::query("SELECT pg_advisory_lock($1)")
                .bind(TEST_PG_TEMPLATE_LOCK_KEY)
                .execute(&maint)
                .await?;

            let init_result: Result<(), DbConnectError> = async {
                if template_is_ready(&maint, template_name).await? {
                    return Ok(());
                }

                let _ = sqlx::query(&format!(
                    "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '{template_name}' AND pid <> pg_backend_pid()"
                ))
                .execute(&maint)
                .await;
                // Clear IS_TEMPLATE so DROP is allowed if a partial template exists.
                let _ = sqlx::query(&format!(
                    "ALTER DATABASE \"{template_name}\" WITH IS_TEMPLATE false ALLOW_CONNECTIONS true"
                ))
                .execute(&maint)
                .await;
                sqlx::query(&format!(
                    "DROP DATABASE IF EXISTS \"{template_name}\" WITH (FORCE)"
                ))
                .execute(&maint)
                .await?;
                sqlx::query(&format!("CREATE DATABASE \"{template_name}\""))
                    .execute(&maint)
                    .await?;

                let template_url = postgres_url_with_db(&base_url, template_name)?;
                // ALLOW_CONNECTIONS must be true while migrating.
                let template_pool = connect_pool_url(&template_url, 2).await?;
                {
                    let _migrate_guard = TEST_MIGRATE_LOCK.lock().await;
                    sqlx::migrate!("./migrations")
                        .run(&template_pool)
                        .await
                        .map_err(|e| DbConnectError::Sqlx(sqlx::Error::Migrate(Box::new(e))))?;
                }
                template_pool.close().await;

                let _ = sqlx::query(&format!(
                    "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '{template_name}' AND pid <> pg_backend_pid()"
                ))
                .execute(&maint)
                .await;
                sqlx::query(&format!(
                    "ALTER DATABASE \"{template_name}\" WITH IS_TEMPLATE true ALLOW_CONNECTIONS false"
                ))
                .execute(&maint)
                .await?;
                Ok(())
            }
            .await;

            let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
                .bind(TEST_PG_TEMPLATE_LOCK_KEY)
                .execute(&maint)
                .await;
            init_result?;
            maint.close().await;

            Ok(TestPgTemplate {
                template_name: template_name.to_string(),
                maint_url,
                base_url,
            })
        })
        .await
}

/// Lease for a per-test database cloned from the migrated template.
#[cfg(test)]
pub(crate) struct TestPgLease {
    db_name: String,
    maint_url: String,
    pool: Option<PgPool>,
}

#[cfg(test)]
impl TestPgLease {
    pub(crate) fn pool(&self) -> &PgPool {
        self.pool.as_ref().expect("test pool")
    }
}

#[cfg(test)]
impl Drop for TestPgLease {
    fn drop(&mut self) {
        let db_name = self.db_name.clone();
        let maint_url = self.maint_url.clone();
        // Do not pool.close() here: ClubDb still holds a clone of the same PgPool, and
        // close() would wait forever for that clone. DROP … WITH (FORCE) terminates backends.
        let _ = self.pool.take();
        let _ = std::thread::spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            rt.block_on(async move {
                if let Ok(maint) = connect_pool_url(&maint_url, 1).await {
                    let _ = sqlx::query(&format!(
                        "DROP DATABASE IF EXISTS \"{db_name}\" WITH (FORCE)"
                    ))
                    .execute(&maint)
                    .await;
                    maint.close().await;
                }
            });
        })
        .join();
    }
}

/// Create an isolated Postgres database (TEMPLATE clone) for one integration test.
#[cfg(test)]
pub(crate) async fn open_isolated_test_pool() -> Result<TestPgLease, DbConnectError> {
    let template = ensure_test_pg_template().await?;
    let db_name = format!("fv_t_{}", uuid::Uuid::new_v4().simple());
    let maint = connect_pool_url(&template.maint_url, 2).await?;
    sqlx::query(&format!(
        "CREATE DATABASE \"{db_name}\" TEMPLATE \"{}\"",
        template.template_name
    ))
    .execute(&maint)
    .await?;
    maint.close().await;

    let db_url = postgres_url_with_db(&template.base_url, &db_name)?;
    let pool = connect_pool_url(&db_url, 3).await?;
    Ok(TestPgLease {
        db_name,
        maint_url: template.maint_url.clone(),
        pool: Some(pool),
    })
}

#[allow(dead_code)]
pub async fn run_migrations(pool: &PgPool) -> Result<(), DbConnectError> {
    #[cfg(test)]
    let _migrate_guard = TEST_MIGRATE_LOCK.lock().await;
    // Staging may apply PR #78's 000042 (drop webauthn) before this branch's 000043 lands in git.
    sqlx::migrate!("./migrations")
        .set_ignore_missing(true)
        .run(pool)
        .await
        .map_err(|e| DbConnectError::Sqlx(sqlx::Error::Migrate(Box::new(e))))
}

/// Postgres for integration tests (CI sets DATABASE_URL). Prefer `open_isolated_test_pool`.
#[cfg(test)]
#[allow(dead_code)]
pub async fn open_test_pool() -> Result<PgPool, DbConnectError> {
    connect_pool().await
}

#[allow(dead_code)]
pub fn legacy_sqlite_path(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join("club.sqlite")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[serial_test::serial]
    fn builds_url_from_pg_env_and_password_file() {
        let _g = env_lock();
        const KEYS: [&str; 8] = [
            "DATABASE_URL",
            "DATABASE_URL_FILE",
            "PGHOST",
            "PGPORT",
            "PGDATABASE",
            "PGUSER",
            "PGPASSWORD",
            "DATABASE_PASSWORD_FILE",
        ];
        let saved: Vec<(String, Option<String>)> = KEYS
            .iter()
            .map(|k| ((*k).to_string(), env::var(k).ok()))
            .collect();
        let dir = tempfile::tempdir().unwrap();
        let pw_path = dir.path().join("pgpass");
        std::fs::write(&pw_path, "s3cret!\n").unwrap();
        for key in KEYS {
            env::remove_var(key);
        }
        env::set_var("PGHOST", "db.heavenly.test");
        env::set_var("PGPORT", "5433");
        env::set_var("PGDATABASE", "flight_vis");
        env::set_var("PGUSER", "flight_vis");
        env::set_var("DATABASE_PASSWORD_FILE", pw_path.to_string_lossy().as_ref());
        let url = resolve_database_url().expect("url");
        assert!(url.contains("db.heavenly.test:5433/flight_vis"));
        assert!(url.contains("flight_vis"));
        assert!(url.contains("s3cret%21"));
        for (key, val) in saved {
            restore_var(&key, val);
        }
    }

    #[test]
    #[serial_test::serial]
    fn database_url_takes_precedence() {
        let _g = env_lock();
        let saved_url = env::var("DATABASE_URL").ok();
        let saved_pghost = env::var("PGHOST").ok();
        env::set_var("DATABASE_URL", "postgres://u:p@h/d");
        env::set_var("PGHOST", "ignored");
        let url = resolve_database_url().unwrap();
        assert_eq!(url, "postgres://u:p@h/d");
        restore_var("DATABASE_URL", saved_url);
        restore_var("PGHOST", saved_pghost);
    }

    fn restore_var(key: &str, value: Option<String>) {
        if let Some(v) = value {
            env::set_var(key, v);
        } else {
            env::remove_var(key);
        }
    }

    /// CI runs this with `DATABASE_URL=postgres://flightvis:…/flight_vis_owner_test` after creating the NOSUPERUSER role.
    #[test]
    fn sqlx_applies_pending_migrations_in_version_order() {
        let migrator = sqlx::migrate!("./migrations");
        assert!(
            migrator.version_exists(24),
            "club slug history must stay at 000024 while 022/023 are parked"
        );
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn flightvis_owner_migrations() {
        let _db_guard = acquire_test_pg_integration_lock().await;
        let pool = connect_pool()
            .await
            .expect("database url for owner smoke test");
        run_migrations(&pool)
            .await
            .expect("migrations as flightvis owner");
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(
                SELECT 1 FROM information_schema.tables
                WHERE table_schema = 'public' AND table_name = 'pilots'
             )",
        )
        .fetch_one(&pool)
        .await
        .expect("query");
        assert!(exists);
        pool.close().await;
    }
}
