//! Forgotten-password recovery: generic responses, limits, hashed tokens, redemption.

use crate::club::auth::{self, new_id};
use crate::club::db::{now_ms, ClubDb, LoginError};
use crate::club::db_account::{
    AccountSignupError, PASSWORD_RESET_LOG_CAP, PASSWORD_RESET_MAX_PER_EMAIL,
    PASSWORD_RESET_MAX_PER_IP, PASSWORD_RESET_PURPOSE, PASSWORD_RESET_WINDOW_MS,
};
use crate::club::mail::{MailConfig, MailOutbox, Mailer};
use crate::club::password_reset::{REQUEST_API_PATH, RESET_PATH};
use crate::html_csp::{HTML_STRICT_CSP, SENSITIVE_REFERRER_POLICY};
use crate::{
    auth::Auth, build_router, device_auth::DeviceAuth, live::LiveEngine, store::Store, AppState,
    LoginThrottle, OverflowPolicy,
};
use axum::body::to_bytes;
use axum::extract::ConnectInfo;
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::Router;
use serial_test::serial;
use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::Arc;
use tower::Service;

fn test_mailer() -> Mailer {
    Mailer::from_config(
        MailConfig {
            smtp_host: None,
            smtp_port: 25,
            smtp_password: None,
            smtp_from: "noreply@example.com".into(),
            public_url: "https://flight.example.com".into(),
            postal_public_key_pem: None,
        },
        MailOutbox::default(),
    )
}

async fn test_router(db: ClubDb, mailer: Mailer) -> Router {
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
        webauthn: None,
        sse_limiter: Arc::new(crate::club::sse_limit::SseLimiter::default()),
        superadmin_emails: HashSet::new(),
        distress_throttle: LoginThrottle::with_max_keys(4096),
        web_push: None,
    };
    // Keep the temp dir alive for the router.
    std::mem::forget(dir);
    build_router(state)
}

async fn password_account(db: &ClubDb, email: &str, password: &str) -> String {
    let now = now_ms();
    let id = db.create_account(email, None, now).await.unwrap();
    let hash = auth::hash_password(password).unwrap();
    sqlx::query("UPDATE accounts SET email_verified_at = $1, password_hash = $2 WHERE id = $3")
        .bind(now)
        .bind(&hash)
        .bind(&id)
        .execute(&db.pool)
        .await
        .unwrap();
    id
}

fn json_request(email: &str, peer: Option<SocketAddr>) -> Request<axum::body::Body> {
    let mut req = Request::builder()
        .method("POST")
        .uri(REQUEST_API_PATH)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::HOST, "flight.example.com")
        .body(axum::body::Body::from(format!(r#"{{"email":"{email}"}}"#)))
        .unwrap();
    if let Some(addr) = peer {
        req.extensions_mut().insert(ConnectInfo(addr));
    }
    req
}

async fn text_of(res: axum::response::Response) -> (StatusCode, HeaderMap, String) {
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = to_bytes(res.into_body(), 256 * 1024).await.unwrap();
    (status, headers, String::from_utf8(bytes.to_vec()).unwrap())
}

fn cookie_pair(headers: &HeaderMap, name: &str) -> Option<String> {
    let prefix = format!("{name}=");
    headers
        .get_all(header::SET_COOKIE)
        .iter()
        .find_map(|value| {
            let raw = value.to_str().ok()?;
            let rest = raw.strip_prefix(&prefix)?;
            Some(rest.split(';').next().unwrap_or("").to_string())
        })
}

fn csrf_from(html: &str) -> String {
    let marker = r#"name="csrf" value=""#;
    let start = html.find(marker).expect("csrf field") + marker.len();
    html[start..].split('"').next().unwrap().to_string()
}

fn token_from_mail(body: &str) -> String {
    let marker = "token=";
    let start = body.find(marker).expect("token in mail") + marker.len();
    body[start..]
        .chars()
        .take_while(|c| c.is_ascii_hexdigit())
        .collect()
}

fn mail_for(mailer: &Mailer, email: &str) -> Option<(String, String)> {
    mailer
        .captured()
        .into_iter()
        .rev()
        .find_map(|mail| (mail.to.eq_ignore_ascii_case(email)).then_some((mail.subject, mail.body)))
}

fn assert_sensitive_headers(headers: &HeaderMap) {
    assert_eq!(
        headers
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(
        headers
            .get(header::REFERRER_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some(SENSITIVE_REFERRER_POLICY)
    );
    assert_eq!(
        headers
            .get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some(HTML_STRICT_CSP.trim())
    );
}

fn assert_no_inline_style_or_script(html: &str) {
    let lower = html.to_ascii_lowercase();
    assert!(!lower.contains("<script"));
    assert!(!lower.contains("<style"));
    assert!(!lower.contains("style="));
}

async fn used_at(db: &ClubDb, raw: &str) -> Option<i64> {
    sqlx::query_scalar("SELECT used_at FROM magic_login_tokens WHERE token_hash = $1")
        .bind(auth::digest_token(raw))
        .fetch_optional(&db.pool)
        .await
        .unwrap()
        .flatten()
}

async fn open_confirm(router: &mut Router, raw: &str) -> (String, String) {
    let res = router
        .call(
            Request::builder()
                .uri(format!("{RESET_PATH}?token={raw}"))
                .header(header::HOST, "flight.example.com")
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
        .unwrap()
        .to_string();
    assert_eq!(loc, RESET_PATH);
    assert!(!loc.contains(raw));
    assert_sensitive_headers(res.headers());
    let cookie = cookie_pair(res.headers(), "__Host-fv_pwreset").expect("presession");
    let follow = router
        .call(
            Request::builder()
                .uri(RESET_PATH)
                .header(header::HOST, "flight.example.com")
                .header(header::COOKIE, format!("__Host-fv_pwreset={cookie}"))
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let (status, headers, html) = text_of(follow).await;
    assert_eq!(status, StatusCode::OK);
    assert_sensitive_headers(&headers);
    assert!(
        !html.contains(raw),
        "raw token must not be in the confirm page"
    );
    assert!(!html.contains("name=\"token\""));
    assert_no_inline_style_or_script(&html);
    (cookie, html)
}

async fn post_confirm(
    router: &mut Router,
    cookie: &str,
    csrf: &str,
    password: &str,
    extra: &[(&str, &str)],
) -> (StatusCode, HeaderMap, String) {
    let body = format!("csrf={csrf}&password={password}");
    let mut builder = Request::builder()
        .method("POST")
        .uri(RESET_PATH)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::HOST, "flight.example.com")
        .header(header::COOKIE, format!("__Host-fv_pwreset={cookie}"));
    for (name, value) in extra {
        builder = builder.header(*name, *value);
    }
    let res = router
        .call(builder.body(axum::body::Body::from(body)).unwrap())
        .await
        .unwrap();
    text_of(res).await
}

#[tokio::test]
#[serial]
async fn password_reset_generic_response_existing_and_missing() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = test_mailer();
    let probe = mailer.clone();
    let existing = "reset-exists@example.com";
    password_account(&db, existing, "oldpassword1").await;
    let bare = db
        .create_account("reset-nopw@example.com", None, now_ms())
        .await
        .unwrap();
    sqlx::query("UPDATE accounts SET email_verified_at = $1 WHERE id = $2")
        .bind(now_ms())
        .bind(&bare)
        .execute(&db.pool)
        .await
        .unwrap();
    let unverified = db
        .create_account("reset-unverified@example.com", None, now_ms())
        .await
        .unwrap();
    sqlx::query("UPDATE accounts SET password_hash = $1 WHERE id = $2")
        .bind(auth::hash_password("oldpassword1").unwrap())
        .bind(&unverified)
        .execute(&db.pool)
        .await
        .unwrap();
    let mut router = test_router(db.clone(), mailer).await;

    let (status_a, headers_a, body_a) =
        text_of(router.call(json_request(existing, None)).await.unwrap()).await;
    let (status_b, headers_b, body_b) = text_of(
        router
            .call(json_request("missing-reset@example.com", None))
            .await
            .unwrap(),
    )
    .await;
    let (status_c, _, body_c) = text_of(
        router
            .call(json_request("reset-nopw@example.com", None))
            .await
            .unwrap(),
    )
    .await;
    let (status_d, _, body_d) = text_of(
        router
            .call(json_request("reset-unverified@example.com", None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status_a, StatusCode::OK);
    assert_eq!(status_b, status_a);
    assert_eq!(status_c, status_a);
    assert_eq!(status_d, status_a);
    assert_eq!(body_a, body_b);
    assert_eq!(body_a, body_c);
    assert_eq!(body_a, body_d);
    assert!(body_a.contains("Revisa tu correo."));
    assert!(!body_a.contains(existing));
    assert!(!body_a.contains("missing-reset@example.com"));
    assert!(headers_a.get(header::SET_COOKIE).is_none());
    assert!(headers_b.get(header::SET_COOKIE).is_none());
    assert_sensitive_headers(&headers_a);
    assert_eq!(
        headers_a
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        headers_b
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
    );

    let sent = mail_for(&probe, existing).expect("reset mail");
    assert_eq!(sent.0, "Elige una nueva contraseña");
    assert!(mail_for(&probe, "missing-reset@example.com").is_none());
    assert!(mail_for(&probe, "reset-nopw@example.com").is_none());
    assert!(mail_for(&probe, "reset-unverified@example.com").is_none());

    let form = router
        .call(
            Request::builder()
                .method("POST")
                .uri(REQUEST_API_PATH)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(header::HOST, "flight.example.com")
                .body(axum::body::Body::from("email=nobody-form%40example.com"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(form.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        form.headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some("/recuperar?enviado=1")
    );
    let page = router
        .call(
            Request::builder()
                .uri("/recuperar?enviado=1")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let (page_status, page_headers, html) = text_of(page).await;
    assert_eq!(page_status, StatusCode::OK);
    assert!(html.contains("Revisa tu correo."));
    assert!(html.contains(r#"href="/recuperar""#) || html.contains("id=\"email\""));
    assert_no_inline_style_or_script(&html);
    assert_sensitive_headers(&page_headers);
    assert!(mail_for(&probe, "nobody-form@example.com").is_none());
}

#[tokio::test]
#[serial]
async fn password_reset_rate_limit_email_ip_and_cap() {
    let db = ClubDb::open_test().await.unwrap();
    let now = now_ms();
    let email = "limit-reset@example.com";
    password_account(&db, email, "oldpassword1").await;
    let mailer = test_mailer();
    let mut router = test_router(db.clone(), mailer).await;

    let (ok_status, _, ok_body) =
        text_of(router.call(json_request(email, None)).await.unwrap()).await;
    assert_eq!(ok_status, StatusCode::OK);
    for _ in 0..(PASSWORD_RESET_MAX_PER_EMAIL - 1) {
        assert!(db
            .reserve_password_reset_send(email, "unknown", now)
            .await
            .unwrap()
            .is_none());
    }
    let (limited, limited_headers, limited_body) =
        text_of(router.call(json_request(email, None)).await.unwrap()).await;
    assert_eq!(limited, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited_body, r#"{"error":"too many attempts"}"#);
    assert!(limited_headers.get(header::RETRY_AFTER).is_some());
    assert_ne!(limited_body, ok_body);

    let other = router
        .call(json_request("other-limit@example.com", None))
        .await
        .unwrap();
    let (other_status, _, other_body) = text_of(other).await;
    assert_eq!(other_status, StatusCode::OK);
    assert_eq!(other_body, ok_body);

    let ip = "198.51.100.40";
    let peer = SocketAddr::from(([198, 51, 100, 40], 9));
    for i in 0..PASSWORD_RESET_MAX_PER_IP {
        assert!(db
            .reserve_password_reset_send(&format!("ip-bucket-{i}@example.com"), ip, now)
            .await
            .unwrap()
            .is_none());
    }
    let (ip_status, _, ip_body) = text_of(
        router
            .call(json_request("fresh-ip@example.com", Some(peer)))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(ip_status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(ip_body, limited_body);

    for _ in 0..PASSWORD_RESET_MAX_PER_EMAIL {
        assert!(db
            .reserve_password_reset_send("User@Example.com", "203.0.113.12", now)
            .await
            .unwrap()
            .is_none());
    }
    assert!(db
        .reserve_password_reset_send("user@example.com", "203.0.113.12", now)
        .await
        .unwrap()
        .is_some());

    sqlx::query(
        "INSERT INTO password_reset_send_log (email, ip, ts)
         SELECT 'cap-' || g || '@example.com', '203.0.113.10', $1
         FROM generate_series(1::bigint, $2) AS g",
    )
    .bind(now)
    .bind(PASSWORD_RESET_LOG_CAP)
    .execute(&db.pool)
    .await
    .unwrap();
    assert!(db
        .reserve_password_reset_send("cap-next@example.com", "203.0.113.99", now)
        .await
        .unwrap()
        .is_some());

    let old_ts = now - PASSWORD_RESET_WINDOW_MS - 5_000;
    sqlx::query("DELETE FROM password_reset_send_log")
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO password_reset_send_log (email, ip, ts) VALUES ('stale@example.com', '203.0.113.11', $1)",
    )
    .bind(old_ts)
    .execute(&db.pool)
    .await
    .unwrap();
    assert!(db
        .reserve_password_reset_send("stale@example.com", "203.0.113.11", now)
        .await
        .unwrap()
        .is_none());
    let stale: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM password_reset_send_log WHERE ts = $1")
            .bind(old_ts)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(stale, 0);
}

#[tokio::test]
#[serial]
async fn password_reset_stores_sha256_only() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = test_mailer();
    let probe = mailer.clone();
    let email = "hash-reset@example.com";
    password_account(&db, email, "oldpassword1").await;
    let mut router = test_router(db.clone(), mailer).await;
    let (status, _, _) = text_of(router.call(json_request(email, None)).await.unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    let (_subject, body) = mail_for(&probe, email).unwrap();
    let token = token_from_mail(&body);
    assert_eq!(token.len(), 64);
    assert_eq!(hex::decode(&token).unwrap().len(), 32);
    let stored: String = sqlx::query_scalar(
        "SELECT token_hash FROM magic_login_tokens WHERE purpose = $1 AND used_at IS NULL",
    )
    .bind(PASSWORD_RESET_PURPOSE)
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(stored, auth::digest_token(&token));
    assert_ne!(stored, token);
    let leaked: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM magic_login_tokens
         WHERE token_hash = $1 OR id = $1 OR email = $1",
    )
    .bind(&token)
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(leaked, 0);
}

#[tokio::test]
#[serial]
async fn password_reset_expired_token_rejected() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = test_mailer();
    let probe = mailer.clone();
    let email = "expired-reset@example.com";
    let id = password_account(&db, email, "oldpassword1").await;
    let mut router = test_router(db.clone(), mailer).await;
    text_of(router.call(json_request(email, None)).await.unwrap()).await;
    let token = token_from_mail(&mail_for(&probe, email).unwrap().1);
    let before: String = sqlx::query_scalar("SELECT password_hash FROM accounts WHERE id = $1")
        .bind(&id)
        .fetch_one(&db.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE magic_login_tokens SET expires_at = $1 WHERE token_hash = $2")
        .bind(now_ms() - 1_000)
        .bind(auth::digest_token(&token))
        .execute(&db.pool)
        .await
        .unwrap();
    let res = router
        .call(
            Request::builder()
                .uri(format!("{RESET_PATH}?token={token}"))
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
        .unwrap();
    assert_eq!(loc, RESET_PATH);
    assert!(!loc.contains(&token));
    assert!(used_at(&db, &token).await.is_none());
    let after: String = sqlx::query_scalar("SELECT password_hash FROM accounts WHERE id = $1")
        .bind(&id)
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(after, before);
}

#[tokio::test]
#[serial]
async fn password_reset_single_use_and_new_request_invalidates_older() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = test_mailer();
    let probe = mailer.clone();
    let email = "once-reset@example.com";
    password_account(&db, email, "oldpassword1").await;
    let mut router = test_router(db.clone(), mailer).await;
    text_of(router.call(json_request(email, None)).await.unwrap()).await;
    let first = token_from_mail(&mail_for(&probe, email).unwrap().1);
    text_of(router.call(json_request(email, None)).await.unwrap()).await;
    let mails: Vec<_> = probe
        .captured()
        .into_iter()
        .filter(|m| m.to.eq_ignore_ascii_case(email))
        .collect();
    assert_eq!(mails.len(), 2);
    let second = token_from_mail(&mails[1].body);
    assert_ne!(first, second);
    assert!(used_at(&db, &first).await.is_some());
    assert!(used_at(&db, &second).await.is_none());

    let stale = router
        .call(
            Request::builder()
                .uri(format!("{RESET_PATH}?token={first}"))
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stale.status(), StatusCode::FOUND);
    assert!(cookie_pair(stale.headers(), "__Host-fv_pwreset")
        .unwrap_or_default()
        .is_empty());

    let (cookie, html) = open_confirm(&mut router, &second).await;
    let csrf = csrf_from(&html);
    let (status, _, page) = post_confirm(&mut router, &cookie, &csrf, "newpassword1", &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("Tu contraseña cambió"));
    assert!(used_at(&db, &second).await.is_some());

    let (again_status, _, again) =
        post_confirm(&mut router, &cookie, &csrf, "anotherpass1", &[]).await;
    assert_eq!(again_status, StatusCode::OK);
    assert!(again.contains("Enlace no válido"));
    assert!(db
        .account_login_password(email, "newpassword1", now_ms(), "203.0.113.8")
        .await
        .is_ok());
    assert!(matches!(
        db.account_login_password(email, "anotherpass1", now_ms(), "203.0.113.8")
            .await,
        Err(LoginError::Invalid)
    ));
}

#[tokio::test]
#[serial]
async fn password_reset_csrf_origin_and_content_type_rejected() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = test_mailer();
    let probe = mailer.clone();
    let email = "csrf-reset@example.com";
    password_account(&db, email, "oldpassword1").await;
    let mut router = test_router(db.clone(), mailer).await;

    let cross = router
        .call(
            Request::builder()
                .method("POST")
                .uri(REQUEST_API_PATH)
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::HOST, "flight.example.com")
                .header("sec-fetch-site", "cross-site")
                .body(axum::body::Body::from(format!(r#"{{"email":"{email}"}}"#)))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cross.status(), StatusCode::FORBIDDEN);
    let origin = router
        .call(
            Request::builder()
                .method("POST")
                .uri(REQUEST_API_PATH)
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::HOST, "flight.example.com")
                .header(header::ORIGIN, "https://evil.example")
                .body(axum::body::Body::from(format!(r#"{{"email":"{email}"}}"#)))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(origin.status(), StatusCode::FORBIDDEN);
    assert!(mail_for(&probe, email).is_none());

    text_of(router.call(json_request(email, None)).await.unwrap()).await;
    let token = token_from_mail(&mail_for(&probe, email).unwrap().1);
    let (cookie, html) = open_confirm(&mut router, &token).await;
    let csrf = csrf_from(&html);

    let (bad_csrf_status, _, bad_csrf) = post_confirm(
        &mut router,
        &cookie,
        "not-the-csrf-value",
        "newpassword1",
        &[],
    )
    .await;
    assert_eq!(bad_csrf_status, StatusCode::OK);
    assert!(bad_csrf.contains("Enlace no válido"));
    assert!(used_at(&db, &token).await.is_none());

    let (cross_status, _, _) = post_confirm(
        &mut router,
        &cookie,
        &csrf,
        "newpassword1",
        &[("sec-fetch-site", "cross-site")],
    )
    .await;
    assert_eq!(cross_status, StatusCode::FORBIDDEN);
    assert!(used_at(&db, &token).await.is_none());

    let plain = router
        .call(
            Request::builder()
                .method("POST")
                .uri(RESET_PATH)
                .header(header::CONTENT_TYPE, "text/plain")
                .header(header::HOST, "flight.example.com")
                .header(header::COOKIE, format!("__Host-fv_pwreset={cookie}"))
                .body(axum::body::Body::from(format!(
                    "csrf={csrf}&password=newpassword1"
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    let (plain_status, _, plain_body) = text_of(plain).await;
    assert_eq!(plain_status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert!(plain_body.contains("unsupported media type"));
    assert!(used_at(&db, &token).await.is_none());
}

#[tokio::test]
#[serial]
async fn password_reset_get_strips_token_from_url() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = test_mailer();
    let probe = mailer.clone();
    let email = "strip-reset@example.com";
    password_account(&db, email, "oldpassword1").await;
    let mut router = test_router(db.clone(), mailer).await;
    text_of(router.call(json_request(email, None)).await.unwrap()).await;
    let token = token_from_mail(&mail_for(&probe, email).unwrap().1);
    assert!(mail_for(&probe, email)
        .unwrap()
        .1
        .contains("https://flight.example.com/auth/web/password-reset?token="));
    let (cookie, html) = open_confirm(&mut router, &token).await;
    assert!(!cookie.is_empty());
    assert!(html.contains("Elige una nueva contraseña"));
    assert!(html.contains(r#"href="/password-reset.css""#));
    assert!(used_at(&db, &token).await.is_none());
}

#[tokio::test]
#[serial]
async fn password_reset_rejects_weak_and_common_passwords() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = test_mailer();
    let probe = mailer.clone();
    let email = "weak-reset@example.com";
    let id = password_account(&db, email, "oldpassword1").await;
    let before: String = sqlx::query_scalar("SELECT password_hash FROM accounts WHERE id = $1")
        .bind(&id)
        .fetch_one(&db.pool)
        .await
        .unwrap();
    let mut router = test_router(db.clone(), mailer).await;
    text_of(router.call(json_request(email, None)).await.unwrap()).await;
    let token = token_from_mail(&mail_for(&probe, email).unwrap().1);
    let (cookie, html) = open_confirm(&mut router, &token).await;
    let csrf = csrf_from(&html);

    let (_, _, short_page) = post_confirm(&mut router, &cookie, &csrf, "short", &[]).await;
    assert!(short_page.contains("demasiado corta"));
    let (_, _, common_page) = post_confirm(&mut router, &cookie, &csrf, "password", &[]).await;
    assert!(common_page.contains("demasiado común"));
    let (_, _, digits_page) = post_confirm(&mut router, &cookie, &csrf, "12345678", &[]).await;
    assert!(digits_page.contains("demasiado común"));
    assert!(used_at(&db, &token).await.is_none());
    let after: String = sqlx::query_scalar("SELECT password_hash FROM accounts WHERE id = $1")
        .bind(&id)
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(after, before);

    let signed_in = db
        .set_account_password(&id, "password", now_ms(), Some("oldpassword1"), None)
        .await
        .unwrap_err();
    assert_eq!(signed_in, AccountSignupError::CommonPassword);
    let too_short = db
        .set_account_password(&id, "short", now_ms(), Some("oldpassword1"), None)
        .await
        .unwrap_err();
    assert_eq!(too_short, AccountSignupError::WeakPassword);
}

#[tokio::test]
#[serial]
async fn password_reset_success_revokes_sessions_and_sends_notice() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = test_mailer();
    let probe = mailer.clone();
    let email = "done-reset@example.com";
    let now = now_ms();
    let id = password_account(&db, email, "oldpassword1").await;
    let club_id = db.default_club_id().await.unwrap();
    let pilot_id = new_id();
    sqlx::query(
        "INSERT INTO pilots (id, club_id, account_id, name, email, license_no, status, role, password_hash, email_verified_at, created_at)
         VALUES ($1, $2, $3, 'P', $4, '', 'approved', 'pilot', '', $5, $5)",
    )
    .bind(&pilot_id)
    .bind(&club_id)
    .bind(&id)
    .bind(email)
    .bind(now)
    .execute(&db.pool)
    .await
    .unwrap();
    db.create_pilot_session(&pilot_id, now).await.unwrap();
    db.create_account_session(&id, None, now).await.unwrap();
    db.create_account_session(&id, None, now).await.unwrap();
    let mut router = test_router(db.clone(), mailer).await;
    text_of(router.call(json_request(email, None)).await.unwrap()).await;
    let token = token_from_mail(&mail_for(&probe, email).unwrap().1);
    let (cookie, html) = open_confirm(&mut router, &token).await;
    let (status, headers, page) =
        post_confirm(&mut router, &cookie, &csrf_from(&html), "newpassword1", &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("Tu contraseña cambió"));
    assert!(page.contains("Inicia sesión"));
    assert_sensitive_headers(&headers);
    assert_no_inline_style_or_script(&page);
    assert!(cookie_pair(&headers, "__Host-fv_pwreset").is_some());

    let account_sessions: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM account_sessions WHERE account_id = $1")
            .bind(&id)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    let pilot_sessions: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM pilot_sessions WHERE pilot_id = $1")
            .bind(&pilot_id)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(account_sessions, 0);
    assert_eq!(pilot_sessions, 0);
    assert!(used_at(&db, &token).await.is_some());

    let notice = probe
        .captured()
        .into_iter()
        .rev()
        .find(|m| m.to.eq_ignore_ascii_case(email) && m.subject == "Tu contraseña cambió")
        .expect("notice");
    assert!(notice.body.contains("Tu contraseña cambió"));
    assert!(notice.body.contains("https://flight.example.com/login"));
    assert!(matches!(
        db.account_login_password(email, "oldpassword1", now_ms(), "203.0.113.9")
            .await,
        Err(LoginError::Invalid)
    ));
    assert!(db
        .account_login_password(email, "newpassword1", now_ms(), "203.0.113.9")
        .await
        .is_ok());
}

#[tokio::test]
#[serial]
async fn password_reset_log_cap_prunes_expired_before_refuse() {
    let db = ClubDb::open_test().await.unwrap();
    let now = now_ms();
    let expired_ts = now - PASSWORD_RESET_WINDOW_MS - 60_000;
    sqlx::query(
        "INSERT INTO password_reset_send_log (email, ip, ts)
         SELECT 'expired-cap-' || g || '@example.com', '203.0.113.60', $1
         FROM generate_series(1::bigint, $2) AS g",
    )
    .bind(expired_ts)
    .bind(PASSWORD_RESET_LOG_CAP)
    .execute(&db.pool)
    .await
    .unwrap();
    assert!(db
        .reserve_password_reset_send("after-expire@example.com", "203.0.113.61", now)
        .await
        .unwrap()
        .is_none());
    let expired_left: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM password_reset_send_log WHERE ts = $1")
            .bind(expired_ts)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(expired_left, 0);

    sqlx::query("DELETE FROM password_reset_send_log")
        .execute(&db.pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO password_reset_send_log (email, ip, ts)
         SELECT 'fresh-cap-' || g || '@example.com', '203.0.113.62', $1
         FROM generate_series(1::bigint, $2) AS g",
    )
    .bind(now)
    .bind(PASSWORD_RESET_LOG_CAP)
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO password_reset_send_log (email, ip, ts)
         SELECT 'mixed-expired-' || g || '@example.com', '203.0.113.63', $1
         FROM generate_series(1::bigint, 4) AS g",
    )
    .bind(expired_ts)
    .execute(&db.pool)
    .await
    .unwrap();
    assert!(db
        .reserve_password_reset_send("blocked-cap@example.com", "203.0.113.64", now)
        .await
        .unwrap()
        .is_some());
    let expired_after: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM password_reset_send_log WHERE ts = $1")
            .bind(expired_ts)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    let fresh_after: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM password_reset_send_log WHERE ts = $1")
            .bind(now)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    let blocked: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM password_reset_send_log WHERE email = 'blocked-cap@example.com'",
    )
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(expired_after, 0);
    assert_eq!(fresh_after, PASSWORD_RESET_LOG_CAP);
    assert_eq!(blocked, 0);
}

#[tokio::test]
#[serial]
async fn password_reset_rate_limit_is_atomic_under_parallel_bursts() {
    let db = ClubDb::open_test().await.unwrap();
    let now = now_ms();
    let mut email_jobs = Vec::new();
    for i in 0..12 {
        let db = db.clone();
        email_jobs.push(tokio::spawn(async move {
            db.reserve_password_reset_send(
                "burst-email@example.com",
                &format!("198.51.100.{i}"),
                now,
            )
            .await
            .unwrap()
        }));
    }
    for job in email_jobs {
        job.await.unwrap();
    }
    let email_rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM password_reset_send_log WHERE email = 'burst-email@example.com'",
    )
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(email_rows, PASSWORD_RESET_MAX_PER_EMAIL);

    let mut ip_jobs = Vec::new();
    for i in 0..30 {
        let db = db.clone();
        ip_jobs.push(tokio::spawn(async move {
            db.reserve_password_reset_send(
                &format!("burst-ip-{i}@example.com"),
                "203.0.113.77",
                now,
            )
            .await
            .unwrap()
        }));
    }
    for job in ip_jobs {
        job.await.unwrap();
    }
    let ip_rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM password_reset_send_log WHERE ip = '203.0.113.77'",
    )
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(ip_rows, PASSWORD_RESET_MAX_PER_IP);
}

#[tokio::test]
#[serial]
async fn password_change_invalidates_pending_reset_tokens() {
    let db = ClubDb::open_test().await.unwrap();
    let mailer = test_mailer();
    let probe = mailer.clone();
    let email = "change-clears-reset@example.com";
    let id = password_account(&db, email, "oldpassword1").await;
    let mut router = test_router(db.clone(), mailer).await;
    text_of(router.call(json_request(email, None)).await.unwrap()).await;
    let reset_token = token_from_mail(&mail_for(&probe, email).unwrap().1);
    let login_token = "login-token-should-stay-0123456789abcdef0123456789abcdef";
    sqlx::query(
        "INSERT INTO magic_login_tokens
            (id, email, token_hash, created_at, expires_at, purpose, account_id)
         VALUES ($1, $2, $3, $4, $5, 'login', $6)",
    )
    .bind(new_id())
    .bind(email)
    .bind(auth::digest_token(login_token))
    .bind(now_ms())
    .bind(now_ms() + 60_000)
    .bind(&id)
    .execute(&db.pool)
    .await
    .unwrap();
    let sess = db
        .create_account_session(&id, None, now_ms())
        .await
        .unwrap();
    let cookie = format!("{}={sess}", crate::club::auth::ACCOUNT_COOKIE);
    let wrong = router
        .call(
            Request::builder()
                .method("POST")
                .uri("/api/account/password")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::HOST, "flight.example.com")
                .header(header::COOKIE, &cookie)
                .header("sec-fetch-site", "same-origin")
                .body(axum::body::Body::from(
                    r#"{"password":"newpassword1","current_password":"wrongpass1"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_ne!(wrong.status(), StatusCode::OK);
    assert!(used_at(&db, &reset_token).await.is_none());

    let ok = router
        .call(
            Request::builder()
                .method("POST")
                .uri("/api/account/password")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::HOST, "flight.example.com")
                .header(header::COOKIE, &cookie)
                .header("sec-fetch-site", "same-origin")
                .body(axum::body::Body::from(
                    r#"{"password":"newpassword1","current_password":"oldpassword1"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::OK);
    assert!(used_at(&db, &reset_token).await.is_some());
    let login_used: Option<i64> =
        sqlx::query_scalar("SELECT used_at FROM magic_login_tokens WHERE token_hash = $1")
            .bind(auth::digest_token(login_token))
            .fetch_optional(&db.pool)
            .await
            .unwrap()
            .flatten();
    assert!(login_used.is_none());
    assert!(db.peek_password_reset(&reset_token, now_ms()).await.used);
}

#[test]
fn login_page_links_to_password_reset() {
    let html = include_str!("../../../login.html");
    assert!(html.contains(r#"id="forgot-password""#));
    assert!(html.contains(r#"href="/recuperar""#));
    assert!(html.contains("¿Olvidaste tu contraseña?"));
    assert!(!html.contains("ingresá"));
    assert!(!html.contains("revisá"));
}
