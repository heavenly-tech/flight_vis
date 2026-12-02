//! Browser-only magic-link confirm + redeem (`/auth/web/*`). Avoids Android App Link path prefixes.

use crate::club::{
    auth::{self, set_session_cookie},
    db::{now_ms, MagicConsumeError},
    routes::{club_db, is_secure},
};
use crate::html_csp::{HTML_STRICT_CSP, SENSITIVE_REFERRER_POLICY};
use crate::{AppState, ClientIp, MAGIC_REDEEM_MAX_ATTEMPTS};
use axum::{
    extract::{Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::get,
    Form, Router,
};
use hmac::{Hmac, Mac};
use serde::Deserialize;
use serde_json::json;
use sha2::Sha256;
use std::sync::OnceLock;

pub const MAGIC_WEB_SESSION_COOKIE: &str = "__Host-fv_magic_web";
const MAGIC_WEB_CSRF_SALT: &[u8] = b"flight-vis-magic-web-csrf-v1";
pub const MIN_MAGIC_WEB_SECRET_LEN: usize = 32;

struct MagicWebRuntime {
    browser_enabled: bool,
    hmac_key: Vec<u8>,
}

static MAGIC_WEB_RUNTIME: OnceLock<MagicWebRuntime> = OnceLock::new();

fn production_mail_configured() -> bool {
    std::env::var("SMTP_HOST").is_ok_and(|s| !s.trim().is_empty())
}

fn secret_valid(secret: &str) -> bool {
    secret.trim().len() >= MIN_MAGIC_WEB_SECRET_LEN
}

/// Startup decision for tests and `init_magic_web_startup` (browser enabled when secret is valid).
pub(crate) fn magic_web_startup_plan(secret: &str, production_mail: bool) -> Result<bool, String> {
    let valid = secret_valid(secret);
    if production_mail && !valid {
        return Err(format!(
            "FLIGHT_MAGIC_WEB_SECRET must be set to at least {MIN_MAGIC_WEB_SECRET_LEN} bytes when SMTP_HOST is configured"
        ));
    }
    Ok(valid)
}

/// Call once from `main` before serving. Fails closed in production mail config.
pub fn init_magic_web_startup() -> Result<(), String> {
    let raw = std::env::var("FLIGHT_MAGIC_WEB_SECRET").unwrap_or_default();
    let production = production_mail_configured();
    let browser_enabled = magic_web_startup_plan(&raw, production)?;
    let hmac_key = if browser_enabled {
        use sha2::Digest;
        let mut hasher = Sha256::new();
        hasher.update(MAGIC_WEB_CSRF_SALT);
        hasher.update(raw.trim().as_bytes());
        hasher.finalize().to_vec()
    } else {
        eprintln!(
            "error: FLIGHT_MAGIC_WEB_SECRET is unset, empty, or shorter than {MIN_MAGIC_WEB_SECRET_LEN} bytes; \
             browser magic (/auth/web/*) disabled — emails use app magic links only"
        );
        Vec::new()
    };
    MAGIC_WEB_RUNTIME
        .set(MagicWebRuntime {
            browser_enabled,
            hmac_key,
        })
        .map_err(|_| "magic web startup already initialized".to_string())
}

pub fn magic_web_browser_enabled() -> bool {
    MAGIC_WEB_RUNTIME
        .get()
        .map(|r| r.browser_enabled)
        .unwrap_or(false)
}

/// Integration tests that exercise `/auth/web/*` must call this before building the router.
#[cfg(test)]
pub fn ensure_test_magic_web_secret() {
    if MAGIC_WEB_RUNTIME.get().is_some() {
        return;
    }
    if secret_valid(&std::env::var("FLIGHT_MAGIC_WEB_SECRET").unwrap_or_default()) {
        let _ = init_magic_web_startup();
        return;
    }
    std::env::set_var(
        "FLIGHT_MAGIC_WEB_SECRET",
        "local-test-magic-web-secret-32ch!",
    );
    let _ = init_magic_web_startup();
}

pub(crate) const ACCOUNT_WEB_MAGIC_PATH: &str = "/auth/web/magic";
pub(crate) const CLUB_WEB_MAGIC_PATH: &str = "/auth/web/club-magic";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            ACCOUNT_WEB_MAGIC_PATH,
            get(get_account_web_magic).post(post_account_web_magic),
        )
        .route(
            CLUB_WEB_MAGIC_PATH,
            get(get_club_web_magic).post(post_club_web_magic),
        )
}

#[derive(Clone, Copy)]
enum MagicWebKind {
    Account,
    Club,
}

#[derive(Debug)]
pub(crate) struct MagicTokenView {
    pub email: String,
    #[allow(dead_code)]
    pub purpose: String,
    pub invalid: bool,
    pub expired: bool,
    pub used: bool,
    pub app_bound: bool,
}

fn magic_web_hmac_key() -> Vec<u8> {
    MAGIC_WEB_RUNTIME
        .get()
        .map(|r| r.hmac_key.clone())
        .unwrap_or_default()
}

pub(crate) fn mint_magic_web_csrf(session: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(&magic_web_hmac_key()).expect("hmac key");
    mac.update(session.as_bytes());
    hex_bytes(&mac.finalize().into_bytes())
}

fn hex_bytes(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn verify_magic_web_csrf(session: &str, csrf: &str) -> bool {
    if session.is_empty() || csrf.is_empty() || session.len() < 16 {
        return false;
    }
    let expected = mint_magic_web_csrf(session);
    expected.len() == csrf.len()
        && subtle::ConstantTimeEq::ct_eq(expected.as_bytes(), csrf.as_bytes()).into()
}

fn set_magic_web_session_cookie(session: &str, secure: bool) -> String {
    let secure_flag = if secure { "; Secure" } else { "" };
    format!(
        "{MAGIC_WEB_SESSION_COOKIE}={session}; Path=/; HttpOnly; SameSite=Lax{secure_flag}; Max-Age=900"
    )
}

fn clear_magic_web_session_cookie(secure: bool) -> String {
    let secure_flag = if secure { "; Secure" } else { "" };
    format!("{MAGIC_WEB_SESSION_COOKIE}=; Path=/; HttpOnly; SameSite=Lax{secure_flag}; Max-Age=0")
}

fn parse_magic_web_session(headers: &HeaderMap) -> Option<String> {
    let header = headers.get(header::COOKIE).and_then(|v| v.to_str().ok())?;
    for part in header.split(';') {
        let part = part.trim();
        let mut kv = part.splitn(2, '=');
        let (Some(name), Some(value)) = (kv.next(), kv.next()) else {
            continue;
        };
        if name == MAGIC_WEB_SESSION_COOKIE {
            let value = value.trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn html_escape(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn attach_headers(mut res: Response, csp: &str) -> Response {
    res.headers_mut()
        .insert(header::CONTENT_SECURITY_POLICY, csp.parse().expect("csp"));
    res.headers_mut().insert(
        header::REFERRER_POLICY,
        SENSITIVE_REFERRER_POLICY.parse().expect("referrer"),
    );
    res.headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().expect("cache"));
    res.headers_mut().insert(
        header::HeaderName::from_static("x-content-type-options"),
        "nosniff".parse().expect("nosniff"),
    );
    res
}

const LOGIN_REQUEST_BUTTON: &str =
    r#"<p><a class="primary" href="/login">Pedir un enlace nuevo</a></p>"#;

const PAGE_STYLE: &str = r#"body{font-family:system-ui,sans-serif;max-width:32rem;margin:2rem auto;padding:0 1rem;}
a.primary{display:inline-block;padding:.6rem 1rem;background:#ecebff;color:#15132a;text-decoration:none;border-radius:8px;font-weight:600;}"#;

fn page_app_bound() -> String {
    format!(
        r#"<!DOCTYPE html><html lang="es-CL"><head><meta charset="utf-8"><title>Enlace para la app</title>
<style>{PAGE_STYLE}</style></head>
<body><h1>Este enlace es para la app</h1>
<p>Este enlace es para la app en el dispositivo donde lo pediste. Ábrelo ahí, o pide un enlace nuevo desde flight.heavenly.cl.</p>
{LOGIN_REQUEST_BUTTON}</body></html>"#
    )
}

fn page_temporarily_unavailable() -> String {
    format!(
        r#"<!DOCTYPE html><html lang="es-CL"><head><meta charset="utf-8"><title>No disponible</title>
<style>{PAGE_STYLE}</style></head>
<body><h1>Temporalmente no disponible</h1>
<p>El acceso por navegador no está disponible en este momento. Abre el enlace desde la app de flight.heavenly.cl o pide un enlace nuevo.</p>
{LOGIN_REQUEST_BUTTON}</body></html>"#
    )
}

fn page_invalid_magic() -> String {
    format!(
        r#"<!DOCTYPE html><html lang="es-CL"><head><meta charset="utf-8"><title>Enlace no válido</title>
<style>{PAGE_STYLE}</style></head>
<body><h1>Enlace no válido</h1>
<p>Este enlace no es válido, ya venció o ya se usó.</p>
{LOGIN_REQUEST_BUTTON}</body></html>"#
    )
}

fn page_confirm_account(
    email: &str,
    other_session_email: Option<&str>,
    token: &str,
    csrf: &str,
    next: &str,
) -> String {
    let email_e = html_escape(email);
    let token_e = html_escape(token);
    let csrf_e = html_escape(csrf);
    let next_e = html_escape(next);
    let warn = other_session_email
        .filter(|other| !other.eq_ignore_ascii_case(email))
        .map(|other| {
            format!(
                r#"<p class="warn"><strong>Ya tienes una sesión abierta como {}.</strong> Si continúas, cambiarás a {}.</p>"#,
                html_escape(other),
                email_e
            )
        })
        .unwrap_or_default();
    format!(
        r#"<!DOCTYPE html><html lang="es-CL"><head><meta charset="utf-8"><title>Iniciar sesión</title>
<style>body{{font-family:system-ui,sans-serif;max-width:32rem;margin:2rem auto;padding:0 1rem;color:#15132a;}}
.warn{{background:#fff4f4;border:1px solid #7f1d1d;padding:.75rem;border-radius:8px;}}
button{{margin-top:1rem;width:100%;padding:.7rem;background:#ecebff;color:#15132a;border:0;border-radius:8px;font-weight:650;cursor:pointer;}}</style></head>
<body><h1>Iniciar sesión en este dispositivo</h1>
<p>Vas a entrar como <strong>{email_e}</strong>. El enlace no inicia sesión hasta que pulses el botón.</p>
{warn}
<form id="confirm" method="post" action="{ACCOUNT_WEB_MAGIC_PATH}">
<input type="hidden" name="token" value="{token_e}">
<input type="hidden" name="csrf" value="{csrf_e}">
<input type="hidden" name="next" value="{next_e}">
<button type="submit">Iniciar sesión</button>
</form>
</body></html>"#
    )
}

fn page_confirm_club(email: &str, token: &str, csrf: &str) -> String {
    let email_e = html_escape(email);
    let token_e = html_escape(token);
    let csrf_e = html_escape(csrf);
    format!(
        r#"<!DOCTYPE html><html lang="es-CL"><head><meta charset="utf-8"><title>Iniciar sesión</title>
<style>body{{font-family:system-ui,sans-serif;max-width:32rem;margin:2rem auto;padding:0 1rem;color:#15132a;}}
button{{margin-top:1rem;width:100%;padding:.7rem;background:#ecebff;color:#15132a;border:0;border-radius:8px;font-weight:650;cursor:pointer;}}</style></head>
<body><h1>Iniciar sesión en este dispositivo</h1>
<p>Vas a entrar como <strong>{email_e}</strong>. El enlace no inicia sesión hasta que pulses el botón.</p>
<form id="confirm" method="post" action="{CLUB_WEB_MAGIC_PATH}">
<input type="hidden" name="token" value="{token_e}">
<input type="hidden" name="csrf" value="{csrf_e}">
<button type="submit">Iniciar sesión</button>
</form>
</body></html>"#
    )
}

fn new_presession() -> String {
    auth::new_session_id()
}

const PRESESSION_STASH_TTL_MS: i64 = 900_000;
const PRESESSION_STASH_CAP: usize = 1024;

struct PresessionStash {
    token: String,
    next: String,
    expires_ms: i64,
}

fn presession_stashes(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, PresessionStash>> {
    static STASHES: OnceLock<std::sync::Mutex<std::collections::HashMap<String, PresessionStash>>> =
        OnceLock::new();
    STASHES.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn remember_presession(id: &str, token: &str, next: &str, now: i64) {
    let mut map = presession_stashes()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    map.retain(|_, stash| stash.expires_ms > now);
    if map.len() >= PRESESSION_STASH_CAP {
        if let Some(oldest) = map.keys().next().cloned() {
            map.remove(&oldest);
        }
    }
    map.insert(
        id.to_string(),
        PresessionStash {
            token: token.to_string(),
            next: next.to_string(),
            expires_ms: now + PRESESSION_STASH_TTL_MS,
        },
    );
}

fn lookup_presession(id: &str, now: i64) -> Option<(String, String)> {
    let mut map = presession_stashes()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let expired = map.get(id).is_some_and(|stash| stash.expires_ms <= now);
    if expired {
        map.remove(id);
        return None;
    }
    map.get(id)
        .map(|stash| (stash.token.clone(), stash.next.clone()))
}

fn forget_presession(id: &str) {
    presession_stashes()
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .remove(id);
}

fn view_can_confirm(view: &MagicTokenView) -> bool {
    !view.app_bound && !view.invalid && !view.used && !view.expired
}

fn redirect_off_token_query(kind: MagicWebKind, cookie: Option<String>) -> Response {
    let loc = match kind {
        MagicWebKind::Account => ACCOUNT_WEB_MAGIC_PATH,
        MagicWebKind::Club => CLUB_WEB_MAGIC_PATH,
    };
    let mut res = (StatusCode::FOUND, [(header::LOCATION, loc)]).into_response();
    if let Some(cookie) = cookie {
        res.headers_mut()
            .append(header::SET_COOKIE, cookie.parse().unwrap());
    }
    attach_headers(res, HTML_STRICT_CSP)
}

async fn peek_account_token(db: &crate::club::db::ClubDb, token: &str, now: i64) -> MagicTokenView {
    db.peek_account_magic_web(token, now).await
}

async fn peek_club_token(db: &crate::club::db::ClubDb, token: &str, now: i64) -> MagicTokenView {
    db.peek_club_magic_web(token, now).await
}

async fn current_account_email(
    db: &crate::club::db::ClubDb,
    headers: &HeaderMap,
    now: i64,
) -> Option<String> {
    let sess = auth::parse_account_session_cookie(headers)?;
    db.account_from_session(&sess, now)
        .await
        .map(|(a, _)| a.email)
}

async fn magic_web_get(
    state: AppState,
    headers: HeaderMap,
    token: String,
    next: Option<String>,
    kind: MagicWebKind,
) -> Response {
    let token = token.trim().to_string();
    if !token.is_empty() {
        return stash_token_and_redirect(state, &headers, token, next, kind).await;
    }
    render_presession_page(state, &headers, kind).await
}

/// GET with `?token=` stashes the bearer token in the presession and redirects
/// to the same path with no query, so the address bar and history do not keep it.
async fn stash_token_and_redirect(
    state: AppState,
    headers: &HeaderMap,
    token: String,
    next: Option<String>,
    kind: MagicWebKind,
) -> Response {
    let secure = is_secure(headers);
    let prior = parse_magic_web_session(headers);
    let drop_prior = |prior: &Option<String>| {
        if let Some(old) = prior {
            forget_presession(old);
        }
        prior
            .as_ref()
            .map(|_| clear_magic_web_session_cookie(secure))
    };
    if !magic_web_browser_enabled() {
        return redirect_off_token_query(kind, drop_prior(&prior));
    }
    let Some(db) = club_db(&state) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let now = now_ms();
    let view = match kind {
        MagicWebKind::Account => peek_account_token(db, &token, now).await,
        MagicWebKind::Club => peek_club_token(db, &token, now).await,
    };
    if !view_can_confirm(&view) {
        return redirect_off_token_query(kind, drop_prior(&prior));
    }
    let _ = drop_prior(&prior);
    let next = crate::auth::login_destination_after_account_auth(next.as_deref().unwrap_or("/"));
    let presession = new_presession();
    remember_presession(&presession, &token, &next, now);
    let cookie = set_magic_web_session_cookie(&presession, secure);
    redirect_off_token_query(kind, Some(cookie))
}

async fn render_presession_page(
    state: AppState,
    headers: &HeaderMap,
    kind: MagicWebKind,
) -> Response {
    if !magic_web_browser_enabled() {
        return attach_headers(
            Html(page_temporarily_unavailable()).into_response(),
            HTML_STRICT_CSP,
        );
    }
    let Some(presession) = parse_magic_web_session(headers) else {
        return attach_headers(Html(page_invalid_magic()).into_response(), HTML_STRICT_CSP);
    };
    let now = now_ms();
    let Some((token, next)) = lookup_presession(&presession, now) else {
        return attach_headers(Html(page_invalid_magic()).into_response(), HTML_STRICT_CSP);
    };
    let Some(db) = club_db(&state) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let view = match kind {
        MagicWebKind::Account => peek_account_token(db, &token, now).await,
        MagicWebKind::Club => peek_club_token(db, &token, now).await,
    };
    if view.app_bound {
        forget_presession(&presession);
        return attach_headers(Html(page_app_bound()).into_response(), HTML_STRICT_CSP);
    }
    if !view_can_confirm(&view) {
        forget_presession(&presession);
        return attach_headers(Html(page_invalid_magic()).into_response(), HTML_STRICT_CSP);
    }
    let csrf = mint_magic_web_csrf(&presession);
    let html = match kind {
        MagicWebKind::Account => {
            let other = current_account_email(db, headers, now).await;
            page_confirm_account(&view.email, other.as_deref(), &token, &csrf, &next)
        }
        MagicWebKind::Club => page_confirm_club(&view.email, &token, &csrf),
    };
    attach_headers(
        (StatusCode::OK, Html(html)).into_response(),
        HTML_STRICT_CSP,
    )
}

#[derive(Deserialize)]
struct MagicWebQuery {
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    next: Option<String>,
}

async fn get_account_web_magic(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<MagicWebQuery>,
) -> impl IntoResponse {
    magic_web_get(
        state,
        headers,
        q.token.unwrap_or_default(),
        q.next,
        MagicWebKind::Account,
    )
    .await
}

async fn get_club_web_magic(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<MagicWebQuery>,
) -> impl IntoResponse {
    magic_web_get(
        state,
        headers,
        q.token.unwrap_or_default(),
        q.next,
        MagicWebKind::Club,
    )
    .await
}

#[derive(Deserialize)]
struct MagicWebForm {
    token: String,
    csrf: String,
    #[serde(default)]
    next: Option<String>,
}

pub(crate) fn magic_redeem_throttled(
    throttle: &crate::LoginThrottle,
    ip: &str,
    token: &str,
    now_sec: u64,
) -> Result<(), u64> {
    let tok_key = format!("tok:{}", auth::digest_token(token.trim()));
    throttle.peek_up_to(ip, now_sec, MAGIC_REDEEM_MAX_ATTEMPTS)?;
    throttle.peek_up_to(&tok_key, now_sec, MAGIC_REDEEM_MAX_ATTEMPTS)?;
    Ok(())
}

pub(crate) fn magic_redeem_record(
    throttle: &crate::LoginThrottle,
    ip: &str,
    token: &str,
    now_sec: u64,
) {
    let tok_key = format!("tok:{}", auth::digest_token(token.trim()));
    let _ = throttle.check_up_to(ip, now_sec, MAGIC_REDEEM_MAX_ATTEMPTS);
    let _ = throttle.check_up_to(&tok_key, now_sec, MAGIC_REDEEM_MAX_ATTEMPTS);
}

pub(crate) fn magic_redeem_429_json(retry_after: u64) -> Response {
    (
        StatusCode::TOO_MANY_REQUESTS,
        [(header::RETRY_AFTER, retry_after.to_string())],
        axum::Json(json!({ "error": "too many attempts" })),
    )
        .into_response()
}

fn magic_web_csrf_ok(headers: &HeaderMap, csrf: &str) -> bool {
    let Some(session) = parse_magic_web_session(headers) else {
        return false;
    };
    verify_magic_web_csrf(&session, csrf)
}

async fn post_account_web_magic(
    State(state): State<AppState>,
    headers: HeaderMap,
    client_ip: ClientIp,
    Form(form): Form<MagicWebForm>,
) -> impl IntoResponse {
    if let Err(status) = super::csrf::cookie_post_allowed(&headers) {
        return (status, axum::Json(json!({ "error": "csrf" }))).into_response();
    }
    if !magic_web_browser_enabled() {
        return attach_headers(
            Html(page_temporarily_unavailable()).into_response(),
            HTML_STRICT_CSP,
        );
    }
    let token = form.token.trim();
    if token.is_empty() {
        return attach_headers(Html(page_invalid_magic()).into_response(), HTML_STRICT_CSP);
    }
    if !magic_web_csrf_ok(&headers, form.csrf.trim()) {
        return attach_headers(Html(page_invalid_magic()).into_response(), HTML_STRICT_CSP);
    }
    let Some(db) = club_db(&state) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let now = now_ms();
    let now_sec = (now / 1000).max(0) as u64;
    let ip = client_ip.0.as_str();
    if let Err(retry) =
        magic_redeem_throttled(&state.account_magic_redeem_throttle, ip, token, now_sec)
    {
        return magic_redeem_429_json(retry);
    }
    let view = peek_account_token(db, token, now).await;
    if view.app_bound {
        magic_redeem_record(&state.account_magic_redeem_throttle, ip, token, now_sec);
        return attach_headers(Html(page_app_bound()).into_response(), HTML_STRICT_CSP);
    }
    if view.invalid || view.used || view.expired {
        magic_redeem_record(&state.account_magic_redeem_throttle, ip, token, now_sec);
        return attach_headers(Html(page_invalid_magic()).into_response(), HTML_STRICT_CSP);
    }
    let signup_nonce = auth::parse_signup_nonce_cookie(&headers);
    match db
        .consume_account_magic(token, signup_nonce.as_deref(), None, now)
        .await
    {
        Ok(redeem) => {
            magic_redeem_record(&state.account_magic_redeem_throttle, ip, token, now_sec);
            if let Some(id) = parse_magic_web_session(&headers) {
                forget_presession(&id);
            }
            let account = &redeem.account;
            let session_id = db
                .create_account_session_auth(
                    &account.id,
                    None,
                    now,
                    crate::club::db_account::ACCOUNT_SESSION_AUTH_MAGIC,
                )
                .await
                .unwrap_or_default();
            let secure = is_secure(&headers);
            let cookie = auth::set_account_session_cookie(&session_id, secure);
            let clear_nonce = auth::clear_signup_nonce_cookie(secure);
            let clear_web = clear_magic_web_session_cookie(secure);
            let dest = crate::auth::login_destination_after_account_auth(
                form.next.as_deref().unwrap_or("/"),
            );
            let next_q: String = url::form_urlencoded::byte_serialize(dest.as_bytes()).collect();
            let mut res = (
                StatusCode::FOUND,
                [(
                    header::LOCATION,
                    format!("/account-clubs.html?next={next_q}"),
                )],
            )
                .into_response();
            res.headers_mut()
                .append(header::SET_COOKIE, cookie.parse().unwrap());
            res.headers_mut()
                .append(header::SET_COOKIE, clear_nonce.parse().unwrap());
            res.headers_mut()
                .append(header::SET_COOKIE, clear_web.parse().unwrap());
            res
        }
        Err(_) => {
            magic_redeem_record(&state.account_magic_redeem_throttle, ip, token, now_sec);
            attach_headers(Html(page_invalid_magic()).into_response(), HTML_STRICT_CSP)
        }
    }
}

async fn post_club_web_magic(
    State(state): State<AppState>,
    headers: HeaderMap,
    client_ip: ClientIp,
    Form(form): Form<MagicWebForm>,
) -> impl IntoResponse {
    if let Err(status) = super::csrf::cookie_post_allowed(&headers) {
        return (status, axum::Json(json!({ "error": "csrf" }))).into_response();
    }
    if !magic_web_browser_enabled() {
        return attach_headers(
            Html(page_temporarily_unavailable()).into_response(),
            HTML_STRICT_CSP,
        );
    }
    let token = form.token.trim();
    if token.is_empty() || !magic_web_csrf_ok(&headers, form.csrf.trim()) {
        return attach_headers(Html(page_invalid_magic()).into_response(), HTML_STRICT_CSP);
    }
    let Some(db) = club_db(&state) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let now = now_ms();
    let now_sec = (now / 1000).max(0) as u64;
    let ip = client_ip.0.as_str();
    if let Err(retry) =
        magic_redeem_throttled(&state.club_magic_redeem_throttle, ip, token, now_sec)
    {
        return magic_redeem_429_json(retry);
    }
    let view = peek_club_token(db, token, now).await;
    if view.invalid || view.used || view.expired {
        magic_redeem_record(&state.club_magic_redeem_throttle, ip, token, now_sec);
        return attach_headers(Html(page_invalid_magic()).into_response(), HTML_STRICT_CSP);
    }
    if db.try_consume_magic_club_verify(token, now).await.is_ok() {
        if let Some(id) = parse_magic_web_session(&headers) {
            forget_presession(&id);
        }
        magic_redeem_record(&state.club_magic_redeem_throttle, ip, token, now_sec);
        return attach_headers(Html(page_invalid_magic()).into_response(), HTML_STRICT_CSP);
    }
    if let Ok(pilot_id) = db.try_consume_magic_verify(token, now).await {
        if let Some(id) = parse_magic_web_session(&headers) {
            forget_presession(&id);
        }
        magic_redeem_record(&state.club_magic_redeem_throttle, ip, token, now_sec);
        if let Ok(session_id) = db.create_pilot_session(&pilot_id, now).await {
            let secure = is_secure(&headers);
            let cookie = set_session_cookie(&session_id, secure);
            let clear_web = clear_magic_web_session_cookie(secure);
            let mut res =
                (StatusCode::FOUND, [(header::LOCATION, "/".to_string())]).into_response();
            res.headers_mut()
                .append(header::SET_COOKIE, cookie.parse().unwrap());
            res.headers_mut()
                .append(header::SET_COOKIE, clear_web.parse().unwrap());
            return res;
        }
        return attach_headers(Html(page_invalid_magic()).into_response(), HTML_STRICT_CSP);
    }
    let club_id = db.default_club_id().await.unwrap_or_default();
    match db.consume_magic_login(token, &club_id, now).await {
        Ok((session_id, _pilot)) => {
            if let Some(id) = parse_magic_web_session(&headers) {
                forget_presession(&id);
            }
            magic_redeem_record(&state.club_magic_redeem_throttle, ip, token, now_sec);
            let secure = is_secure(&headers);
            let cookie = set_session_cookie(&session_id, secure);
            let clear_web = clear_magic_web_session_cookie(secure);
            let mut res =
                (StatusCode::FOUND, [(header::LOCATION, "/".to_string())]).into_response();
            res.headers_mut()
                .append(header::SET_COOKIE, cookie.parse().unwrap());
            res.headers_mut()
                .append(header::SET_COOKIE, clear_web.parse().unwrap());
            res
        }
        Err(MagicConsumeError::Expired)
        | Err(MagicConsumeError::Invalid)
        | Err(MagicConsumeError::Used)
        | Err(MagicConsumeError::NonceMismatch) => {
            magic_redeem_record(&state.club_magic_redeem_throttle, ip, token, now_sec);
            attach_headers(Html(page_invalid_magic()).into_response(), HTML_STRICT_CSP)
        }
        Err(MagicConsumeError::ClubUnavailable) => {
            (StatusCode::FORBIDDEN, Html("Club no disponible")).into_response()
        }
    }
}

/// Friendly HTML pages for the legacy App Link path (`/api/account/auth/magic`).
pub(crate) fn account_app_path_html_response(view: &MagicTokenView) -> Option<Response> {
    if view.app_bound {
        return Some(attach_headers(
            Html(page_app_bound()).into_response(),
            HTML_STRICT_CSP,
        ));
    }
    if view.invalid || view.used || view.expired {
        return Some(attach_headers(
            Html(page_invalid_magic()).into_response(),
            HTML_STRICT_CSP,
        ));
    }
    None
}

pub(crate) fn account_magic_urls(public_url: &str, token: &str) -> (String, String) {
    account_magic_urls_next(public_url, token, "/")
}

/// Browser and app URLs for one account magic token. `next` is passed through
/// `login_destination_after_account_auth` and omitted when it is `/`.
pub(crate) fn account_magic_urls_next(
    public_url: &str,
    token: &str,
    next: &str,
) -> (String, String) {
    let base = public_url.trim_end_matches('/');
    let app = format!("{base}/api/account/auth/magic?token={token}");
    let (mut web, mut app) = if magic_web_browser_enabled() {
        (format!("{base}{ACCOUNT_WEB_MAGIC_PATH}?token={token}"), app)
    } else {
        (app.clone(), app)
    };
    let safe = crate::auth::login_destination_after_account_auth(next);
    if safe != "/" {
        let q: String = url::form_urlencoded::byte_serialize(safe.as_bytes()).collect();
        web = format!("{web}&next={q}");
        app = format!("{app}&next={q}");
    }
    (web, app)
}

pub(crate) fn club_magic_urls(public_url: &str, token: &str) -> (String, String) {
    let base = public_url.trim_end_matches('/');
    let app = format!("{base}/api/club/auth/magic?token={token}");
    if magic_web_browser_enabled() {
        (format!("{base}{CLUB_WEB_MAGIC_PATH}?token={token}"), app)
    } else {
        (app.clone(), app)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magic_web_secret_startup_cases() {
        assert!(!magic_web_startup_plan("", false).unwrap());
        assert!(magic_web_startup_plan("x".repeat(31).as_str(), false).is_ok());
        assert!(!magic_web_startup_plan("x".repeat(31).as_str(), false).unwrap());
        let ok_secret = "a".repeat(MIN_MAGIC_WEB_SECRET_LEN);
        assert!(magic_web_startup_plan(&ok_secret, false).unwrap());
        assert!(magic_web_startup_plan("", true).is_err());
        assert!(magic_web_startup_plan("short", true).is_err());
        assert!(magic_web_startup_plan(&ok_secret, true).unwrap());
    }

    #[test]
    fn browser_paths_avoid_app_link_prefixes() {
        assert!(!ACCOUNT_WEB_MAGIC_PATH.starts_with("/api/account/auth/magic"));
        assert!(!ACCOUNT_WEB_MAGIC_PATH.starts_with("/api/club/auth/magic"));
        assert!(!CLUB_WEB_MAGIC_PATH.starts_with("/api/account/auth/magic"));
        assert!(!CLUB_WEB_MAGIC_PATH.starts_with("/api/club/auth/magic"));
    }

    #[test]
    fn magic_web_csrf_roundtrip() {
        let session = "presession-abcdefgh123456";
        let csrf = mint_magic_web_csrf(session);
        assert!(verify_magic_web_csrf(session, &csrf));
        assert!(!verify_magic_web_csrf(session, "wrong"));
    }
}
