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
        account_magic_redeem_throttle: LoginThrottle::with_policy(OverflowPolicy::RejectNew),
        club_magic_redeem_throttle: LoginThrottle::with_policy(OverflowPolicy::RejectNew),
        mailer,
        webauthn: None,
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
    assert_eq!(res.status(), StatusCode::OK);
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
    assert!(body.contains("Abrir en el navegador"));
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
    let get = router
        .call(
            Request::builder()
                .uri(format!("{ACCOUNT_WEB_MAGIC_PATH}?token={raw}"))
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let cookie = get
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .find_map(|v| v.to_str().ok())
        .and_then(|s| s.split(';').next())
        .unwrap_or("")
        .to_string();
    let html = to_bytes(get.into_body(), usize::MAX).await.unwrap();
    let html = String::from_utf8_lossy(&html);
    let csrf = html
        .split("name=\"csrf\" value=\"")
        .nth(1)
        .and_then(|r| r.split('"').next())
        .expect("csrf");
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
async fn nonce_bound_refused_on_web_without_consume_app_still_works() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = Mailer::from_env(MailOutbox::default());
    let email = "bound-web@test";
    let nonce = "client-nonce-16ch";
    db.create_account(email, None, crate::club::db::now_ms())
        .await
        .unwrap();
    let raw = mint_account(&db, email, Some(nonce)).await;
    let mut router = test_router(db.clone(), mailer).await;
    let get = router
        .call(
            Request::builder()
                .uri(format!("{ACCOUNT_WEB_MAGIC_PATH}?token={raw}"))
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(get.status(), StatusCode::OK);
    let body = to_bytes(get.into_body(), usize::MAX).await.unwrap();
    assert!(String::from_utf8_lossy(&body).contains("para la app"));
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
    let get = router
        .call(
            Request::builder()
                .uri(format!("{ACCOUNT_WEB_MAGIC_PATH}?token={raw}"))
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = to_bytes(get.into_body(), usize::MAX).await.unwrap();
    assert!(String::from_utf8_lossy(&body).contains("no válido"));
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
    let res = router
        .call(
            Request::builder()
                .uri(format!("{ACCOUNT_WEB_MAGIC_PATH}?token={raw}"))
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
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
    let has_presession = res
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .any(|c| c.to_str().unwrap_or("").contains(MAGIC_WEB_SESSION_COOKIE));
    let csp = res
        .headers()
        .get(header::CONTENT_SECURITY_POLICY)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let body = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    let html = String::from_utf8_lossy(&body);
    assert!(html.contains(email));
    assert!(
        csp.contains("'nonce-"),
        "CSP must carry a script nonce: {csp}"
    );
    assert!(html.contains("<script nonce="));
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
        !mail_body.contains("/auth/web/magic"),
        "app-bound signup must not advertise browser link"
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
    let get = router
        .call(
            Request::builder()
                .uri(format!("{ACCOUNT_WEB_MAGIC_PATH}?token={token}"))
                .header(header::ACCEPT, "text/html")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(get.status(), StatusCode::OK);
    let presession_cookie = get
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .find_map(|c| c.to_str().ok())
        .map(String::from)
        .expect("presession");
    let csrf = {
        let html = to_bytes(get.into_body(), usize::MAX).await.unwrap();
        let text = String::from_utf8_lossy(&html);
        let needle = r#"name="csrf" value=""#;
        let start = text.find(needle).expect("csrf input") + needle.len();
        let end = text[start..].find('"').expect("csrf end");
        text[start..start + end].to_string()
    };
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
