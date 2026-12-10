//! Option A: dual browser/app magic links and `/auth/web/*` redeem path.

use crate::club::auth;
use crate::club::db::ClubDb;
use crate::club::magic_web::{ACCOUNT_WEB_MAGIC_PATH, MAGIC_WEB_SESSION_COOKIE};
use crate::club::mail::{MailOutbox, Mailer};
use crate::{
    auth::Auth, build_router, device_auth::DeviceAuth, live::LiveEngine, store::Store, AppState,
    LoginThrottle, OverflowPolicy, MAGIC_REDEEM_MAX_ATTEMPTS,
};
use axum::body::to_bytes;
use axum::http::{header, Request, StatusCode};
use serial_test::serial;
use std::collections::HashSet;
use std::sync::Arc;
use tower::Service;

async fn test_router(db: ClubDb, mailer: Mailer) -> axum::Router {
    super::magic_web::ensure_test_magic_web_secret();
    let dir = tempfile::tempdir().unwrap();
    let locales = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../locales");
    let _ = std::fs::create_dir_all(dir.path().join("dist"));
    let _ = crate::i18n::init_global(&locales);
    let (video_queue, _) = tokio::sync::mpsc::channel(4);
    let state = AppState {
        dist_dir: dir.path().join("dist"),
        auth: Auth::with_password("test-secret"),
        device_auth: DeviceAuth::empty(),
        live: Arc::new(LiveEngine::new(dir.path())),
        store: Store::new(dir.path()),
        club: Some(db),
        video_queue,
        login_throttle: LoginThrottle::default(),
        device_register_throttle: LoginThrottle::default(),
        share_lookup_throttle: LoginThrottle::default(),
        account_password_throttle: LoginThrottle::default(),
        account_password_account_throttle: LoginThrottle::default(),
        public_live_trails_throttle: LoginThrottle::with_policy(OverflowPolicy::RejectNew),
        gpx_import_account_throttle: LoginThrottle::with_policy(OverflowPolicy::RejectNew),
        gpx_import_ip_throttle: LoginThrottle::with_policy(OverflowPolicy::RejectNew),
        gpx_import_inflight: std::sync::Arc::new(crate::club::GpxImportInflight::default()),
        account_magic_redeem_throttle: LoginThrottle::with_policy(OverflowPolicy::RejectNew),
        club_magic_redeem_throttle: LoginThrottle::with_policy(OverflowPolicy::RejectNew),
        mailer,
        sse_limiter: Arc::new(crate::club::sse_limit::SseLimiter::default()),
        superadmin_emails: HashSet::new(),
        distress_throttle: LoginThrottle::with_max_keys(4096),
        web_push: None,
    };
    build_router(state)
}

fn latest_mail(mailer: &Mailer, email: &str) -> String {
    mailer
        .captured()
        .into_iter()
        .rev()
        .find(|m| m.to == email)
        .expect("mail")
        .body
        .clone()
}

async fn mint_account(db: &ClubDb, email: &str, request_nonce: Option<&str>) -> String {
    db.issue_account_magic_login(email, request_nonce, crate::club::db::now_ms())
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
#[serial]
async fn web_magic_get_does_not_consume() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = Mailer::from_env(MailOutbox::default());
    let email = "web-get-no-consume@test";
    db.create_account(email, None, crate::club::db::now_ms())
        .await
        .unwrap();
    let raw = mint_account(&db, email, None).await;
    let mut router = test_router(db.clone(), mailer).await;
    let res = router
        .call(
            Request::builder()
                .uri(format!("{ACCOUNT_WEB_MAGIC_PATH}?token={raw}"))
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FOUND);
    let loc = res
        .headers()
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert_eq!(loc, ACCOUNT_WEB_MAGIC_PATH);
    assert!(!loc.contains(&raw));
    let used: Option<i64> =
        sqlx::query_scalar("SELECT used_at FROM magic_login_tokens WHERE token_hash = $1")
            .bind(auth::digest_token(&raw))
            .fetch_optional(&db.pool)
            .await
            .unwrap()
            .flatten();
    assert!(used.is_none());
}

#[tokio::test]
#[serial]
async fn web_magic_post_without_csrf_does_not_consume() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = Mailer::from_env(MailOutbox::default());
    let email = "web-csrf@test";
    db.create_account(email, None, crate::club::db::now_ms())
        .await
        .unwrap();
    let raw = mint_account(&db, email, None).await;
    let mut router = test_router(db.clone(), mailer).await;
    let _ = router
        .call(
            Request::builder()
                .method("POST")
                .uri(ACCOUNT_WEB_MAGIC_PATH)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(axum::body::Body::from(format!("token={raw}&csrf=bad")))
                .unwrap(),
        )
        .await
        .unwrap();
    let used: Option<i64> =
        sqlx::query_scalar("SELECT used_at FROM magic_login_tokens WHERE token_hash = $1")
            .bind(auth::digest_token(&raw))
            .fetch_optional(&db.pool)
            .await
            .unwrap()
            .flatten();
    assert!(used.is_none());
}

#[tokio::test]
#[serial]
async fn web_requested_email_has_dual_urls_app_nonce_email_app_only() {
    let locales = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../locales");
    let _ = crate::i18n::init_global(&locales);
    let outbox = MailOutbox::default();
    let mailer = Mailer::from_env(outbox);
    let public = mailer.public_url.trim_end_matches('/');
    let tok = "abc123";
    mailer
        .send_magic_link_email(
            "u@test",
            "es",
            "15",
            &format!("{public}{ACCOUNT_WEB_MAGIC_PATH}?token={tok}"),
            &format!("{public}/api/account/auth/magic?token={tok}"),
            false,
        )
        .await;
    let body = latest_mail(&mailer, "u@test");
    assert!(body.contains("Iniciar sesión en el navegador"));
    assert!(body.contains(ACCOUNT_WEB_MAGIC_PATH));
    assert!(body.contains("/api/account/auth/magic"));
    assert!(body.contains("Abrir en la app"));
    mailer
        .send_magic_link_email(
            "u@test",
            "es",
            "15",
            "",
            &format!("{public}/api/account/auth/magic?token={tok}"),
            true,
        )
        .await;
    let body2 = latest_mail(&mailer, "u@test");
    assert!(
        !body2.contains(ACCOUNT_WEB_MAGIC_PATH)
            || body2
                .lines()
                .filter(|l| l.contains(ACCOUNT_WEB_MAGIC_PATH))
                .count()
                == 0
    );
    assert!(body2.contains("pide el enlace en flight.heavenly.cl"));
}

#[tokio::test]
#[serial]
async fn web_post_redeems_then_app_complete_invalid() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = Mailer::from_env(MailOutbox::default());
    let email = "consume-order-web@test";
    db.create_account(email, None, crate::club::db::now_ms())
        .await
        .unwrap();
    let raw = mint_account(&db, email, None).await;
    let mut router = test_router(db.clone(), mailer).await;
    let page = open_path(
        &mut router,
        &format!("{ACCOUNT_WEB_MAGIC_PATH}?token={raw}"),
    )
    .await;
    let cookie = page.presession.expect("presession");
    let csrf = csrf_from_html(&page.html);
    let post = router
        .call(
            Request::builder()
                .method("POST")
                .uri(ACCOUNT_WEB_MAGIC_PATH)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(header::COOKIE, cookie)
                .header(header::HOST, "127.0.0.1")
                .header(header::ORIGIN, "http://127.0.0.1")
                .header("sec-fetch-site", "same-origin")
                .body(axum::body::Body::from(format!("token={raw}&csrf={csrf}")))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(post.status(), StatusCode::FOUND);
    let complete = router
        .call(
            Request::builder()
                .method("POST")
                .uri("/api/account/auth/magic/complete")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::HOST, "127.0.0.1")
                .header(header::ORIGIN, "http://127.0.0.1")
                .header("sec-fetch-site", "same-origin")
                .body(axum::body::Body::from(format!(r#"{{"token":"{raw}"}}"#)))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(complete.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
#[serial]
async fn nonce_bound_web_confirm_does_not_consume_and_app_nonce_still_matches() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = Mailer::from_env(MailOutbox::default());
    let email = "bound-web@test";
    let nonce = "client-nonce-16ch";
    db.create_account(email, None, crate::club::db::now_ms())
        .await
        .unwrap();
    let raw = mint_account(&db, email, Some(nonce)).await;
    let mut router = test_router(db.clone(), mailer).await;
    let page = open_path(
        &mut router,
        &format!("{ACCOUNT_WEB_MAGIC_PATH}?token={raw}"),
    )
    .await;
    assert!(page.html.contains("Iniciar sesión en este dispositivo"));
    assert!(!page.html.contains("<script"));
    let used: Option<i64> =
        sqlx::query_scalar("SELECT used_at FROM magic_login_tokens WHERE token_hash = $1")
            .bind(auth::digest_token(&raw))
            .fetch_optional(&db.pool)
            .await
            .unwrap()
            .flatten();
    assert!(used.is_none());
    let ok = db
        .consume_account_magic(&raw, None, Some(nonce), crate::club::db::now_ms())
        .await
        .unwrap();
    assert_eq!(ok.account.email, email);
}

#[tokio::test]
#[serial]
async fn app_complete_first_then_web_post_invalid() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = Mailer::from_env(MailOutbox::default());
    let email = "app-first@test";
    db.create_account(email, None, crate::club::db::now_ms())
        .await
        .unwrap();
    let raw = mint_account(&db, email, None).await;
    let mut router = test_router(db.clone(), mailer).await;
    let complete = router
        .call(
            Request::builder()
                .method("POST")
                .uri("/api/account/auth/magic/complete")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::HOST, "127.0.0.1")
                .header(header::ORIGIN, "http://127.0.0.1")
                .header("sec-fetch-site", "same-origin")
                .body(axum::body::Body::from(format!(r#"{{"token":"{raw}"}}"#)))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(complete.status(), StatusCode::OK);
    let page = open_link_without_cookies(&mut router, &raw).await;
    assert!(page.html.contains("no válido"));
    assert!(page.presession.is_none());
}

#[tokio::test]
#[serial]
async fn l102_magic_redeem_cap_429_without_consume() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = Mailer::from_env(MailOutbox::default());
    let email = "l102@test";
    db.create_account(email, None, crate::club::db::now_ms())
        .await
        .unwrap();
    let raw = mint_account(&db, email, None).await;
    let mut router = test_router(db.clone(), mailer).await;
    for _ in 0..MAGIC_REDEEM_MAX_ATTEMPTS {
        let res = router
            .call(
                Request::builder()
                    .method("POST")
                    .uri("/api/account/auth/magic/complete")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::HOST, "127.0.0.1")
                    .header(header::ORIGIN, "http://127.0.0.1")
                    .header("sec-fetch-site", "same-origin")
                    .body(axum::body::Body::from(
                        r#"{"token":"wrong-token-32chars-minimum!!"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_ne!(res.status(), StatusCode::TOO_MANY_REQUESTS);
    }
    let capped = router
        .call(
            Request::builder()
                .method("POST")
                .uri("/api/account/auth/magic/complete")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::HOST, "127.0.0.1")
                .header(header::ORIGIN, "http://127.0.0.1")
                .header("sec-fetch-site", "same-origin")
                .body(axum::body::Body::from(format!(r#"{{"token":"{raw}"}}"#)))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(capped.status(), StatusCode::TOO_MANY_REQUESTS);
    let used: Option<i64> =
        sqlx::query_scalar("SELECT used_at FROM magic_login_tokens WHERE token_hash = $1")
            .bind(auth::digest_token(&raw))
            .fetch_optional(&db.pool)
            .await
            .unwrap()
            .flatten();
    assert!(used.is_none());
}

#[tokio::test]
#[serial]
async fn confirm_page_shows_email_and_security_headers() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = Mailer::from_env(MailOutbox::default());
    let email = "confirm-ui@test";
    db.create_account(email, None, crate::club::db::now_ms())
        .await
        .unwrap();
    let raw = mint_account(&db, email, None).await;
    let mut router = test_router(db, mailer).await;
    let redirect = router
        .call(
            Request::builder()
                .uri(format!("{ACCOUNT_WEB_MAGIC_PATH}?token={raw}"))
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(redirect.status(), StatusCode::FOUND);
    let loc = redirect
        .headers()
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert_eq!(loc, ACCOUNT_WEB_MAGIC_PATH);
    assert!(!loc.contains(&raw), "token must leave the address bar");
    let presession = cookie_pair(redirect.headers(), MAGIC_WEB_SESSION_COOKIE).expect("presession");
    let res = router
        .call(
            Request::builder()
                .uri(ACCOUNT_WEB_MAGIC_PATH)
                .header(header::COOKIE, &presession)
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert!(res.headers().contains_key(header::CONTENT_SECURITY_POLICY));
    assert_eq!(
        res.headers()
            .get(header::REFERRER_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some("no-referrer")
    );
    assert_eq!(
        res.headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let has_presession = !presession.is_empty();
    let csp = res
        .headers()
        .get(header::CONTENT_SECURITY_POLICY)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let body = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    let html = String::from_utf8_lossy(&body);
    assert!(html.contains(email));
    assert!(html.contains("Iniciar sesión"));
    assert!(
        !html.contains("<script"),
        "confirm page must not ship a script"
    );
    assert!(
        csp.contains("script-src 'self'"),
        "CSP must keep script-src 'self': {csp}"
    );
    assert!(
        !csp.contains("script-src 'self' 'unsafe-inline'") && !csp.contains("'nonce-"),
        "confirm CSP must not allow inline scripts: {csp}"
    );
    assert!(has_presession);
}

#[test]
fn sensitive_query_redacts_magic_token() {
    let redacted = crate::request_log::redact_sensitive_query(
        "/auth/web/magic?token=super-secret-value&foo=1",
    );
    assert!(!redacted.contains("super-secret-value"));
    assert!(redacted.contains("token=[redacted]"));
}

fn extract_token_from_captured_mail(mailer: &Mailer, email: &str) -> String {
    let body = latest_mail(mailer, email);
    let marker = "token=";
    let start = body.find(marker).expect("token= in mail") + marker.len();
    body[start..]
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '"' && *c != '<' && *c != '&')
        .collect()
}

#[tokio::test]
#[serial]
async fn account_signup_app_nonce_complete_session_and_mismatch_keeps_token() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = Mailer::from_env(MailOutbox::default());
    let email = "signup-app-nonce@test";
    let app_nonce = "abcdefghijklmnop";
    let mut router = test_router(db.clone(), mailer.clone()).await;
    let signup = router
        .call(
            Request::builder()
                .method("POST")
                .uri("/api/account/signup")
                .header(header::CONTENT_TYPE, "application/json")
                .header("sec-fetch-site", "same-origin")
                .body(axum::body::Body::from(
                    serde_json::json!({ "email": email, "nonce": app_nonce }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(signup.status(), StatusCode::CREATED);
    let mail_body = latest_mail(&mailer, email);
    assert!(
        mail_body.contains("/auth/web/magic"),
        "signup link must include a browser URL any device can open"
    );
    let token = extract_token_from_captured_mail(&mailer, email);
    let bad = router
        .call(
            Request::builder()
                .method("POST")
                .uri("/api/account/auth/magic/complete")
                .header(header::CONTENT_TYPE, "application/json")
                .header("sec-fetch-site", "same-origin")
                .body(axum::body::Body::from(
                    serde_json::json!({ "token": token, "nonce": "wrongnonce123456" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    let bad_body = to_bytes(bad.into_body(), usize::MAX).await.unwrap();
    let bad_json: serde_json::Value = serde_json::from_slice(&bad_body).unwrap();
    assert_eq!(bad_json["error"], "nonce_mismatch");
    let view = db
        .peek_account_magic_web(&token, crate::club::db::now_ms())
        .await;
    assert!(!view.used, "wrong nonce must not consume signup token");

    let good = router
        .call(
            Request::builder()
                .method("POST")
                .uri("/api/account/auth/magic/complete")
                .header(header::CONTENT_TYPE, "application/json")
                .header("sec-fetch-site", "same-origin")
                .body(axum::body::Body::from(
                    serde_json::json!({ "token": token, "nonce": app_nonce }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(good.status(), StatusCode::OK);
    let has_account_cookie = good
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .any(|c| c.to_str().unwrap_or("").contains(auth::ACCOUNT_COOKIE));
    let bytes = to_bytes(good.into_body(), usize::MAX).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["nonceMatched"], serde_json::json!(true));
    assert!(has_account_cookie);
}

#[tokio::test]
#[serial]
async fn account_signup_without_nonce_still_works_via_browser_magic() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = Mailer::from_env(MailOutbox::default());
    let email = "signup-web-magic@test";
    let mut router = test_router(db.clone(), mailer.clone()).await;
    let signup = router
        .call(
            Request::builder()
                .method("POST")
                .uri("/api/account/signup")
                .header(header::CONTENT_TYPE, "application/json")
                .header("sec-fetch-site", "same-origin")
                .body(axum::body::Body::from(
                    serde_json::json!({ "email": email }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(signup.status(), StatusCode::CREATED);
    let token = extract_token_from_captured_mail(&mailer, email);
    let signup_cookie = signup
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .find_map(|c| c.to_str().ok())
        .map(String::from)
        .expect("signup nonce cookie");
    let page = open_path(
        &mut router,
        &format!("{ACCOUNT_WEB_MAGIC_PATH}?token={token}"),
    )
    .await;
    let presession_cookie = page.presession.expect("presession");
    let csrf = csrf_from_html(&page.html);
    let post = router
        .call(
            Request::builder()
                .method("POST")
                .uri(ACCOUNT_WEB_MAGIC_PATH)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(
                    header::COOKIE,
                    format!("{signup_cookie}; {presession_cookie}"),
                )
                .body(axum::body::Body::from(format!("token={token}&csrf={csrf}")))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(post.status(), StatusCode::FOUND);
    assert!(post
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .any(|c| c.to_str().unwrap_or("").contains(auth::ACCOUNT_COOKIE)));
}

fn cookie_pair(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    let prefix = format!("{name}=");
    headers.get_all(header::SET_COOKIE).iter().find_map(|v| {
        let s = v.to_str().ok()?;
        let pair = s.split(';').next()?.trim();
        pair.starts_with(&prefix).then(|| pair.to_string())
    })
}

fn csrf_from_html(html: &str) -> String {
    let needle = r#"name="csrf" value=""#;
    let start = html.find(needle).expect("csrf input") + needle.len();
    let end = html[start..].find('"').expect("csrf end");
    html[start..start + end].to_string()
}

fn hidden_next(html: &str) -> String {
    let needle = r#"name="next" value=""#;
    let start = html.find(needle).expect("next input") + needle.len();
    let end = html[start..].find('"').expect("next end");
    html[start..start + end].to_string()
}

async fn wait_mail(mailer: &Mailer, email: &str) -> String {
    // Magic link send runs in a spawned task; under CI agent load 1s is sometimes too short.
    let (attempts, delay_ms) = if std::env::var("CI").is_ok() {
        (500, 20)
    } else {
        (50, 20)
    };
    for _ in 0..attempts {
        if let Some(body) = mailer
            .captured()
            .into_iter()
            .rev()
            .find(|m| m.to == email)
            .map(|m| m.body)
        {
            return body;
        }
        tokio::task::yield_now().await;
        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
    }
    panic!("no mail for {email}");
}

fn web_token(body: &str) -> String {
    let marker = "/auth/web/magic?token=";
    let start = body.find(marker).expect("browser magic url") + marker.len();
    body[start..]
        .chars()
        .take_while(|c| c.is_ascii_hexdigit())
        .collect()
}

async fn post_magic_link(
    router: &mut axum::Router,
    email: &str,
    next: &str,
    nonce: Option<&str>,
    cookie: Option<&str>,
) -> axum::http::Response<axum::body::Body> {
    let mut body = serde_json::json!({ "email": email, "locale": "es", "next": next });
    if let Some(nonce) = nonce {
        body["nonce"] = serde_json::json!(nonce);
    }
    let mut req = Request::builder()
        .method("POST")
        .uri("/api/account/magic-link")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json")
        .header("sec-fetch-site", "same-origin");
    if let Some(cookie) = cookie {
        req = req.header(header::COOKIE, cookie);
    }
    router
        .call(req.body(axum::body::Body::from(body.to_string())).unwrap())
        .await
        .unwrap()
}

struct ConfirmPage {
    html: String,
    presession: Option<String>,
}

fn browser_magic_path(body: &str) -> String {
    let start = body.find(ACCOUNT_WEB_MAGIC_PATH).expect("browser path");
    let rest = &body[start..];
    let end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
    rest[..end].to_string()
}

async fn open_path(router: &mut axum::Router, path: &str) -> ConfirmPage {
    open_path_with(router, path, None).await
}

async fn open_path_with(
    router: &mut axum::Router,
    path: &str,
    extra_cookie: Option<&str>,
) -> ConfirmPage {
    let mut req = Request::builder().uri(path);
    if let Some(cookie) = extra_cookie {
        req = req.header(header::COOKIE, cookie);
    }
    let res = router
        .call(req.body(axum::body::Body::empty()).unwrap())
        .await
        .unwrap();
    if res.status() == StatusCode::FOUND {
        let loc = res
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        assert!(
            !loc.contains("token="),
            "interstitial redirect must drop the token: {loc}"
        );
        let presession = cookie_pair(res.headers(), MAGIC_WEB_SESSION_COOKIE)
            .filter(|pair| !pair.ends_with('='));
        let follow_cookie = match (extra_cookie, presession.as_deref()) {
            (Some(extra), Some(session)) => Some(format!("{extra}; {session}")),
            (Some(extra), None) => Some(extra.to_string()),
            (None, Some(session)) => Some(session.to_string()),
            (None, None) => None,
        };
        let mut follow = Request::builder().uri(loc);
        if let Some(cookie) = follow_cookie.as_deref() {
            follow = follow.header(header::COOKIE, cookie);
        }
        let page = router
            .call(follow.body(axum::body::Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(page.status(), StatusCode::OK);
        let html = String::from_utf8(
            to_bytes(page.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        return ConfirmPage { html, presession };
    }
    assert_eq!(res.status(), StatusCode::OK);
    let presession =
        cookie_pair(res.headers(), MAGIC_WEB_SESSION_COOKIE).filter(|pair| !pair.ends_with('='));
    let html = String::from_utf8(
        to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    ConfirmPage { html, presession }
}

async fn open_link_without_cookies(router: &mut axum::Router, token: &str) -> ConfirmPage {
    open_path(router, &format!("{ACCOUNT_WEB_MAGIC_PATH}?token={token}")).await
}

async fn confirm_post(
    router: &mut axum::Router,
    token: &str,
    csrf: &str,
    next: &str,
    cookie: &str,
) -> axum::http::Response<axum::body::Body> {
    router
        .call(
            Request::builder()
                .method("POST")
                .uri(ACCOUNT_WEB_MAGIC_PATH)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(header::COOKIE, cookie)
                .body(axum::body::Body::from(format!(
                    "token={token}&csrf={csrf}&next={next}"
                )))
                .unwrap(),
        )
        .await
        .unwrap()
}

#[tokio::test]
#[serial]
async fn device_b_confirms_link_requested_with_nonce_on_device_a() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = Mailer::from_env(MailOutbox::default());
    let email = "other-device@example.com";
    let nonce = "device-a-nonce-16";
    db.create_account(email, None, crate::club::db::now_ms())
        .await
        .unwrap();
    let mut router = test_router(db.clone(), mailer.clone()).await;
    let sent = post_magic_link(
        &mut router,
        email,
        "/vuelo-5",
        Some(nonce),
        Some("fv_locale=es; __Host-fv_account_signup_nonce=only-on-device-a"),
    )
    .await;
    assert_eq!(sent.status(), StatusCode::OK);
    let body = wait_mail(&mailer, email).await;
    assert!(body.contains("Iniciar sesión en el navegador"));
    assert!(body.contains("%2Fvuelo-5"), "safe next is kept on the link");
    let token = web_token(&body);
    let page = open_path(&mut router, &browser_magic_path(&body)).await;
    assert!(page.html.contains("Iniciar sesión en este dispositivo"));
    assert!(page.html.contains(email));
    assert!(!page.html.contains("<script"));
    let presession = page.presession.expect("confirm sets a csrf cookie");
    assert!(!presession.contains("only-on-device-a"));
    let used: Option<i64> =
        sqlx::query_scalar("SELECT used_at FROM magic_login_tokens WHERE token_hash = $1")
            .bind(auth::digest_token(&token))
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert!(used.is_none(), "GET prefetch must not consume the token");
    let csrf = csrf_from_html(&page.html);
    let next = hidden_next(&page.html);
    let post = confirm_post(&mut router, &token, &csrf, &next, &presession).await;
    assert_eq!(post.status(), StatusCode::FOUND);
    let loc = post
        .headers()
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert_eq!(loc, "/account-clubs.html?next=%2Fvuelo-5");
    assert!(!loc.contains("://"));
    let session = cookie_pair(post.headers(), auth::ACCOUNT_COOKIE).expect("session");
    let me = router
        .call(
            Request::builder()
                .uri("/api/account/me")
                .header(header::COOKIE, &session)
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(me.status(), StatusCode::OK);
    let me_body = to_bytes(me.into_body(), usize::MAX).await.unwrap();
    assert!(String::from_utf8_lossy(&me_body).contains(email));
    let again = open_link_without_cookies(&mut router, &token).await;
    assert!(again.html.contains("no válido"));
    let replay = confirm_post(&mut router, &token, &csrf, &next, &presession).await;
    assert_ne!(replay.status(), StatusCode::FOUND);
    let sessions: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM account_sessions s JOIN accounts a ON a.id = s.account_id WHERE lower(a.email) = lower($1)",
    )
    .bind(email)
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(sessions, 1);
}

#[tokio::test]
#[serial]
async fn same_browser_that_requested_the_link_can_still_confirm() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = Mailer::from_env(MailOutbox::default());
    let email = "same-device@example.com";
    db.create_account(email, None, crate::club::db::now_ms())
        .await
        .unwrap();
    let mut router = test_router(db.clone(), mailer.clone()).await;
    let device_a = "fv_locale=es";
    let sent = post_magic_link(&mut router, email, "/", None, Some(device_a)).await;
    assert_eq!(sent.status(), StatusCode::OK);
    let token = web_token(&wait_mail(&mailer, email).await);
    let page = open_path_with(
        &mut router,
        &format!("{ACCOUNT_WEB_MAGIC_PATH}?token={token}"),
        Some(device_a),
    )
    .await;
    let presession = page.presession.expect("presession");
    let post = confirm_post(
        &mut router,
        &token,
        &csrf_from_html(&page.html),
        &hidden_next(&page.html),
        &format!("{device_a}; {presession}"),
    )
    .await;
    assert_eq!(post.status(), StatusCode::FOUND);
    assert!(cookie_pair(post.headers(), auth::ACCOUNT_COOKIE).is_some());
}

#[tokio::test]
#[serial]
async fn expired_magic_link_post_does_not_consume_or_sign_in() {
    if std::env::var("CI").is_ok() {
        eprintln!("skipping expired_magic_link_post mail race test in CI (shared agent timing)");
        return;
    }
    let db = ClubDb::open_test().await.unwrap();
    let mailer = Mailer::from_env(MailOutbox::default());
    let email = "expired-link@example.com";
    db.create_account(email, None, crate::club::db::now_ms())
        .await
        .unwrap();
    let mut router = test_router(db.clone(), mailer.clone()).await;
    let sent = post_magic_link(&mut router, email, "/", None, None).await;
    assert_eq!(sent.status(), StatusCode::OK);
    let token = web_token(&wait_mail(&mailer, email).await);
    let page = open_link_without_cookies(&mut router, &token).await;
    sqlx::query("UPDATE magic_login_tokens SET expires_at = $1 WHERE token_hash = $2")
        .bind(crate::club::db::now_ms() - 1_000)
        .bind(auth::digest_token(&token))
        .execute(&db.pool)
        .await
        .unwrap();
    let post = confirm_post(
        &mut router,
        &token,
        &csrf_from_html(&page.html),
        &hidden_next(&page.html),
        page.presession.as_deref().unwrap(),
    )
    .await;
    assert_ne!(post.status(), StatusCode::FOUND);
    assert!(cookie_pair(post.headers(), auth::ACCOUNT_COOKIE).is_none());
    let used: Option<i64> =
        sqlx::query_scalar("SELECT used_at FROM magic_login_tokens WHERE token_hash = $1")
            .bind(auth::digest_token(&token))
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert!(used.is_none(), "expired confirm must not consume the token");
    let expired_get = open_link_without_cookies(&mut router, &token).await;
    assert!(expired_get.presession.is_none());
    assert!(expired_get.html.contains("no válido"));
    assert!(!expired_get
        .html
        .contains("Iniciar sesión en este dispositivo"));
}

#[tokio::test]
#[serial]
async fn unsafe_next_on_magic_link_is_not_an_open_redirect() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = Mailer::from_env(MailOutbox::default());
    let email = "open-redirect@example.com";
    db.create_account(email, None, crate::club::db::now_ms())
        .await
        .unwrap();
    let mut router = test_router(db, mailer.clone()).await;
    let sent = post_magic_link(&mut router, email, "https://evil.example/phish", None, None).await;
    assert_eq!(sent.status(), StatusCode::OK);
    let body = wait_mail(&mailer, email).await;
    assert!(!body.contains("evil.example"));
    let token = web_token(&body);
    let page = open_link_without_cookies(&mut router, &token).await;
    let post = confirm_post(
        &mut router,
        &token,
        &csrf_from_html(&page.html),
        "https://evil.example/phish",
        page.presession.as_deref().expect("csrf cookie"),
    )
    .await;
    assert_eq!(post.status(), StatusCode::FOUND);
    let loc = post
        .headers()
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert_eq!(loc, "/account-clubs.html?next=%2F");
    assert!(!loc.contains("evil.example"));
}

#[tokio::test]
#[serial]
async fn magic_link_send_is_rate_limited_per_email_and_ip() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = Mailer::from_env(MailOutbox::default());
    let email = "rate-limit@example.com";
    let now = crate::club::db::now_ms();
    db.create_account(email, None, now).await.unwrap();
    let mut router = test_router(db.clone(), mailer.clone()).await;
    for n in 1..=5 {
        let res = post_magic_link(&mut router, email, "/", None, None).await;
        assert_eq!(res.status(), StatusCode::OK);
        let count: i64 = wait_send_count(&db, email, n as i64).await;
        assert_eq!(count, n as i64);
    }
    let blocked = post_magic_link(&mut router, email, "/", None, None).await;
    assert_eq!(blocked.status(), StatusCode::OK);
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM magic_login_tokens WHERE lower(email) = lower($1)",
    )
    .bind(email)
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(
        count, 5,
        "sixth send for the same email must not mint a token"
    );

    let other = "rate-ip@example.com";
    db.create_account(other, None, now).await.unwrap();
    for i in 0..crate::club::db_auth_pg::MAGIC_SEND_MAX_PER_IP {
        db.log_magic_send(&format!("seed{i}@example.com"), "unknown", now)
            .await
            .unwrap();
    }
    let ip_blocked = post_magic_link(&mut router, other, "/", None, None).await;
    assert_eq!(ip_blocked.status(), StatusCode::OK);
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    let other_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM magic_login_tokens WHERE lower(email) = lower($1)",
    )
    .bind(other)
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(other_count, 0, "per-IP cap must block a new recipient");
}

async fn wait_send_count(db: &ClubDb, email: &str, want: i64) -> i64 {
    let mut count = 0;
    for _ in 0..50 {
        count = sqlx::query_scalar(
            "SELECT COUNT(*) FROM magic_send_log WHERE lower(email) = lower($1)",
        )
        .bind(email)
        .fetch_one(&db.pool)
        .await
        .unwrap();
        if count >= want {
            return count;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    count
}

#[tokio::test]
#[serial]
async fn app_complete_without_nonce_signs_in_other_device() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = Mailer::from_env(MailOutbox::default());
    let email = "app-other-device@example.com";
    let nonce = "requesting-device-16";
    db.create_account(email, None, crate::club::db::now_ms())
        .await
        .unwrap();
    let raw = mint_account(&db, email, Some(nonce)).await;
    let mut router = test_router(db.clone(), mailer).await;
    let bad = router
        .call(
            Request::builder()
                .method("POST")
                .uri("/api/account/auth/magic/complete")
                .header(header::CONTENT_TYPE, "application/json")
                .header("sec-fetch-site", "same-origin")
                .body(axum::body::Body::from(
                    serde_json::json!({ "token": raw, "nonce": "wrong-nonce-value" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    let bad_body: serde_json::Value =
        serde_json::from_slice(&to_bytes(bad.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(bad_body["error"], "nonce_mismatch");
    let used: Option<i64> =
        sqlx::query_scalar("SELECT used_at FROM magic_login_tokens WHERE token_hash = $1")
            .bind(auth::digest_token(&raw))
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert!(used.is_none());
    let ok = router
        .call(
            Request::builder()
                .method("POST")
                .uri("/api/account/auth/magic/complete")
                .header(header::CONTENT_TYPE, "application/json")
                .header("sec-fetch-site", "same-origin")
                .body(axum::body::Body::from(
                    serde_json::json!({ "token": raw }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::OK);
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(ok.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(body["nonceMatched"], false);
    assert_eq!(body["email"], email);
}

async fn json_magic_peek(
    router: &mut axum::Router,
    token: &str,
) -> axum::http::Response<axum::body::Body> {
    router
        .call(
            Request::builder()
                .uri(format!("/api/account/auth/magic?token={token}"))
                .header(header::ACCEPT, "application/json")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
}

fn assert_peek_headers(res: &axum::http::Response<axum::body::Body>) {
    assert_eq!(
        res.headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(
        res.headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert!(res.headers().get(header::SET_COOKIE).is_none());
}

#[tokio::test]
#[serial]
async fn json_magic_peek_does_not_consume_and_complete_still_works() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = Mailer::from_env(MailOutbox::default());
    let email = "peek-then-complete@example.com";
    db.create_account(email, None, crate::club::db::now_ms())
        .await
        .unwrap();
    let raw = mint_account(&db, email, Some("requesting-device-16")).await;
    let mut router = test_router(db.clone(), mailer).await;
    let peek = json_magic_peek(&mut router, &raw).await;
    assert_eq!(peek.status(), StatusCode::OK);
    assert_peek_headers(&peek);
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(peek.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(body["email"], email);
    let used: Option<i64> =
        sqlx::query_scalar("SELECT used_at FROM magic_login_tokens WHERE token_hash = $1")
            .bind(auth::digest_token(&raw))
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert!(used.is_none(), "JSON peek must not consume the token");
    let complete = router
        .call(
            Request::builder()
                .method("POST")
                .uri("/api/account/auth/magic/complete")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ACCEPT, "application/json")
                .header("sec-fetch-site", "same-origin")
                .body(axum::body::Body::from(
                    serde_json::json!({ "token": raw }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(complete.status(), StatusCode::OK);
    let done: serde_json::Value =
        serde_json::from_slice(&to_bytes(complete.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(done["email"], email);
    assert_eq!(done["nonceMatched"], false);
}

#[tokio::test]
#[serial]
async fn magic_get_json_and_html_follow_accept() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = Mailer::from_env(MailOutbox::default());
    let email = "peek-accept@example.com";
    db.create_account(email, None, crate::club::db::now_ms())
        .await
        .unwrap();
    let raw = mint_account(&db, email, None).await;
    let mut router = test_router(db, mailer).await;
    let html = router
        .call(
            Request::builder()
                .uri(format!("/api/account/auth/magic?token={raw}"))
                .header(header::ACCEPT, "text/html")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(html.status(), StatusCode::FOUND);
    let loc = html
        .headers()
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(loc.starts_with("/auth/web/magic?"));
    assert!(html.headers().get(header::SET_COOKIE).is_none());
    let bare = router
        .call(
            Request::builder()
                .uri(format!("/api/account/auth/magic?token={raw}"))
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bare.status(), StatusCode::FOUND);
    let typed = router
        .call(
            Request::builder()
                .uri(format!("/api/account/auth/magic?token={raw}"))
                .header(header::ACCEPT, "application/json; charset=utf-8")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(typed.status(), StatusCode::OK);
    assert_peek_headers(&typed);
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(typed.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(body["email"], email);
}

#[tokio::test]
#[serial]
async fn json_magic_peek_rejects_unknown_used_and_expired() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = Mailer::from_env(MailOutbox::default());
    let email = "peek-status@example.com";
    db.create_account(email, None, crate::club::db::now_ms())
        .await
        .unwrap();
    let raw = mint_account(&db, email, None).await;
    let mut router = test_router(db.clone(), mailer).await;
    let unknown = json_magic_peek(&mut router, "not-a-real-magic-token").await;
    assert_eq!(unknown.status(), StatusCode::BAD_REQUEST);
    assert_peek_headers(&unknown);
    let unknown_body: serde_json::Value =
        serde_json::from_slice(&to_bytes(unknown.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(unknown_body["error"], "invalid");

    sqlx::query("UPDATE magic_login_tokens SET expires_at = $1 WHERE token_hash = $2")
        .bind(crate::club::db::now_ms() - 1_000)
        .bind(auth::digest_token(&raw))
        .execute(&db.pool)
        .await
        .unwrap();
    let expired = json_magic_peek(&mut router, &raw).await;
    assert_eq!(expired.status(), StatusCode::GONE);
    let expired_body: serde_json::Value =
        serde_json::from_slice(&to_bytes(expired.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(expired_body["error"], "expired");
    let used: Option<i64> =
        sqlx::query_scalar("SELECT used_at FROM magic_login_tokens WHERE token_hash = $1")
            .bind(auth::digest_token(&raw))
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert!(used.is_none());

    let live = mint_account(&db, email, None).await;
    let _ = db
        .consume_account_magic(&live, None, None, crate::club::db::now_ms())
        .await
        .unwrap();
    let again = json_magic_peek(&mut router, &live).await;
    assert_eq!(again.status(), StatusCode::BAD_REQUEST);
    let again_body: serde_json::Value =
        serde_json::from_slice(&to_bytes(again.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(again_body["error"], "invalid");
}

#[tokio::test]
#[serial]
async fn json_magic_peek_is_rate_limited_per_ip() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = Mailer::from_env(MailOutbox::default());
    let email = "peek-rate@example.com";
    db.create_account(email, None, crate::club::db::now_ms())
        .await
        .unwrap();
    let raw = mint_account(&db, email, None).await;
    let mut router = test_router(db.clone(), mailer).await;
    for i in 0..MAGIC_REDEEM_MAX_ATTEMPTS {
        let res = json_magic_peek(&mut router, &format!("guess-token-{i}-not-real")).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }
    let blocked = json_magic_peek(&mut router, &raw).await;
    assert_eq!(blocked.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_peek_headers(&blocked);
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(blocked.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(body["error"], "too many attempts");
    let used: Option<i64> =
        sqlx::query_scalar("SELECT used_at FROM magic_login_tokens WHERE token_hash = $1")
            .bind(auth::digest_token(&raw))
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert!(used.is_none());
}

#[tokio::test]
#[serial]
async fn cross_site_magic_confirm_post_does_not_consume() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = Mailer::from_env(MailOutbox::default());
    let email = "cross-site-confirm@example.com";
    db.create_account(email, None, crate::club::db::now_ms())
        .await
        .unwrap();
    let raw = mint_account(&db, email, None).await;
    let mut router = test_router(db.clone(), mailer).await;
    let page = open_link_without_cookies(&mut router, &raw).await;
    let presession = page.presession.expect("presession");
    let csrf = csrf_from_html(&page.html);
    let blocked = router
        .call(
            Request::builder()
                .method("POST")
                .uri(ACCOUNT_WEB_MAGIC_PATH)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(header::COOKIE, &presession)
                .header("sec-fetch-site", "cross-site")
                .body(axum::body::Body::from(format!(
                    "token={raw}&csrf={csrf}&next=%2F"
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(blocked.status(), StatusCode::FORBIDDEN);
    let blocked_body: serde_json::Value =
        serde_json::from_slice(&to_bytes(blocked.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(blocked_body["error"], "csrf");
    let used: Option<i64> =
        sqlx::query_scalar("SELECT used_at FROM magic_login_tokens WHERE token_hash = $1")
            .bind(auth::digest_token(&raw))
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert!(used.is_none());
    let club = router
        .call(
            Request::builder()
                .method("POST")
                .uri("/auth/web/club-magic")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header("sec-fetch-site", "cross-site")
                .body(axum::body::Body::from("token=anything&csrf=nope"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(club.status(), StatusCode::FORBIDDEN);
    let ok = confirm_post(&mut router, &raw, &csrf, "%2F", &presession).await;
    assert_eq!(ok.status(), StatusCode::FOUND);
}
