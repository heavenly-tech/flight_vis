//! Distress alerts: isolation, emergency copy, kiosk feed, ops auth.

use crate::club::auth::{self, ACCOUNT_COOKIE};
use crate::club::emergency_numbers::{
    default_emergency_numbers, distress_backup_disclaimer_es, parse_emergency_numbers_json,
    EmergencyNumber,
};
use crate::club::mail::MailOutbox;
use crate::{
    auth::Auth,
    build_router,
    club::{db::now_ms, ClubDb},
    device_auth::DeviceAuth,
    live::LiveEngine,
    store::Store,
    AppState,
};
use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
};
use serde_json::json;
use serial_test::serial;
use std::sync::Arc;
use tower::Service;

async fn setup() -> (axum::Router, ClubDb, crate::club::mail::Mailer) {
    let data_dir = tempfile::tempdir().unwrap();
    let club = ClubDb::open_test().await.expect("db");
    let mailer = crate::club::mail::Mailer::from_env(MailOutbox::default());
    let state = AppState {
        dist_dir: data_dir.path().join("dist"),
        auth: Auth::with_password("x"),
        device_auth: DeviceAuth::empty(),
        live: Arc::new(LiveEngine::new(data_dir.path())),
        store: Store::new(data_dir.path()),
        club: Some(club.clone()),
        video_queue: tokio::sync::mpsc::channel(4).0,
        login_throttle: crate::LoginThrottle::default(),
        device_register_throttle: crate::LoginThrottle::default(),
        share_lookup_throttle: crate::LoginThrottle::default(),
        account_password_throttle: crate::LoginThrottle::default(),
        account_password_account_throttle: crate::LoginThrottle::default(),
        public_live_trails_throttle: crate::LoginThrottle::with_policy(
            crate::OverflowPolicy::RejectNew,
        ),
        gpx_import_account_throttle: crate::LoginThrottle::with_policy(
            crate::OverflowPolicy::RejectNew,
        ),
        gpx_import_ip_throttle: crate::LoginThrottle::with_policy(crate::OverflowPolicy::RejectNew),
        gpx_import_inflight: std::sync::Arc::new(crate::club::GpxImportInflight::default()),
        account_magic_redeem_throttle: crate::LoginThrottle::with_policy(
            crate::OverflowPolicy::RejectNew,
        ),
        club_magic_redeem_throttle: crate::LoginThrottle::with_policy(
            crate::OverflowPolicy::RejectNew,
        ),
        mailer: mailer.clone(),
        webauthn: None,
        sse_limiter: std::sync::Arc::new(crate::club::sse_limit::SseLimiter::default()),
        superadmin_emails: Default::default(),
        distress_throttle: crate::LoginThrottle::with_max_keys(4096),
        web_push: None,
    };
    (build_router(state), club, mailer)
}

async fn call(
    router: &mut axum::Router,
    method: &str,
    uri: &str,
    cookie: Option<&str>,
    body: &str,
) -> (StatusCode, serde_json::Value) {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(c) = cookie {
        b = b.header(header::COOKIE, c);
    }
    if !body.is_empty() {
        b = b
            .header(header::CONTENT_TYPE, "application/json")
            .header("sec-fetch-site", "same-origin");
    }
    let res = router
        .call(b.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let bytes = to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or(json!({}));
    (status, json)
}

#[tokio::test]
#[serial]
async fn emergency_disclaimer_default_and_override_no_112() {
    let nums = default_emergency_numbers();
    let text = distress_backup_disclaimer_es(&nums);
    assert!(text.contains("133 Carabineros"));
    assert!(text.contains("131 ambulancia"));
    assert!(!text.contains("112"));

    let custom = parse_emergency_numbers_json(&json!([
        {"number": "1405", "label": "Bomberos"},
        {"number": "133", "label": "Carabineros"}
    ]))
    .unwrap();
    let custom_text = distress_backup_disclaimer_es(&custom);
    assert!(custom_text.contains("1405 Bomberos"));
    assert!(!custom_text.contains("112"));
}

#[tokio::test]
#[serial]
async fn kiosk_sees_club_distress_public_map_does_not() {
    let (mut router, db, _mailer) = setup().await;
    let club_a = db.default_club_id().await.unwrap();
    let admin = db
        .register(&club_a, "Admin", "admin-distress@test", "", "password12")
        .await
        .unwrap();
    db.mark_email_verified(&admin, now_ms()).await.unwrap();
    db.approve_pilot(&admin).await.unwrap();
    db.ensure_membership_row(&admin, &club_a, "admin", "approved")
        .await
        .unwrap();
    sqlx::query("UPDATE pilots SET role = 'admin' WHERE id = $1")
        .bind(&admin)
        .execute(&db.pool)
        .await
        .unwrap();

    let alert_uuid = "a1b2c3d4-e5f6-7890-abcd-ef1234567890";

    // Pilot bearer would need account; use direct db insert for map feed isolation
    sqlx::query(
        "INSERT INTO distress_alerts (id, account_id, club_id, alert_uuid, status, last_t_ms,
         last_lat, last_lon, app_version, created_at, updated_at)
         SELECT $1, a.id, $2, $3, 'active', $4, -33.45, -70.66, 't', $4, $4 FROM accounts a LIMIT 1",
    )
    .bind("distress-test-1")
    .bind(&club_a)
    .bind(alert_uuid)
    .bind(now_ms())
    .execute(&db.pool)
    .await
    .ok();

    let login = call(
        &mut router,
        "POST",
        "/api/club/login",
        None,
        r#"{"email":"admin-distress@test","password":"password12"}"#,
    )
    .await;
    assert_eq!(login.0, StatusCode::OK);
    let _cookie = "fv_club_session=placeholder".to_string();
    let cookie = {
        let res = router
            .call(
                Request::builder()
                    .method("POST")
                    .uri("/api/club/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"email":"admin-distress@test","password":"password12"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        res.headers()
            .get(header::SET_COOKIE)
            .and_then(|v| v.to_str().ok())
            .map(String::from)
            .unwrap()
    };

    let (st_kiosk, kiosk_body) =
        call(&mut router, "GET", "/api/display/map", Some(&cookie), "").await;
    assert_eq!(st_kiosk, StatusCode::OK);
    let alerts = kiosk_body
        .get("distressAlerts")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    assert!(
        alerts
            .iter()
            .any(|a| a.get("alertId").and_then(|v| v.as_str()) == Some("distress-test-1")),
        "kiosk feed must include club distress alert"
    );
    let disclaimer = alerts[0]
        .get("backupDisclaimer")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    assert!(!disclaimer.contains("112"));

    let (st_pub, pub_body) = call(&mut router, "GET", "/api/club/map/public", None, "").await;
    assert_eq!(st_pub, StatusCode::OK);
    assert!(pub_body.get("distressAlerts").is_none());
}

#[tokio::test]
#[serial]
async fn kiosk_cannot_acknowledge_distress() {
    let (mut router, db, _) = setup().await;
    let club = db.default_club_id().await.unwrap();
    let admin = db
        .register(&club, "Admin2", "admin2-distress@test", "", "password12")
        .await
        .unwrap();
    db.mark_email_verified(&admin, now_ms()).await.unwrap();
    db.approve_pilot(&admin).await.unwrap();
    db.ensure_membership_row(&admin, &club, "admin", "approved")
        .await
        .unwrap();
    sqlx::query("UPDATE pilots SET role = 'admin' WHERE id = $1")
        .bind(&admin)
        .execute(&db.pool)
        .await
        .unwrap();
    let res = router
        .call(
            Request::builder()
                .method("POST")
                .uri("/api/club/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"email":"admin2-distress@test","password":"password12"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let cookie = res
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .map(String::from)
        .unwrap();

    let (st, _) = call(
        &mut router,
        "POST",
        "/api/admin/distress-alerts/distress-test-1/acknowledge",
        Some(&cookie),
        "",
    )
    .await;
    assert!(st == StatusCode::FORBIDDEN || st == StatusCode::NOT_FOUND);
}

fn cookie_pair_from_set_cookie(headers: &axum::http::HeaderMap, cookie_name: &str) -> String {
    let prefix = format!("{cookie_name}=");
    headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|c| c.starts_with(&prefix) && !c.contains("Max-Age=0"))
        .and_then(|c| c.split(';').next())
        .map(String::from)
        .unwrap_or_else(|| panic!("missing {cookie_name} Set-Cookie"))
}

/// `/api/me/distress` resolves the caller by account id (session or linked pilot), not club cookie alone.
async fn link_pilot_to_verified_account(db: &ClubDb, pilot_id: &str, email: &str) {
    let now = now_ms();
    let acct_id = db
        .ensure_account_for_email(email, Some("password12"), now)
        .await
        .expect("account for pilot email");
    let hash = auth::hash_password("password12").expect("hash");
    sqlx::query(
        "UPDATE accounts SET email_verified_at = $1,
         password_hash = coalesce(nullif(trim(password_hash), ''), $2)
         WHERE id = $3",
    )
    .bind(now)
    .bind(&hash)
    .bind(&acct_id)
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query("UPDATE pilots SET account_id = $1 WHERE id = $2")
        .bind(&acct_id)
        .bind(pilot_id)
        .execute(&db.pool)
        .await
        .unwrap();
}

async fn account_session_cookie(router: &mut axum::Router, email: &str) -> String {
    let res = router
        .call(
            Request::builder()
                .method("POST")
                .uri("/api/account/login")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ACCEPT, "application/json")
                .header("sec-fetch-site", "same-origin")
                .body(Body::from(format!(
                    r#"{{"email":"{email}","password":"password12"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        res.status(),
        StatusCode::OK,
        "account login failed for {email}"
    );
    cookie_pair_from_set_cookie(res.headers(), ACCOUNT_COOKIE)
}

#[tokio::test]
#[serial]
async fn raise_rejects_without_club_ops_recipients() {
    let (mut router, db, _) = setup().await;
    let club_id = db.default_club_id().await.unwrap();
    db.set_club_ops_contact_emails(&club_id, &[]).await.unwrap();

    let pilot = db
        .register(&club_id, "Pilot", "pilot-raise-ops@test", "", "password12")
        .await
        .unwrap();
    db.mark_email_verified(&pilot, now_ms()).await.unwrap();
    db.approve_pilot(&pilot).await.unwrap();
    db.ensure_membership_row(&pilot, &club_id, "pilot", "approved")
        .await
        .unwrap();
    link_pilot_to_verified_account(&db, &pilot, "pilot-raise-ops@test").await;

    let cookie = account_session_cookie(&mut router, "pilot-raise-ops@test").await;
    let uuid = uuid::Uuid::new_v4().hyphenated().to_string();
    let now = now_ms();
    let body = json!({
        "action": "raise",
        "alertUuid": uuid,
        "clubId": club_id,
        "fix": { "t": now, "lat": -33.45, "lon": -70.66, "altM": 1200 },
        "track": [],
    });
    let (st, resp) = call(
        &mut router,
        "POST",
        "/api/me/distress",
        Some(&cookie),
        &body.to_string(),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(
        resp.get("error").and_then(|v| v.as_str()),
        Some("raise_no_recipients")
    );

    db.set_club_ops_contact_emails(&club_id, &["ops@raise.test".to_string()])
        .await
        .unwrap();
    let (st2, resp2) = call(
        &mut router,
        "POST",
        "/api/me/distress",
        Some(&cookie),
        &body.to_string(),
    )
    .await;
    assert!(
        st2.is_success() || st2 == StatusCode::CREATED,
        "raise with ops contacts should succeed: {st2} {:?}",
        resp2
    );
}

#[tokio::test]
#[serial]
async fn raise_rejects_without_club_id_cancel_still_works() {
    let (mut router, db, _) = setup().await;
    let club_id = db.default_club_id().await.unwrap();
    db.set_club_ops_contact_emails(&club_id, &["ops@cancel.test".to_string()])
        .await
        .unwrap();

    let pilot = db
        .register(
            &club_id,
            "Pilot2",
            "pilot-cancel-ops@test",
            "",
            "password12",
        )
        .await
        .unwrap();
    db.mark_email_verified(&pilot, now_ms()).await.unwrap();
    db.approve_pilot(&pilot).await.unwrap();
    db.ensure_membership_row(&pilot, &club_id, "pilot", "approved")
        .await
        .unwrap();
    link_pilot_to_verified_account(&db, &pilot, "pilot-cancel-ops@test").await;

    let cookie = account_session_cookie(&mut router, "pilot-cancel-ops@test").await;
    let uuid = uuid::Uuid::new_v4().hyphenated().to_string();
    let now = now_ms();

    let no_club = json!({
        "action": "raise",
        "alertUuid": uuid::Uuid::new_v4().hyphenated().to_string(),
        "fix": { "t": now, "lat": -33.45, "lon": -70.66 },
        "track": [],
    });
    let (st, resp) = call(
        &mut router,
        "POST",
        "/api/me/distress",
        Some(&cookie),
        &no_club.to_string(),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(
        resp.get("error").and_then(|v| v.as_str()),
        Some("raise_no_club")
    );

    let raise_ok = json!({
        "action": "raise",
        "alertUuid": uuid,
        "clubId": club_id,
        "fix": { "t": now, "lat": -33.45, "lon": -70.66 },
        "track": [],
    });
    let (st_raise, _) = call(
        &mut router,
        "POST",
        "/api/me/distress",
        Some(&cookie),
        &raise_ok.to_string(),
    )
    .await;
    assert!(st_raise.is_success() || st_raise == StatusCode::CREATED);

    db.set_club_ops_contact_emails(&club_id, &[]).await.unwrap();

    let update = json!({
        "action": "update",
        "alertUuid": uuid,
        "fix": { "t": now + 1, "lat": -33.46, "lon": -70.67 },
        "track": [[now, -33.45, -70.66, null]],
    });
    let (st_update, resp_update) = call(
        &mut router,
        "POST",
        "/api/me/distress",
        Some(&cookie),
        &update.to_string(),
    )
    .await;
    assert!(
        st_update.is_success(),
        "update: {st_update} {resp_update:?}"
    );

    let cancel = json!({
        "action": "cancel",
        "alertUuid": uuid,
        "fix": { "t": now + 2, "lat": -33.45, "lon": -70.66 },
        "track": [],
    });
    let (st_cancel, resp_cancel) = call(
        &mut router,
        "POST",
        "/api/me/distress",
        Some(&cookie),
        &cancel.to_string(),
    )
    .await;
    assert_eq!(st_cancel, StatusCode::OK);
    assert_eq!(
        resp_cancel.get("status").and_then(|v| v.as_str()),
        Some("cancelled")
    );
}

#[tokio::test]
#[serial]
async fn raise_no_club_rejections_apply_hourly_raise_cap() {
    let (mut router, db, _) = setup().await;
    let club_id = db.default_club_id().await.unwrap();
    db.set_club_ops_contact_emails(&club_id, &["ops@cap.test".to_string()])
        .await
        .unwrap();

    let pilot = db
        .register(&club_id, "PilotCap", "pilot-cap@test", "", "password12")
        .await
        .unwrap();
    db.mark_email_verified(&pilot, now_ms()).await.unwrap();
    db.approve_pilot(&pilot).await.unwrap();
    db.ensure_membership_row(&pilot, &club_id, "pilot", "approved")
        .await
        .unwrap();
    link_pilot_to_verified_account(&db, &pilot, "pilot-cap@test").await;
    let cookie = account_session_cookie(&mut router, "pilot-cap@test").await;
    let now = now_ms();
    let body_template = |uuid: &str| {
        json!({
            "action": "raise",
            "alertUuid": uuid,
            "fix": { "t": now, "lat": -33.45, "lon": -70.66 },
            "track": [],
        })
    };
    for i in 0..5 {
        let uuid = uuid::Uuid::new_v4().hyphenated().to_string();
        let (st, resp) = call(
            &mut router,
            "POST",
            "/api/me/distress",
            Some(&cookie),
            &body_template(&uuid).to_string(),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "attempt {i}: {resp:?}");
        assert_eq!(
            resp.get("error").and_then(|v| v.as_str()),
            Some("raise_no_club")
        );
    }
    let uuid = uuid::Uuid::new_v4().hyphenated().to_string();
    let (st, resp) = call(
        &mut router,
        "POST",
        "/api/me/distress",
        Some(&cookie),
        &body_template(&uuid).to_string(),
    )
    .await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        resp.get("error").and_then(|v| v.as_str()),
        Some("rate_limited")
    );
}

#[tokio::test]
#[serial]
async fn cancel_ignores_foreign_club_id_for_emergency_numbers() {
    let (mut router, db, _) = setup().await;
    let club_a = db.default_club_id().await.unwrap();
    let club_b = crate::club::auth::new_id();
    let now = now_ms();
    sqlx::query(
        "INSERT INTO clubs (id, name, slug, created_at, status, email_verified_at,
         checkin_window_hours, latitude, longitude, show_public_tracks)
         VALUES ($1, 'Other', 'other-emerg', $2, 'live', $2, 12, -33.0, -70.0, FALSE)",
    )
    .bind(&club_b)
    .bind(now)
    .execute(&db.pool)
    .await
    .unwrap();
    db.set_club_emergency_numbers(
        &club_a,
        &[EmergencyNumber {
            number: "14001".to_string(),
            label: "ClubA".to_string(),
        }],
    )
    .await
    .unwrap();
    db.set_club_emergency_numbers(
        &club_b,
        &[EmergencyNumber {
            number: "14099".to_string(),
            label: "ClubB".to_string(),
        }],
    )
    .await
    .unwrap();
    db.set_club_ops_contact_emails(&club_a, &["ops@emerg-a.test".to_string()])
        .await
        .unwrap();

    let pilot = db
        .register(&club_a, "Emerg", "pilot-emerg-leak@test", "", "password12")
        .await
        .unwrap();
    db.mark_email_verified(&pilot, now).await.unwrap();
    db.approve_pilot(&pilot).await.unwrap();
    db.ensure_membership_row(&pilot, &club_a, "pilot", "approved")
        .await
        .unwrap();
    link_pilot_to_verified_account(&db, &pilot, "pilot-emerg-leak@test").await;
    let cookie = account_session_cookie(&mut router, "pilot-emerg-leak@test").await;

    let uuid = uuid::Uuid::new_v4().hyphenated().to_string();
    let raise = json!({
        "action": "raise",
        "alertUuid": uuid,
        "clubId": club_a,
        "fix": { "t": now, "lat": -33.45, "lon": -70.66 },
        "track": [],
    });
    let (st_raise, _) = call(
        &mut router,
        "POST",
        "/api/me/distress",
        Some(&cookie),
        &raise.to_string(),
    )
    .await;
    assert!(st_raise.is_success() || st_raise == StatusCode::CREATED);

    let cancel = json!({
        "action": "cancel",
        "alertUuid": uuid,
        "clubId": club_b,
        "fix": { "t": now, "lat": -33.45, "lon": -70.66 },
        "track": [],
    });
    let (st, resp) = call(
        &mut router,
        "POST",
        "/api/me/distress",
        Some(&cookie),
        &cancel.to_string(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let disclaimer = resp
        .get("backupDisclaimer")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    assert!(disclaimer.contains("14001") || disclaimer.contains("ClubA"));
    assert!(!disclaimer.contains("14099"));
    assert!(!disclaimer.contains("ClubB"));
}
