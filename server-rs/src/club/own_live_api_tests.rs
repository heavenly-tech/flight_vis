//! `/api/live` for any authenticated pilot: own Postgres flights plus legacy sessions
//! for library managers. Club-less flights stay owner-only (404, not 403).

use crate::{
    auth::Auth,
    build_router,
    club::{
        auth::{hash_password, new_id},
        db::now_ms,
        visibility::FlightVisibility,
        ClubDb,
    },
    device_auth::DeviceAuth,
    live::{LiveEngine, LiveFix},
    store::Store,
    AppState,
};
use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
};
use serde_json::{json, Value};
use serial_test::serial;
use std::{collections::HashSet, sync::Arc};
use tower::ServiceExt;

const LEGACY_TOKEN: &str = "0123456789abcdef0123456789abcdef";
const LIBRARY_PASSWORD: &str = "live-own-secret";

async fn stack(db: ClubDb) -> axum::Router {
    let data_dir = tempfile::tempdir().unwrap().keep();
    let dist_dir = data_dir.join("dist");
    tokio::fs::create_dir_all(&dist_dir).await.unwrap();
    let (video_queue, _) = tokio::sync::mpsc::channel(4);
    let state = AppState {
        dist_dir,
        auth: Auth::with_password(LIBRARY_PASSWORD),
        device_auth: DeviceAuth::with_tokens(&[(LEGACY_TOKEN, "pilot-phone")]),
        live: Arc::new(LiveEngine::new(&data_dir)),
        store: Store::new(&data_dir),
        club: Some(db),
        video_queue,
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
        mailer: crate::club::mail::Mailer::from_env(crate::club::mail::MailOutbox::default()),
        sse_limiter: Arc::new(crate::club::sse_limit::SseLimiter::default()),
        superadmin_emails: HashSet::new(),
        distress_throttle: crate::LoginThrottle::with_max_keys(4096),
        web_push: None,
    };
    build_router(state)
}

async fn insert_account(db: &ClubDb, email: &str, now: i64) -> String {
    let id = new_id();
    sqlx::query(
        "INSERT INTO accounts (id, email, password_hash, email_verified_at, global_role, created_at)
         VALUES ($1, $2, NULL, $3, '', $3)",
    )
    .bind(&id)
    .bind(email)
    .bind(now)
    .execute(&db.pool)
    .await
    .unwrap();
    id
}

async fn account_cookie(
    db: &ClubDb,
    account_id: &str,
    membership_id: Option<&str>,
    now: i64,
) -> String {
    let raw = db
        .create_account_session_auth(account_id, membership_id, now, "magic")
        .await
        .unwrap();
    format!("fv_account_session={raw}")
}

async fn call(
    router: &axum::Router,
    method: &str,
    uri: &str,
    cookie: Option<&str>,
    read_body: bool,
) -> (StatusCode, axum::http::HeaderMap, Value) {
    let mut req = Request::builder().method(method).uri(uri);
    if let Some(cookie) = cookie {
        req = req.header(header::COOKIE, cookie);
    }
    let res = router
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    if !read_body {
        return (status, headers, Value::Null);
    }
    let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    let parsed = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, headers, parsed)
}

fn session_ids(body: &Value) -> HashSet<&str> {
    body["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["id"].as_str())
        .collect()
}

#[tokio::test]
#[serial]
async fn own_flights_are_listed_and_clubless_stays_owner_only() {
    let db = ClubDb::open_test().await.unwrap();
    let router = stack(db.clone()).await;
    let now = now_ms();

    let (club_id, token) = db
        .signup_club(
            "Own Live Club",
            &format!("ownlive-{}", &new_id()[..8]),
            &format!("ownlive-owner-{}@test.example", &new_id()[..6]),
            Some("SCTB"),
            now,
        )
        .await
        .unwrap();
    db.try_consume_magic_club_verify(&token, now).await.unwrap();

    let acct_a = insert_account(&db, &format!("own-a-{}@test.example", &new_id()[..6]), now).await;
    let acct_b = insert_account(&db, &format!("own-b-{}@test.example", &new_id()[..6]), now).await;
    let personal_a = db.ensure_personal_pilot(&acct_a, now).await.unwrap();
    let personal_b = db.ensure_personal_pilot(&acct_b, now).await.unwrap();

    let club_pilot = new_id();
    sqlx::query(
        "INSERT INTO pilots (id, club_id, account_id, name, email, license_no, status, role, password_hash, email_verified_at, created_at)
         VALUES ($1, $2, $3, 'Club Pilot', $4, '', 'approved', 'pilot', $5, $6, $6)",
    )
    .bind(&club_pilot)
    .bind(&club_id)
    .bind(&acct_a)
    .bind(format!("own-club-{}@test.example", &new_id()[..6]))
    .bind(hash_password("password12").unwrap())
    .bind(now)
    .execute(&db.pool)
    .await
    .unwrap();
    db.ensure_membership_row(&club_pilot, &club_id, "pilot", "active")
        .await
        .unwrap();
    let membership_id: String =
        sqlx::query_scalar("SELECT id FROM club_memberships WHERE pilot_id = $1 AND club_id = $2")
            .bind(&club_pilot)
            .bind(&club_id)
            .fetch_one(&db.pool)
            .await
            .unwrap();

    let (dev_a, _) = db.create_device(&personal_a, "phone-a").await.unwrap();
    let fid_personal = db
        .start_personal_flight_atomic(
            &personal_a,
            &acct_a,
            &dev_a,
            "CC-PER1",
            FlightVisibility::Public,
            false,
            None,
            now - 20_000,
        )
        .await
        .unwrap();
    db.append_fix(
        &fid_personal,
        &dev_a,
        &LiveFix {
            t: now - 2_000,
            lat: -33.45,
            lon: -70.55,
            alt: Some(800.0),
            alt_ref: Some("msl".to_string()),
            speed: Some(20.0),
            course: Some(90.0),
            accuracy: Some(5.0),
        },
    )
    .await
    .unwrap();

    db.upsert_type(&club_id, "C152").await.unwrap();
    db.upsert_aircraft(&club_id, "CC-CLB1", "C152", true)
        .await
        .unwrap();
    db.add_checkout(&club_pilot, "C152", None, None)
        .await
        .unwrap();
    let (dev_club, _) = db.create_device(&club_pilot, "phone-club").await.unwrap();
    db.issue_open_checkin(&club_pilot, &dev_club, &club_id, now)
        .await
        .unwrap();
    let fid_club = db
        .start_flight_with_trail(
            &club_pilot,
            &dev_club,
            "CC-CLB1",
            FlightVisibility::Public,
            false,
            None,
            now - 15_000,
        )
        .await
        .unwrap();
    db.append_fix(
        &fid_club,
        &dev_club,
        &LiveFix {
            t: now - 1_000,
            lat: -33.46,
            lon: -70.56,
            alt: Some(900.0),
            alt_ref: Some("msl".to_string()),
            speed: Some(30.0),
            course: Some(180.0),
            accuracy: Some(4.0),
        },
    )
    .await
    .unwrap();

    let (dev_b, _) = db.create_device(&personal_b, "phone-b").await.unwrap();
    let fid_b = db
        .start_personal_flight_atomic(
            &personal_b,
            &acct_b,
            &dev_b,
            "CC-OTHR",
            FlightVisibility::Public,
            false,
            None,
            now - 12_000,
        )
        .await
        .unwrap();
    db.append_fix(
        &fid_b,
        &dev_b,
        &LiveFix {
            t: now - 500,
            lat: -33.47,
            lon: -70.57,
            alt: Some(700.0),
            alt_ref: Some("msl".to_string()),
            speed: Some(15.0),
            course: Some(10.0),
            accuracy: Some(8.0),
        },
    )
    .await
    .unwrap();

    let ingest = Request::builder()
        .method("POST")
        .uri("/api/ingest")
        .header(header::AUTHORIZATION, format!("Bearer {LEGACY_TOKEN}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            r#"{"fixes":[{"t":1700000000000,"lat":-33.40,"lon":-70.6}]}"#,
        ))
        .unwrap();
    let ingest_res = router.clone().oneshot(ingest).await.unwrap();
    assert_eq!(ingest_res.status(), StatusCode::OK);

    let login = Request::builder()
        .method("POST")
        .uri("/login")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json")
        .body(Body::from(format!(
            "{{\"password\":\"{LIBRARY_PASSWORD}\"}}"
        )))
        .unwrap();
    let login_res = router.clone().oneshot(login).await.unwrap();
    assert_eq!(login_res.status(), StatusCode::OK);
    let library_cookie = login_res
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let cookie_a = account_cookie(&db, &acct_a, Some(&membership_id), now).await;
    let cookie_b = account_cookie(&db, &acct_b, None, now).await;

    let (st, _, body) = call(&router, "GET", "/api/live", None, true).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"], json!("unauthorized"));
    let (st, _, body) = call(
        &router,
        "GET",
        &format!("/api/live/{fid_personal}/fixes"),
        None,
        true,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"], json!("unauthorized"));
    let (st, _, body) = call(
        &router,
        "GET",
        &format!("/api/live/{fid_personal}/stream"),
        None,
        true,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"], json!("unauthorized"));

    let (st, _, admin_body) = call(&router, "GET", "/api/live", Some(&library_cookie), true).await;
    assert_eq!(st, StatusCode::OK, "{admin_body}");
    let admin_sessions = admin_body["sessions"].as_array().unwrap();
    assert_eq!(admin_sessions.len(), 1);
    assert_eq!(admin_sessions[0]["source"], json!("legacy"));
    assert_eq!(admin_sessions[0]["device"], json!("pilot-phone"));
    assert_eq!(admin_sessions[0]["phase"], json!("active"));
    let legacy_id = admin_sessions[0]["id"].as_str().unwrap().to_string();
    assert!(!session_ids(&admin_body).contains(fid_personal.as_str()));
    assert!(!session_ids(&admin_body).contains(fid_club.as_str()));

    let (st, _, a_body) = call(&router, "GET", "/api/live", Some(&cookie_a), true).await;
    assert_eq!(st, StatusCode::OK, "{a_body}");
    let a_ids = session_ids(&a_body);
    assert_eq!(a_ids.len(), 2, "{a_body}");
    assert!(a_ids.contains(fid_personal.as_str()));
    assert!(a_ids.contains(fid_club.as_str()));
    assert!(!a_ids.contains(fid_b.as_str()));
    assert!(!a_ids.contains(legacy_id.as_str()));
    for row in a_body["sessions"].as_array().unwrap() {
        assert_eq!(row["source"], json!("flight"));
        assert_eq!(row["phase"], json!("active"));
        assert!(row["ended_at"].is_null());
        assert!(row["started_at"].as_i64().is_some());
        assert!(row["last_fix_at"].as_i64().is_some());
        assert!(row["fix_count"].as_u64().unwrap() >= 1);
        let id = row["id"].as_str().unwrap();
        if id == fid_personal {
            assert_eq!(row["device"], json!("CC-PER1"));
        } else if id == fid_club {
            assert_eq!(row["device"], json!("CC-CLB1"));
        }
    }

    let (st, _, b_body) = call(&router, "GET", "/api/live", Some(&cookie_b), true).await;
    assert_eq!(st, StatusCode::OK, "{b_body}");
    let b_ids = session_ids(&b_body);
    assert_eq!(b_ids, HashSet::from([fid_b.as_str()]));
    assert_eq!(b_body["sessions"][0]["source"], json!("flight"));

    let (st, _, fixes) = call(
        &router,
        "GET",
        &format!("/api/live/{fid_personal}/fixes"),
        Some(&cookie_a),
        true,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{fixes}");
    assert_eq!(fixes["id"], json!(fid_personal));
    assert_eq!(fixes["fixes"][0]["lat"], json!(-33.45));

    let (st, _, denied) = call(
        &router,
        "GET",
        &format!("/api/live/{fid_personal}/fixes"),
        Some(&cookie_b),
        true,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{denied}");
    assert_ne!(st, StatusCode::FORBIDDEN);
    assert_eq!(denied["error"], json!("not found"));

    let (st, _, denied) = call(
        &router,
        "GET",
        &format!("/api/live/{fid_personal}/stream"),
        Some(&cookie_b),
        true,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{denied}");
    assert_eq!(denied["error"], json!("not found"));

    let (st, headers, _) = call(
        &router,
        "GET",
        &format!("/api/live/{fid_personal}/stream"),
        Some(&cookie_a),
        false,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ctype = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        ctype.starts_with("text/event-stream"),
        "owner stream content-type was {ctype}"
    );

    let (st, _, club_fixes) = call(
        &router,
        "GET",
        &format!("/api/live/{fid_club}/fixes"),
        Some(&cookie_a),
        true,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{club_fixes}");
    assert_eq!(club_fixes["id"], json!(fid_club));
    assert_eq!(club_fixes["fixes"][0]["lon"], json!(-70.56));

    let (st, _, legacy_fixes) = call(
        &router,
        "GET",
        &format!("/api/live/{legacy_id}/fixes"),
        Some(&library_cookie),
        true,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{legacy_fixes}");
    assert_eq!(legacy_fixes["id"], json!(legacy_id));
    assert!(!legacy_fixes["fixes"].as_array().unwrap().is_empty());

    let (st, _, hidden) = call(
        &router,
        "GET",
        &format!("/api/live/{legacy_id}/fixes"),
        Some(&cookie_a),
        true,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{hidden}");

    let (st, _, stopped) = call(
        &router,
        "POST",
        &format!("/api/live/{fid_personal}/stop"),
        Some(&cookie_a),
        true,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{stopped}");

    db.end_flight(&personal_a, &fid_personal, now)
        .await
        .unwrap();
    let (st, _, after) = call(&router, "GET", "/api/live", Some(&cookie_a), true).await;
    assert_eq!(st, StatusCode::OK, "{after}");
    let after_ids = session_ids(&after);
    assert!(!after_ids.contains(fid_personal.as_str()));
    assert!(after_ids.contains(fid_club.as_str()));
}
