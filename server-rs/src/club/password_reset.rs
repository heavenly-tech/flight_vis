//! Forgotten-password recovery for accounts that already have a password.
//!
//! The request always answers with the same JSON (or the same redirect) after the
//! same work: a dummy password verify, a 32-byte token, its SHA-256, an account
//! lookup, and one write. Only a verified account with a non-empty password hash
//! keeps the token and gets the email. SMTP delivery is spawned so the response
//! time does not wait on the mail server.

use crate::club::auth::{self, new_session_id};
use crate::club::db::now_ms;
use crate::club::db_account::{PasswordResetError, PasswordResetView, PASSWORD_RESET_TTL_MS};
use crate::club::routes::{club_db, is_secure};
use crate::html_csp::{HTML_STRICT_CSP, SENSITIVE_REFERRER_POLICY};
use crate::{AppState, ClientIp};
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use hmac::{Hmac, Mac};
use serde::Deserialize;
use sha2::Sha256;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

pub const REQUEST_PATH: &str = "/recuperar";
pub const RESET_PATH: &str = "/auth/web/password-reset";
pub const REQUEST_API_PATH: &str = "/api/account/password-reset";

const GENERIC_MESSAGE: &str = "Si el correo tiene una contraseña, te enviamos un enlace para elegir una nueva. Revisa tu correo.";
const GENERIC_JSON: &str = r#"{"ok":true,"message":"Si el correo tiene una contraseña, te enviamos un enlace para elegir una nueva. Revisa tu correo."}"#;

const PRESESSION_COOKIE: &str = "__Host-fv_pwreset";
const CSRF_SALT: &[u8] = b"flight-vis-password-reset-csrf-v1";
const PRESESSION_CAP: usize = 1024;

/// `/recuperar` is one path segment. An unknown segment is served as the globe
/// SPA, so this route and `/auth/web/password-reset` stay on the strict CSP table.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route(REQUEST_PATH, get(get_request_page))
        .route(REQUEST_API_PATH, axum::routing::post(post_request))
        .route(RESET_PATH, get(get_confirm).post(post_confirm))
}

#[derive(Deserialize, Default)]
struct SentQuery {
    #[serde(default)]
    enviado: Option<String>,
}

async fn get_request_page(Query(q): Query<SentQuery>) -> impl IntoResponse {
    let sent = q.enviado.as_deref() == Some("1");
    html_response(StatusCode::OK, &page_request(sent))
}

#[derive(Deserialize, Default)]
struct RequestJson {
    #[serde(default)]
    email: String,
}

async fn post_request(
    State(state): State<AppState>,
    headers: HeaderMap,
    client_ip: ClientIp,
    body: Bytes,
) -> Response {
    if let Err(status) = super::csrf::cookie_post_allowed(&headers) {
        return error_json(status, "csrf");
    }
    let Some(email) = request_email(&headers, &body) else {
        return error_json(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported media type");
    };
    let json = wants_json(&headers);
    let Some(db) = club_db(&state) else {
        return if json {
            error_json(StatusCode::SERVICE_UNAVAILABLE, "unavailable")
        } else {
            html_response(StatusCode::SERVICE_UNAVAILABLE, &page_invalid())
        };
    };
    let now = now_ms();
    match db
        .reserve_password_reset_send(&email, &client_ip.0, now)
        .await
    {
        Ok(None) => {}
        Ok(Some(retry)) => return rate_limited(json, retry),
        Err(_) => return rate_limited(json, 60),
    }
    let issued = db.issue_password_reset(&email, now).await.ok().flatten();
    if let Some(issued) = issued {
        let url = reset_link(&state.mailer.public_url, &issued.raw_token);
        deliver_reset_link(&state.mailer, &issued.email, &issued.locale, &url).await;
    }
    generic_response(json)
}

#[derive(Deserialize, Default)]
struct TokenQuery {
    #[serde(default)]
    token: Option<String>,
}

async fn get_confirm(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<TokenQuery>,
) -> Response {
    let token = q.token.unwrap_or_default();
    let token = token.trim();
    if !token.is_empty() {
        return stash_and_redirect(&state, &headers, token).await;
    }
    render_confirm(&state, &headers, None).await
}

#[derive(Deserialize, Default)]
struct ConfirmForm {
    #[serde(default)]
    csrf: String,
    #[serde(default)]
    password: String,
}

async fn post_confirm(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    if let Err(status) = super::csrf::cookie_post_allowed(&headers) {
        return error_json(status, "csrf");
    }
    if !form_content_type(&headers) {
        return error_json(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported media type");
    }
    let form: ConfirmForm = serde_urlencoded::from_bytes(&body).unwrap_or_default();
    let Some(presession) = presession_from(&headers) else {
        return html_response(StatusCode::OK, &page_invalid());
    };
    if !csrf_ok(&presession, form.csrf.trim()) {
        return html_response(StatusCode::OK, &page_invalid());
    }
    let now = now_ms();
    let Some(token) = lookup_presession(&presession, now) else {
        return html_response(StatusCode::OK, &page_invalid());
    };
    let Some(db) = club_db(&state) else {
        return html_response(StatusCode::SERVICE_UNAVAILABLE, &page_invalid());
    };
    match db.consume_password_reset(&token, &form.password, now).await {
        Ok(account) => {
            forget_presession(&presession);
            let login_url = format!("{}/login", state.mailer.public_url.trim_end_matches('/'));
            let locale = account.locale.clone().unwrap_or_else(|| "es".to_string());
            let _ = state
                .mailer
                .send_localized(
                    &account.email,
                    &locale,
                    "passwordResetNotice",
                    &[("loginUrl", login_url.as_str())],
                )
                .await;
            let secure = is_secure(&headers);
            let mut res = html_response(StatusCode::OK, &page_success());
            append_cookie(&mut res, &clear_presession_cookie(secure));
            append_cookie(&mut res, &auth::clear_account_session_cookie(secure));
            append_cookie(&mut res, &crate::club::auth::clear_session_cookie(secure));
            res
        }
        Err(err @ PasswordResetError::WeakPassword)
        | Err(err @ PasswordResetError::CommonPassword)
        | Err(err @ PasswordResetError::TooLong) => {
            render_confirm(&state, &headers, Some(password_error_text(err))).await
        }
        Err(_) => {
            forget_presession(&presession);
            let mut res = html_response(StatusCode::OK, &page_invalid());
            append_cookie(&mut res, &clear_presession_cookie(is_secure(&headers)));
            res
        }
    }
}

fn request_email(headers: &HeaderMap, body: &[u8]) -> Option<String> {
    let ct = content_type(headers);
    if ct == "application/json" {
        let parsed: RequestJson = serde_json::from_slice(body).unwrap_or_default();
        return Some(parsed.email);
    }
    if ct == "application/x-www-form-urlencoded" || ct.is_empty() {
        let parsed: HashMap<String, String> =
            serde_urlencoded::from_bytes(body).unwrap_or_default();
        return Some(parsed.get("email").cloned().unwrap_or_default());
    }
    None
}

fn wants_json(headers: &HeaderMap) -> bool {
    if content_type(headers) == "application/json" {
        return true;
    }
    headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .contains("application/json")
}

fn content_type(headers: &HeaderMap) -> String {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

fn form_content_type(headers: &HeaderMap) -> bool {
    content_type(headers) == "application/x-www-form-urlencoded"
}

fn generic_response(json: bool) -> Response {
    if json {
        json_body(StatusCode::OK, GENERIC_JSON)
    } else {
        redirect(REQUEST_PATH, &[("enviado", "1")], None)
    }
}

fn rate_limited(json: bool, retry_after: u64) -> Response {
    if json {
        let mut res = json_body(
            StatusCode::TOO_MANY_REQUESTS,
            r#"{"error":"too many attempts"}"#,
        );
        res.headers_mut().insert(
            header::RETRY_AFTER,
            retry_after
                .to_string()
                .parse()
                .unwrap_or_else(|_| "60".parse().unwrap()),
        );
        res
    } else {
        let mut res = html_response(StatusCode::TOO_MANY_REQUESTS, &page_rate_limited());
        res.headers_mut().insert(
            header::RETRY_AFTER,
            retry_after
                .to_string()
                .parse()
                .unwrap_or_else(|_| "60".parse().unwrap()),
        );
        res
    }
}

fn error_json(status: StatusCode, error: &str) -> Response {
    let body = format!(r#"{{"error":"{error}"}}"#);
    json_body(status, &body)
}

fn json_body(status: StatusCode, body: &str) -> Response {
    let mut res = (
        status,
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        body.to_string(),
    )
        .into_response();
    stamp_headers(&mut res);
    res
}

fn html_response(status: StatusCode, html: &str) -> Response {
    let mut res = (status, Html(html.to_string())).into_response();
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        "text/html; charset=utf-8".parse().expect("content type"),
    );
    stamp_headers(&mut res);
    res
}

fn stamp_headers(res: &mut Response) {
    res.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HTML_STRICT_CSP.trim().parse().expect("csp"),
    );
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
}

fn redirect(path: &str, query: &[(&str, &str)], cookie: Option<String>) -> Response {
    let loc = if query.is_empty() {
        path.to_string()
    } else {
        let qs = query
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("&");
        format!("{path}?{qs}")
    };
    let status = if path == RESET_PATH && query.is_empty() {
        StatusCode::FOUND
    } else {
        StatusCode::SEE_OTHER
    };
    let mut res = (status, [(header::LOCATION, loc)]).into_response();
    if let Some(cookie) = cookie {
        append_cookie(&mut res, &cookie);
    }
    stamp_headers(&mut res);
    res
}

fn append_cookie(res: &mut Response, cookie: &str) {
    if let Ok(value) = cookie.parse() {
        res.headers_mut().append(header::SET_COOKIE, value);
    }
}

fn reset_link(public_url: &str, token: &str) -> String {
    format!(
        "{}/auth/web/password-reset?token={token}",
        public_url.trim_end_matches('/')
    )
}

async fn deliver_reset_link(mailer: &crate::club::mail::Mailer, to: &str, locale: &str, url: &str) {
    if mailer.smtp_host.is_none() {
        mailer
            .send_localized(
                to,
                locale,
                "passwordReset",
                &[("url", url), ("minutes", "30")],
            )
            .await;
        return;
    }
    let mailer = mailer.clone();
    let to = to.to_string();
    let locale = locale.to_string();
    let url = url.to_string();
    tokio::spawn(async move {
        mailer
            .send_localized(
                &to,
                &locale,
                "passwordReset",
                &[("url", url.as_str()), ("minutes", "30")],
            )
            .await;
    });
}

fn password_error_text(err: PasswordResetError) -> &'static str {
    match err {
        PasswordResetError::CommonPassword => "Esa contraseña es demasiado común. Elige otra.",
        PasswordResetError::TooLong => "La contraseña es demasiado larga.",
        _ => "La contraseña es demasiado corta. Usa al menos 8 caracteres.",
    }
}

async fn stash_and_redirect(state: &AppState, headers: &HeaderMap, token: &str) -> Response {
    let secure = is_secure(headers);
    let prior = presession_from(headers);
    if let Some(old) = prior.as_deref() {
        forget_presession(old);
    }
    let Some(db) = club_db(state) else {
        return redirect(
            RESET_PATH,
            &[],
            prior.map(|_| clear_presession_cookie(secure)),
        );
    };
    let now = now_ms();
    let view = db.peek_password_reset(token, now).await;
    if !view.can_confirm() {
        return redirect(RESET_PATH, &[], Some(clear_presession_cookie(secure)));
    }
    let id = new_session_id();
    remember_presession(&id, token, now);
    redirect(RESET_PATH, &[], Some(set_presession_cookie(&id, secure)))
}

async fn render_confirm(state: &AppState, headers: &HeaderMap, error: Option<&str>) -> Response {
    let Some(presession) = presession_from(headers) else {
        return html_response(StatusCode::OK, &page_invalid());
    };
    let now = now_ms();
    let Some(token) = lookup_presession(&presession, now) else {
        return html_response(StatusCode::OK, &page_invalid());
    };
    let Some(db) = club_db(state) else {
        return html_response(StatusCode::SERVICE_UNAVAILABLE, &page_invalid());
    };
    let view = db.peek_password_reset(&token, now).await;
    if !confirmable(&view) {
        forget_presession(&presession);
        return html_response(StatusCode::OK, &page_invalid());
    }
    let csrf = mint_csrf(&presession);
    html_response(StatusCode::OK, &page_confirm(&csrf, error.unwrap_or("")))
}

fn confirmable(view: &PasswordResetView) -> bool {
    view.can_confirm()
}

fn page_shell(title: &str, body: &str) -> String {
    format!(
        r#"<!DOCTYPE html>
<html lang="es-CL">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<link rel="stylesheet" href="/password-reset.css">
</head>
<body class="fv-auth-page">
<main class="auth-card">
{body}
</main>
</body>
</html>"#
    )
}

fn page_request(sent: bool) -> String {
    let note = if sent {
        format!(r#"<p class="ok" role="status">{GENERIC_MESSAGE}</p>"#)
    } else {
        String::new()
    };
    page_shell(
        "¿Olvidaste tu contraseña?",
        &format!(
            r#"<h1>¿Olvidaste tu contraseña?</h1>
<p>Ingresa tu correo. Si la cuenta tiene una contraseña, te enviaremos un enlace para elegir una nueva.</p>
<form method="post" action="{REQUEST_API_PATH}">
<label for="email">Correo</label>
<input id="email" name="email" type="email" autocomplete="username" required maxlength="254">
<button class="primary-btn" type="submit">Enviar enlace</button>
</form>
{note}
<p><a class="muted-link" href="/login">Volver a iniciar sesión</a></p>"#
        ),
    )
}

fn page_confirm(csrf: &str, error: &str) -> String {
    let csrf_e = html_escape(csrf);
    let err = if error.is_empty() {
        String::new()
    } else {
        format!(r#"<p class="msg" role="alert">{}</p>"#, html_escape(error))
    };
    page_shell(
        "Elige una nueva contraseña",
        &format!(
            r#"<h1>Elige una nueva contraseña</h1>
<p>El enlace sirve una sola vez y vence en 30 minutos.</p>
<form method="post" action="{RESET_PATH}">
<label for="password">Nueva contraseña</label>
<input id="password" name="password" type="password" autocomplete="new-password" required minlength="8" maxlength="128">
<input type="hidden" name="csrf" value="{csrf_e}">
<button class="primary-btn" type="submit">Guardar contraseña</button>
</form>
{err}
<p><a class="muted-link" href="{REQUEST_PATH}">Pedir un enlace nuevo</a></p>"#
        ),
    )
}

fn page_success() -> String {
    page_shell(
        "Tu contraseña cambió",
        r#"<h1>Tu contraseña cambió</h1>
<p>Ya puedes iniciar sesión con la nueva contraseña.</p>
<p><a class="primary-btn" href="/login?mode=password">Inicia sesión</a></p>"#,
    )
}

fn page_invalid() -> String {
    page_shell(
        "Enlace no válido",
        &format!(
            r#"<h1>Enlace no válido</h1>
<p>Este enlace no es válido, ya venció o ya se usó.</p>
<p><a class="primary-btn" href="{REQUEST_PATH}">Pedir un enlace nuevo</a></p>"#
        ),
    )
}

fn page_rate_limited() -> String {
    page_shell(
        "Demasiados intentos",
        &format!(
            r#"<h1>Demasiados intentos</h1>
<p>Espera un momento e intenta de nuevo.</p>
<p><a class="muted-link" href="{REQUEST_PATH}">Volver</a></p>"#
        ),
    )
}

fn html_escape(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

struct Presession {
    token: String,
    expires_ms: i64,
}

fn stashes() -> &'static Mutex<HashMap<String, Presession>> {
    static STASHES: OnceLock<Mutex<HashMap<String, Presession>>> = OnceLock::new();
    STASHES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn remember_presession(id: &str, token: &str, now: i64) {
    let mut map = stashes().lock().unwrap_or_else(|err| err.into_inner());
    map.retain(|_, stash| stash.expires_ms > now);
    while map.len() >= PRESESSION_CAP {
        let Some(oldest) = map.keys().next().cloned() else {
            break;
        };
        map.remove(&oldest);
    }
    map.insert(
        id.to_string(),
        Presession {
            token: token.to_string(),
            expires_ms: now + PASSWORD_RESET_TTL_MS,
        },
    );
}

fn lookup_presession(id: &str, now: i64) -> Option<String> {
    let mut map = stashes().lock().unwrap_or_else(|err| err.into_inner());
    let expired = map.get(id).is_some_and(|stash| stash.expires_ms <= now);
    if expired {
        map.remove(id);
        return None;
    }
    map.get(id).map(|stash| stash.token.clone())
}

fn forget_presession(id: &str) {
    stashes()
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .remove(id);
}

fn csrf_key() -> Vec<u8> {
    static KEY: OnceLock<Vec<u8>> = OnceLock::new();
    KEY.get_or_init(|| {
        use sha2::Digest;
        let mut hasher = Sha256::new();
        hasher.update(CSRF_SALT);
        let raw = std::env::var("FLIGHT_MAGIC_WEB_SECRET").unwrap_or_default();
        if raw.trim().len() >= 32 {
            hasher.update(raw.trim().as_bytes());
        } else {
            let mut rnd = [0u8; 32];
            rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut rnd);
            hasher.update(rnd);
        }
        hasher.finalize().to_vec()
    })
    .clone()
}

fn mint_csrf(session: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(&csrf_key()).expect("hmac key");
    mac.update(session.as_bytes());
    hex_bytes(&mac.finalize().into_bytes())
}

fn csrf_ok(session: &str, csrf: &str) -> bool {
    if session.is_empty() || csrf.is_empty() || session.len() < 16 {
        return false;
    }
    let expected = mint_csrf(session);
    expected.len() == csrf.len()
        && subtle::ConstantTimeEq::ct_eq(expected.as_bytes(), csrf.as_bytes()).into()
}

fn hex_bytes(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn set_presession_cookie(session: &str, secure: bool) -> String {
    let secure_flag = if secure { "; Secure" } else { "" };
    format!(
        "{PRESESSION_COOKIE}={session}; Path=/; HttpOnly; SameSite=Lax{secure_flag}; Max-Age=1800"
    )
}

fn clear_presession_cookie(secure: bool) -> String {
    let secure_flag = if secure { "; Secure" } else { "" };
    format!("{PRESESSION_COOKIE}=; Path=/; HttpOnly; SameSite=Lax{secure_flag}; Max-Age=0")
}

fn presession_from(headers: &HeaderMap) -> Option<String> {
    let header = headers.get(header::COOKIE)?.to_str().ok()?;
    for part in header.split(';') {
        let part = part.trim();
        let mut kv = part.splitn(2, '=');
        let (Some(name), Some(value)) = (kv.next(), kv.next()) else {
            continue;
        };
        if name == PRESESSION_COOKIE {
            let value = value.trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}
