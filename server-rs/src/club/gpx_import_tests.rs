//! Security and contract tests for `POST /api/me/flights/import`.

use crate::{
    auth::Auth,
    build_router,
    club::{
        auth::{hash_password, new_id},
        db::now_ms,
        db_account::ACCOUNT_SESSION_AUTH_MAGIC,
        db_gpx_import::GPX_IMPORT_STALE_LEASE_MS,
        gpx_import_routes::{
            self, GPX_IMPORT_BUSY_RETRY_AFTER_SECS, GPX_IMPORT_MAX_INFLIGHT,
            GPX_IMPORT_MAX_PER_ACCOUNT,
        },
        mail::{MailOutbox, Mailer},
        sse_limit::SseLimiter,
        ClubDb,
    },
    device_auth::DeviceAuth,
    live::LiveEngine,
    store::Store,
    AppState, LoginThrottle, OverflowPolicy,
};
use axum::{
    body::{to_bytes, Body, Bytes},
    extract::ConnectInfo,
    http::{header, Request, StatusCode},
};
use futures_util::future::join;
use serde_json::json;
use serial_test::serial;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tower::Service;
use uuid::Uuid;

const ACCOUNT_COOKIE: &str = "fv_account_session";

/// Synthetic example GPX padded with an XML comment to exactly `len` bytes.
fn example_gpx_of_len(len: usize) -> Vec<u8> {
    let prefix = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<gpx version=\"1.1\" xmlns=\"http://www.topografix.com/GPX/1/1\">\n\
  <trk><name>example-8h</name><trkseg>\n\
    <trkpt lat=\"-33.4\" lon=\"-70.6\"><ele>1200</ele><time>2024-06-01T12:00:00Z</time></trkpt>\n\
    <!--";
    let suffix = b"-->\n  </trkseg></trk>\n</gpx>\n";
    assert!(
        prefix.len() + suffix.len() <= len,
        "example GPX skeleton is {} bytes",
        prefix.len() + suffix.len()
    );
    let pad = len - prefix.len() - suffix.len();
    let mut body = Vec::with_capacity(len);
    body.extend_from_slice(prefix);
    body.extend(std::iter::repeat_n(b' ', pad));
    body.extend_from_slice(suffix);
    assert_eq!(body.len(), len);
    body
}

fn sample_gpx(name: &str, points: &[(f64, f64, &str)]) -> String {
    let pts = points
        .iter()
        .map(|(lat, lon, t)| {
            format!(
                r#"<trkpt lat="{lat}" lon="{lon}"><ele>100</ele><time>{t}</time><extensions><fv:speed>10.0</fv:speed></extensions></trkpt>"#
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<gpx version="1.1" xmlns="http://www.topografix.com/GPX/1/1" xmlns:fv="http://flight_vis.local/gpx/1">
  <trk><name>{name}</name><trkseg>{pts}</trkseg></trk>
</gpx>"#
    )
}

struct Harness {
    _dir: tempfile::TempDir,
    db: ClubDb,
    router: axum::Router,
    inflight: std::sync::Arc<crate::club::GpxImportInflight>,
}

async fn setup() -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let dist = dir.path().join("dist");
    std::fs::create_dir_all(&dist).unwrap();
    let _ = crate::i18n::init_global(&crate::i18n::Catalogs::resolve_dir(std::path::Path::new(
        "dist",
    )));
    let db = ClubDb::open_test().await.expect("db");
    let live = Arc::new(LiveEngine::new(dir.path()));
    let inflight = std::sync::Arc::new(crate::club::GpxImportInflight::default());
    let state = AppState {
        dist_dir: dist,
        auth: Auth::with_password("x"),
        device_auth: DeviceAuth::empty(),
        live,
        store: Store::new(dir.path()),
        club: Some(db.clone()),
        video_queue: tokio::sync::mpsc::channel(1).0,
        login_throttle: LoginThrottle::default(),
        device_register_throttle: LoginThrottle::default(),
        share_lookup_throttle: LoginThrottle::default(),
        account_password_throttle: LoginThrottle::default(),
        account_password_account_throttle: LoginThrottle::default(),
        public_live_trails_throttle: LoginThrottle::with_policy(OverflowPolicy::RejectNew),
        gpx_import_account_throttle: LoginThrottle::with_policy(OverflowPolicy::RejectNew),
        gpx_import_ip_throttle: LoginThrottle::with_policy(OverflowPolicy::RejectNew),
        gpx_import_inflight: std::sync::Arc::clone(&inflight),
        account_magic_redeem_throttle: LoginThrottle::with_policy(OverflowPolicy::RejectNew),
        club_magic_redeem_throttle: LoginThrottle::with_policy(OverflowPolicy::RejectNew),
        mailer: Mailer::from_env(MailOutbox::default()),
        webauthn: None,
        sse_limiter: Arc::new(SseLimiter::default()),
        superadmin_emails: Default::default(),
        distress_throttle: LoginThrottle::with_max_keys(4096),
        web_push: None,
    };
    Harness {
        _dir: dir,
        db,
        router: build_router(state),
        inflight,
    }
}

async fn account_session(db: &ClubDb, email: &str) -> String {
    let now = now_ms();
    let aid = new_id();
    let hash = hash_password("ValidPassword123!").expect("hash");
    sqlx::query(
        "INSERT INTO accounts (id, email, password_hash, created_at, email_verified_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(&aid)
    .bind(email)
    .bind(&hash)
    .bind(now)
    .bind(Some(now))
    .execute(&db.pool)
    .await
    .unwrap();
    let sess = db
        .create_account_session_auth(&aid, None, now, ACCOUNT_SESSION_AUTH_MAGIC)
        .await
        .unwrap();
    format!("{ACCOUNT_COOKIE}={sess}")
}

async fn post_import(
    router: &mut axum::Router,
    cookie: Option<&str>,
    uuid: &str,
    body: &[u8],
    club: Option<&str>,
) -> (StatusCode, axum::http::HeaderMap, serde_json::Value) {
    post_import_with_peer(
        router,
        cookie,
        uuid,
        body,
        club,
        SocketAddr::from(([127, 0, 0, 1], 40000)),
        None,
    )
    .await
}

async fn post_import_with_headers(
    router: &mut axum::Router,
    cookie: Option<&str>,
    uuid: &str,
    body: &[u8],
    extra_headers: &[(&str, &str)],
) -> (StatusCode, axum::http::HeaderMap, serde_json::Value) {
    let mut req = Request::builder()
        .method("POST")
        .uri("/api/me/flights/import")
        .header(header::CONTENT_TYPE, "application/gpx+xml")
        .header("X-Flight-Uuid", uuid);
    if let Some(c) = cookie {
        req = req.header(header::COOKIE, c);
        req = req.header("sec-fetch-site", "same-origin");
    }
    for (k, v) in extra_headers {
        req = req.header(*k, *v);
    }
    let mut req = req.body(Body::from(body.to_vec())).unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 40000))));
    let res = router.call(req).await.unwrap();
    let st = res.status();
    let hdrs = res.headers().clone();
    let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    let body: serde_json::Value = if bytes.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(&bytes).unwrap_or(json!({ "raw": String::from_utf8_lossy(&bytes) }))
    };
    (st, hdrs, body)
}

async fn post_import_with_peer(
    router: &mut axum::Router,
    cookie: Option<&str>,
    uuid: &str,
    body: &[u8],
    club: Option<&str>,
    peer: SocketAddr,
    x_forwarded_for: Option<&str>,
) -> (StatusCode, axum::http::HeaderMap, serde_json::Value) {
    let mut req = Request::builder()
        .method("POST")
        .uri("/api/me/flights/import")
        .header(header::CONTENT_TYPE, "application/gpx+xml")
        .header("X-Flight-Uuid", uuid);
    if let Some(c) = cookie {
        req = req.header(header::COOKIE, c);
        req = req.header("sec-fetch-site", "same-origin");
    }
    if let Some(club_id) = club {
        req = req.header("X-Club-Id", club_id);
    }
    if let Some(xff) = x_forwarded_for {
        req = req.header("X-Forwarded-For", xff);
    }
    let mut req = req.body(Body::from(body.to_vec())).unwrap();
    req.extensions_mut().insert(ConnectInfo(peer));
    let res = router.call(req).await.unwrap();
    let st = res.status();
    let hdrs = res.headers().clone();
    let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    let body: serde_json::Value = if bytes.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(&bytes).unwrap_or(json!({ "raw": String::from_utf8_lossy(&bytes) }))
    };
    (st, hdrs, body)
}

#[tokio::test]
#[serial]
async fn gpx_import_happy_path_lists_and_gpx_roundtrip() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-happy@test.example").await;
    let uuid = Uuid::new_v4().to_string();
    let gpx = sample_gpx(
        "CC-HAPPY1",
        &[
            (-33.45, -70.55, "2024-06-01T12:00:00Z"),
            (-33.44, -70.54, "2024-06-01T12:01:00Z"),
        ],
    );
    let (st, _, b) = post_import(&mut fx.router, Some(&cookie), &uuid, gpx.as_bytes(), None).await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(b["created"], json!(true));
    let fid = b["flightId"].as_str().unwrap().to_string();

    let (st2, _, list) = send_json(&mut fx.router, Some(&cookie), "/api/me/flights").await;
    assert_eq!(st2, StatusCode::OK);
    assert!(list["flights"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["id"] == fid));

    let (st3, _, fixes) = send_json(
        &mut fx.router,
        Some(&cookie),
        &format!("/api/flights/{fid}/fixes"),
    )
    .await;
    assert_eq!(st3, StatusCode::OK);
    assert_eq!(fixes["fixes"].as_array().unwrap().len(), 2);

    let gpx_res = fx
        .router
        .call(
            Request::builder()
                .method("GET")
                .uri(format!("/api/flights/{fid}/gpx"))
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let gpx_out = String::from_utf8(
        to_bytes(gpx_res.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(gpx_out.contains("lat=\"-33.45\""));
    assert!(gpx_out.contains("lat=\"-33.44\""));
}

async fn send_json(
    router: &mut axum::Router,
    cookie: Option<&str>,
    path: &str,
) -> (StatusCode, axum::http::HeaderMap, serde_json::Value) {
    let mut req = Request::builder().method("GET").uri(path);
    if let Some(c) = cookie {
        req = req.header(header::COOKIE, c);
    }
    let res = router.call(req.body(Body::empty()).unwrap()).await.unwrap();
    let st = res.status();
    let hdrs = res.headers().clone();
    let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    (st, hdrs, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
#[serial]
async fn gpx_import_retry_and_uuid_conflict() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-retry@test.example").await;
    let uuid = Uuid::new_v4().to_string();
    let gpx_a = sample_gpx("CC-RETRY1", &[(-33.4, -70.6, "2024-06-01T12:00:00Z")]);
    let (st1, _, b1) =
        post_import(&mut fx.router, Some(&cookie), &uuid, gpx_a.as_bytes(), None).await;
    assert_eq!(st1, StatusCode::CREATED);
    let fid = b1["flightId"].as_str().unwrap();
    let (st2, _, b2) =
        post_import(&mut fx.router, Some(&cookie), &uuid, gpx_a.as_bytes(), None).await;
    assert_eq!(st2, StatusCode::OK);
    assert_eq!(b2["created"], json!(false));
    assert_eq!(b2["flightId"], json!(fid));

    let gpx_b = sample_gpx("CC-OTHER1", &[(-33.5, -70.7, "2024-06-01T12:00:00Z")]);
    let (st3, _, b3) =
        post_import(&mut fx.router, Some(&cookie), &uuid, gpx_b.as_bytes(), None).await;
    assert_eq!(st3, StatusCode::CONFLICT);
    assert_eq!(b3["error"], json!("uuid_conflict"));
}

#[tokio::test]
#[serial]
async fn gpx_import_security_rejections() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-sec@test.example").await;
    let uuid = Uuid::new_v4().to_string();

    let (st, _, _) = post_import(&mut fx.router, None, &uuid, b"<gpx></gpx>", None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let doctype = b"<?xml version=\"1.0\"?><!DOCTYPE lol [<!ENTITY x \"1\">]><gpx></gpx>";
    let (st2, _, b2) = post_import(&mut fx.router, Some(&cookie), &uuid, doctype, None).await;
    assert_eq!(st2, StatusCode::BAD_REQUEST);
    assert_eq!(b2["error"], json!("invalid_gpx"));

    let xxe = b"<?xml version=\"1.0\"?><!DOCTYPE foo [<!ENTITY xxe SYSTEM \"file:///etc/passwd\">]><gpx></gpx>";
    let (st3, _, b3) = post_import(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        xxe,
        None,
    )
    .await;
    assert_eq!(st3, StatusCode::BAD_REQUEST);
    assert_eq!(b3["error"], json!("invalid_gpx"));

    let no_time = sample_gpx("CC-NOTIME", &[(-33.4, -70.6, "")]).replace("<time></time>", "");
    let (st4, _, b4) = post_import(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        no_time.as_bytes(),
        None,
    )
    .await;
    assert_eq!(st4, StatusCode::BAD_REQUEST);
    assert_eq!(b4["error"], json!("invalid_gpx"));

    let bad_lat = sample_gpx("CC-BAD1", &[(95.0, -70.6, "2024-06-01T12:00:00Z")]);
    let (st5, _, _) = post_import(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        bad_lat.as_bytes(),
        None,
    )
    .await;
    assert_eq!(st5, StatusCode::BAD_REQUEST);

    let (_, other_cookie) = {
        let c = account_session(&fx.db, "gpx-other@test.example").await;
        (c.clone(), c)
    };
    let happy = sample_gpx("CC-ISO1", &[(-33.4, -70.6, "2024-06-01T12:00:00Z")]);
    let (st6, _, b6) = post_import(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        happy.as_bytes(),
        None,
    )
    .await;
    assert_eq!(st6, StatusCode::CREATED);
    let fid = b6["flightId"].as_str().unwrap();
    let (st7, _, _) = send_json(
        &mut fx.router,
        Some(&other_cookie),
        &format!("/api/flights/{fid}/fixes"),
    )
    .await;
    assert_eq!(st7, StatusCode::NOT_FOUND);
}

#[tokio::test]
#[serial]
async fn gpx_import_foreign_club_forbidden() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-club@test.example").await;
    let now = now_ms();
    let club = new_id();
    let slug = format!("gpx-forbid-{}", &club[..8]);
    sqlx::query("INSERT INTO clubs (id, name, created_at, slug) VALUES ($1, 'C', $2, $3)")
        .bind(&club)
        .bind(now)
        .bind(&slug)
        .execute(&fx.db.pool)
        .await
        .unwrap();
    let gpx = sample_gpx("CC-CLUB1", &[(-33.4, -70.6, "2024-06-01T12:00:00Z")]);
    let (st, _, b) = post_import(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        gpx.as_bytes(),
        Some(&club),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(b["error"], json!("forbidden"));
}

#[tokio::test]
#[serial]
async fn gpx_import_concurrent_same_uuid_single_flight() {
    let fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-conc@test.example").await;
    let uuid = Uuid::new_v4().to_string();
    let body = sample_gpx("CC-CONC1", &[(-33.41, -70.61, "2024-06-01T12:00:00Z")]);
    let router = Arc::new(tokio::sync::Mutex::new(fx.router));
    let u1 = uuid.clone();
    let u2 = uuid;
    let c1 = cookie.clone();
    let c2 = cookie;
    let b1 = body.clone();
    let b2 = body;
    let r_a = router.clone();
    let r_b = router.clone();
    let (a, b) = join(
        async move {
            let mut guard = r_a.lock().await;
            post_import(&mut guard, Some(&c1), &u1, b1.as_bytes(), None).await
        },
        async move {
            let mut guard = r_b.lock().await;
            post_import(&mut guard, Some(&c2), &u2, b2.as_bytes(), None).await
        },
    )
    .await;
    let statuses = [a.0, b.0];
    assert!(statuses.contains(&StatusCode::CREATED));
    assert!(statuses.contains(&StatusCode::CREATED) || statuses.contains(&StatusCode::OK));
    let fid_a = a.2["flightId"].as_str().unwrap_or("");
    let fid_b = b.2["flightId"].as_str().unwrap_or("");
    assert!(!fid_a.is_empty() && !fid_b.is_empty());
    assert_eq!(fid_a, fid_b);
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM flight_gpx_imports i
         JOIN accounts a ON a.id = i.account_id
         WHERE a.email = $1",
    )
    .bind("gpx-conc@test.example")
    .fetch_one(&fx.db.pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
#[serial]
async fn gpx_import_rate_limited_with_retry_after() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-rl@test.example").await;
    let gpx = sample_gpx("CC-RL01", &[(-33.4, -70.6, "2024-06-01T12:00:00Z")]);
    let mut saw_429 = false;
    for i in 0..=GPX_IMPORT_MAX_PER_ACCOUNT {
        let (st, hdrs, b) = post_import(
            &mut fx.router,
            Some(&cookie),
            &Uuid::new_v4().to_string(),
            gpx.as_bytes(),
            None,
        )
        .await;
        if st == StatusCode::TOO_MANY_REQUESTS {
            assert_eq!(b["error"], json!("rate_limited"));
            assert!(hdrs.get(header::RETRY_AFTER).is_some());
            saw_429 = true;
            break;
        }
        assert!(
            st == StatusCode::CREATED || st == StatusCode::OK,
            "i={i} st={st}"
        );
    }
    assert!(saw_429);
}

#[tokio::test]
#[serial]
async fn gpx_import_oversize_bytes_is_413() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-big@test.example").await;
    let oversize = example_gpx_of_len(crate::club::gpx_parse::GPX_IMPORT_MAX_BYTES + 1);
    let (st, _, b) = post_import(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        &oversize,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(b["error"], json!("too_large"));
}

#[tokio::test]
#[serial]
async fn gpx_import_arbitrary_track_names_succeed() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-names@test.example").await;
    for (label, name) in [
        ("basic", "Track 20260918-115715"),
        ("local", "local_1732912345678"),
        ("empty", ""),
    ] {
        let uuid = Uuid::new_v4().to_string();
        let gpx = sample_gpx(name, &[(-33.4, -70.6, "2024-06-01T12:00:00Z")]);
        let (st, _, b) =
            post_import(&mut fx.router, Some(&cookie), &uuid, gpx.as_bytes(), None).await;
        assert_eq!(st, StatusCode::CREATED, "{label}");
        assert_eq!(b["created"], json!(true));
    }
}

#[tokio::test]
#[serial]
async fn gpx_import_canonical_client_aircraft_id_sets_tail() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-canonical@test.example").await;
    let body = r#"<?xml version="1.0"?>
<gpx xmlns="http://www.topografix.com/GPX/1/1" xmlns:fv="https://flight.heavenly.cl/xmlns/gpx/1">
  <metadata><extensions><fv:aircraftId>cc-app99</fv:aircraftId></extensions></metadata>
  <trk><name>client track</name><trkseg>
    <trkpt lat="-33.4" lon="-70.6"><time>2024-06-01T12:00:00Z</time></trkpt>
  </trkseg></trk>
</gpx>"#;
    let (st, _, b) = post_import(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        body.as_bytes(),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let fid = b["flightId"].as_str().unwrap();
    let tail: String = sqlx::query_scalar("SELECT tail_text FROM flights WHERE id = $1")
        .bind(fid)
        .fetch_one(&fx.db.pool)
        .await
        .unwrap();
    assert_eq!(tail, "CC-APP99");
}

#[tokio::test]
#[serial]
async fn gpx_import_bounds_before_trk_preserves_library_title() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-bounds@test.example").await;
    let title = "Track 20260918-115715";
    let gpx = format!(
        r#"<?xml version="1.0"?><gpx xmlns="http://www.topografix.com/GPX/1/1" xmlns:fv="https://flight.heavenly.cl/xmlns/gpx/1">
  <metadata><bounds minlat="-34" maxlat="-33" minlon="-71" maxlon="-70"/></metadata>
  <trk><name>{title}</name><trkseg>
    <trkpt lat="-33.4" lon="-70.6"><time>2024-06-01T12:00:00Z</time><fv:fix/></trkpt>
  </trkseg></trk></gpx>"#
    );
    let (st, _, b) = post_import(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        gpx.as_bytes(),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{b}");
    let fid = b["flightId"].as_str().unwrap();
    let stored: String =
        sqlx::query_scalar("SELECT COALESCE(library_title, '') FROM flights WHERE id = $1")
            .bind(fid)
            .fetch_one(&fx.db.pool)
            .await
            .unwrap();
    assert_eq!(stored, title);
}

#[tokio::test]
#[serial]
async fn gpx_import_many_fv_fix_self_closing_points_succeed() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-manyfix@test.example").await;
    let pts: String = (0..70)
        .map(|i| {
            format!(
                r#"<trkpt lat="-33.{lat}" lon="-70.{lon}"><time>2024-06-01T12:{min:02}:{sec:02}Z</time><fv:fix/></trkpt>"#,
                lat = i % 10,
                lon = i % 10,
                min = (i / 60) % 60,
                sec = i % 60,
            )
        })
        .collect();
    let gpx = format!(
        r#"<?xml version="1.0"?><gpx xmlns="http://www.topografix.com/GPX/1/1" xmlns:fv="https://flight.heavenly.cl/xmlns/gpx/1">
  <trk><name>many</name><trkseg>{pts}</trkseg></trk></gpx>"#
    );
    let (st, _, b) = post_import(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        gpx.as_bytes(),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{b}");
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM fixes WHERE flight_id = $1")
            .bind(b["flightId"].as_str().unwrap())
            .fetch_one(&fx.db.pool)
            .await
            .unwrap(),
        70
    );
}

#[tokio::test]
#[serial]
async fn gpx_import_non_ascii_x_flight_tail_is_invalid_tail() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-badhdr@test.example").await;
    let gpx = sample_gpx("x", &[(-33.4, -70.6, "2024-06-01T12:00:00Z")]);
    let mut req = Request::builder()
        .method("POST")
        .uri("/api/me/flights/import")
        .header(header::CONTENT_TYPE, "application/gpx+xml")
        .header(header::COOKIE, &cookie)
        .header("sec-fetch-site", "same-origin")
        .header("X-Flight-Uuid", Uuid::new_v4().to_string())
        .header(
            "X-Flight-Tail",
            header::HeaderValue::from_bytes(b"CC-\xFF\xFE").unwrap(),
        )
        .body(Body::from(gpx.clone().into_bytes()))
        .unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 40000))));
    let res = fx.router.call(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["error"], json!("invalid_tail"));
}

#[tokio::test]
#[serial]
async fn gpx_import_fv_aircraft_id_sets_tail_and_invalid_header_rejected() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-fvtail@test.example").await;
    let body = r#"<?xml version="1.0"?><gpx xmlns="http://www.topografix.com/GPX/1/1" xmlns:fv="http://flight_vis.local/gpx/1">
      <trk><fv:aircraftId>cc-fv01</fv:aircraftId><trkseg>
        <trkpt lat="-33.4" lon="-70.6"><time>2024-06-01T12:00:00Z</time></trkpt>
      </trkseg></trk>
    </gpx>"#;
    let (st, _, b) = post_import(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        body.as_bytes(),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let fid = b["flightId"].as_str().unwrap();
    let tail: String = sqlx::query_scalar("SELECT tail_text FROM flights WHERE id = $1")
        .bind(fid)
        .fetch_one(&fx.db.pool)
        .await
        .unwrap();
    assert_eq!(tail, "CC-FV01");

    let bad_hdr = sample_gpx("ignored", &[(-33.4, -70.6, "2024-06-01T12:00:00Z")]);
    let (st_bad, _, b_bad) = post_import_with_headers(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        bad_hdr.as_bytes(),
        &[("x-flight-tail", "!!!")],
    )
    .await;
    assert_eq!(st_bad, StatusCode::BAD_REQUEST);
    assert_eq!(b_bad["error"], json!("invalid_tail"));
}

#[tokio::test]
#[serial]
async fn gpx_import_duplicate_timestamps_report_dropped_count() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-dup@test.example").await;
    let gpx = sample_gpx(
        "dup",
        &[
            (-33.4, -70.6, "2024-06-01T12:00:00Z"),
            (-33.41, -70.61, "2024-06-01T12:00:00Z"),
        ],
    );
    let (st, _, b) = post_import(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        gpx.as_bytes(),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(b["duplicatesDropped"], json!(1));
}

#[tokio::test]
#[serial]
async fn gpx_import_appears_in_globe_library_list() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-globe@test.example").await;
    let name = "Track 20260918-115715";
    let gpx = sample_gpx(name, &[(-33.4, -70.6, "2024-06-01T12:00:00Z")]);
    let (st, _, b) = post_import(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        gpx.as_bytes(),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let fid = b["flightId"].as_str().unwrap();
    let (st_list, _, list) = send_json(&mut fx.router, Some(&cookie), "/api/flights").await;
    assert_eq!(st_list, StatusCode::OK);
    let row = list
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["slug"] == fid)
        .expect("import in GET /api/flights");
    assert_eq!(row["name"], json!(name));
    let (st_get, _, rec) = send_json(
        &mut fx.router,
        Some(&cookie),
        &format!("/api/flights/{fid}"),
    )
    .await;
    assert_eq!(st_get, StatusCode::OK);
    assert!(rec["track"].as_str().unwrap().contains("<trkpt"));
}

#[tokio::test]
#[serial]
async fn gpx_import_reclaims_stale_null_lease_after_simulated_crash() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-stale@test.example").await;
    let uuid = Uuid::new_v4().to_string();
    let norm = gpx_import_routes::normalize_client_uuid(&uuid).unwrap();
    let acct_id: String = sqlx::query_scalar("SELECT id FROM accounts WHERE email = $1")
        .bind("gpx-stale@test.example")
        .fetch_one(&fx.db.pool)
        .await
        .unwrap();
    let stale_at = now_ms() - GPX_IMPORT_STALE_LEASE_MS - 60_000;
    sqlx::query(
        "INSERT INTO flight_gpx_imports (account_id, client_uuid, content_hash, flight_id, created_at)
         VALUES ($1, $2, 'deadbeef', NULL, $3)",
    )
    .bind(&acct_id)
    .bind(&norm)
    .bind(stale_at)
    .execute(&fx.db.pool)
    .await
    .unwrap();

    let gpx = sample_gpx("CC-STALE1", &[(-33.42, -70.62, "2024-06-01T12:02:00Z")]);
    let (st, _, b) = post_import(&mut fx.router, Some(&cookie), &uuid, gpx.as_bytes(), None).await;
    assert_eq!(st, StatusCode::CREATED, "{b}");
    assert_eq!(b["created"], json!(true));
}

#[tokio::test]
#[serial]
async fn gpx_import_uuid_normalized_case_insensitive_idempotency() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-case@test.example").await;
    let uuid = Uuid::new_v4();
    let upper = uuid.to_string().to_uppercase();
    let lower = uuid.to_string().to_lowercase();
    let gpx = sample_gpx("CC-CASE1", &[(-33.4, -70.6, "2024-06-01T12:00:00Z")]);
    let (st1, _, b1) =
        post_import(&mut fx.router, Some(&cookie), &upper, gpx.as_bytes(), None).await;
    assert_eq!(st1, StatusCode::CREATED);
    let fid = b1["flightId"].as_str().unwrap();
    let (st2, _, b2) =
        post_import(&mut fx.router, Some(&cookie), &lower, gpx.as_bytes(), None).await;
    assert_eq!(st2, StatusCode::OK);
    assert_eq!(b2["created"], json!(false));
    assert_eq!(b2["flightId"], json!(fid));
}

#[tokio::test]
#[serial]
async fn gpx_import_trusted_proxy_xff_uses_per_client_ip_buckets() {
    const TEST_MAX_PER_IP: usize = 2;
    gpx_import_routes::set_gpx_import_max_per_ip_for_tests(TEST_MAX_PER_IP);
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-xff@test.example").await;
    let gpx = sample_gpx("CC-XFF01", &[(-33.4, -70.6, "2024-06-01T12:00:00Z")]);
    let peer = SocketAddr::from(([172, 18, 0, 5], 443));
    let mut saw_429_ip1 = false;
    for _ in 0..=TEST_MAX_PER_IP {
        let (st, _, b) = post_import_with_peer(
            &mut fx.router,
            Some(&cookie),
            &Uuid::new_v4().to_string(),
            gpx.as_bytes(),
            None,
            peer,
            Some("198.51.100.11"),
        )
        .await;
        if st == StatusCode::TOO_MANY_REQUESTS {
            assert_eq!(b["error"], json!("rate_limited"));
            saw_429_ip1 = true;
            break;
        }
        assert!(st == StatusCode::CREATED || st == StatusCode::OK);
    }
    assert!(saw_429_ip1);
    let (st_other, _, _) = post_import_with_peer(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        gpx.as_bytes(),
        None,
        peer,
        Some("198.51.100.12"),
    )
    .await;
    assert!(
        st_other == StatusCode::CREATED || st_other == StatusCode::OK,
        "different XFF client must not inherit the saturated bucket: {st_other}"
    );
    gpx_import_routes::set_gpx_import_max_per_ip_for_tests(0);
}

fn poll_counting_body(polls: Arc<AtomicUsize>, chunk_len: usize, chunks: usize) -> Body {
    let stream = futures_util::stream::unfold(0usize, move |sent| {
        let polls = Arc::clone(&polls);
        async move {
            if sent >= chunks {
                return None;
            }
            polls.fetch_add(1, Ordering::SeqCst);
            let chunk = Bytes::from(vec![b'x'; chunk_len]);
            Some((Ok::<_, std::convert::Infallible>(chunk), sent + 1))
        }
    });
    Body::from_stream(stream)
}

async fn post_import_body(
    router: &mut axum::Router,
    cookie: Option<&str>,
    uuid: &str,
    content_length: Option<&str>,
    body: Body,
) -> (StatusCode, serde_json::Value) {
    let mut req = Request::builder()
        .method("POST")
        .uri("/api/me/flights/import")
        .header(header::CONTENT_TYPE, "application/gpx+xml")
        .header("X-Flight-Uuid", uuid);
    if let Some(c) = cookie {
        req = req.header(header::COOKIE, c);
        req = req.header("sec-fetch-site", "same-origin");
    }
    if let Some(len) = content_length {
        req = req.header(header::CONTENT_LENGTH, len);
    }
    let mut req = req.body(body).unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 40000))));
    let res = router.call(req).await.unwrap();
    let st = res.status();
    let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    let body: serde_json::Value = if bytes.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(&bytes).unwrap_or(json!({ "raw": String::from_utf8_lossy(&bytes) }))
    };
    (st, body)
}

#[tokio::test]
#[serial]
async fn gpx_import_unauthenticated_large_body_is_401_without_buffering() {
    let mut fx = setup().await;
    let polls = Arc::new(AtomicUsize::new(0));
    let over = (crate::club::gpx_parse::GPX_IMPORT_MAX_BYTES as u64 + 1).to_string();
    let (st, body) = post_import_body(
        &mut fx.router,
        None,
        &Uuid::new_v4().to_string(),
        Some(&over),
        poll_counting_body(Arc::clone(&polls), 1024, 1),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"], json!("unauthorized"));
    assert_eq!(
        polls.load(Ordering::SeqCst),
        0,
        "unauthenticated import must not read the body"
    );
}

#[tokio::test]
#[serial]
async fn gpx_import_rate_limit_is_429_before_body_read() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-rl-body@test.example").await;
    let gpx = sample_gpx("CC-RLBD1", &[(-33.4, -70.6, "2024-06-01T12:00:00Z")]);
    for i in 0..GPX_IMPORT_MAX_PER_ACCOUNT {
        let (st, _, _) = post_import(
            &mut fx.router,
            Some(&cookie),
            &Uuid::new_v4().to_string(),
            gpx.as_bytes(),
            None,
        )
        .await;
        assert!(
            st == StatusCode::CREATED || st == StatusCode::OK,
            "warmup i={i} st={st}"
        );
    }
    let polls = Arc::new(AtomicUsize::new(0));
    let over = (crate::club::gpx_parse::GPX_IMPORT_MAX_BYTES as u64 + 1).to_string();
    let (st, body) = post_import_body(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        Some(&over),
        poll_counting_body(Arc::clone(&polls), 1024, 1),
    )
    .await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(body["error"], json!("rate_limited"));
    assert_eq!(
        polls.load(Ordering::SeqCst),
        0,
        "rate limit must reject before the body is read"
    );
}

#[tokio::test]
#[serial]
async fn gpx_import_oversize_content_length_is_413_without_buffering() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-clen@test.example").await;
    let polls = Arc::new(AtomicUsize::new(0));
    let over = (crate::club::gpx_parse::GPX_IMPORT_MAX_BYTES as u64 + 1).to_string();
    let (st, body) = post_import_body(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        Some(&over),
        poll_counting_body(Arc::clone(&polls), 64, 1),
    )
    .await;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(body["error"], json!("too_large"));
    assert_eq!(
        polls.load(Ordering::SeqCst),
        0,
        "oversized Content-Length must be rejected before the body is read"
    );
}

#[tokio::test]
#[serial]
async fn gpx_import_chunked_oversize_is_413() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-chunk@test.example").await;
    let polls = Arc::new(AtomicUsize::new(0));
    const CHUNK: usize = 1024 * 1024;
    let chunks_needed = crate::club::gpx_parse::GPX_IMPORT_MAX_BYTES.div_ceil(CHUNK) + 1;
    let (st, body) = post_import_body(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        None,
        poll_counting_body(Arc::clone(&polls), CHUNK, chunks_needed + 4),
    )
    .await;
    let read = polls.load(Ordering::SeqCst);
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE, "{body}");
    assert_eq!(body["error"], json!("too_large"));
    assert!(
        read > 0 && read <= chunks_needed,
        "chunked body must be streamed only up to the 50 MiB cap, polls={read} cap_chunks={chunks_needed}"
    );
}

#[tokio::test]
#[serial]
async fn gpx_import_body_at_cap_is_accepted() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-atcap@test.example").await;
    let gpx = example_gpx_of_len(crate::club::gpx_parse::GPX_IMPORT_MAX_BYTES);
    let len = gpx.len().to_string();
    let (st, _, b) = post_import_with_headers(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        &gpx,
        &[("content-length", &len)],
    )
    .await;
    assert_ne!(
        st,
        StatusCode::PAYLOAD_TOO_LARGE,
        "body of exactly {} bytes must pass the size gate: {b}",
        gpx.len()
    );
    assert_eq!(st, StatusCode::CREATED, "{b}");
    assert_eq!(b["created"], json!(true));
    assert!(b["flightId"].as_str().is_some_and(|id| !id.is_empty()));
}

#[tokio::test]
#[serial]
async fn gpx_import_body_gate_happy_path_still_creates() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-gate-ok@test.example").await;
    let gpx = sample_gpx("CC-GATE1", &[(-33.4, -70.6, "2024-06-01T12:00:00Z")]);
    let (st, _, body) = post_import(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        gpx.as_bytes(),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(body["created"], json!(true));
    assert!(body["flightId"].as_str().is_some_and(|id| !id.is_empty()));
}

fn assert_import_busy(st: StatusCode, hdrs: &axum::http::HeaderMap, body: &serde_json::Value) {
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["error"], json!("busy"));
    let retry = hdrs
        .get(header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert_eq!(retry, GPX_IMPORT_BUSY_RETRY_AFTER_SECS.to_string());
}

fn pending_import_body() -> Body {
    Body::from_stream(futures_util::stream::pending::<
        Result<Bytes, std::convert::Infallible>,
    >())
}

fn disconnect_import_body() -> Body {
    Body::from_stream(futures_util::stream::once(async {
        Err::<Bytes, std::io::Error>(std::io::Error::new(
            std::io::ErrorKind::ConnectionAborted,
            "client disconnect",
        ))
    }))
}

fn hold_import(router: axum::Router, cookie: String) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut router = router;
        let mut req = Request::builder()
            .method("POST")
            .uri("/api/me/flights/import")
            .header(header::CONTENT_TYPE, "application/gpx+xml")
            .header("X-Flight-Uuid", Uuid::new_v4().to_string())
            .header(header::COOKIE, cookie)
            .header("sec-fetch-site", "same-origin")
            .body(pending_import_body())
            .unwrap();
        req.extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 41000))));
        let _ = router.call(req).await;
    })
}

async fn wait_inflight(gate: &crate::club::GpxImportInflight, n: usize) {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if gate.inflight() >= n {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("in-flight imports did not reach the expected count");
}

async fn stop_holds(handles: Vec<tokio::task::JoinHandle<()>>) {
    for handle in handles {
        handle.abort();
        let _ = handle.await;
    }
}

async fn post_import_observed(
    router: &mut axum::Router,
    cookie: Option<&str>,
    uuid: &str,
    body: Body,
) -> (StatusCode, axum::http::HeaderMap, serde_json::Value) {
    let mut req = Request::builder()
        .method("POST")
        .uri("/api/me/flights/import")
        .header(header::CONTENT_TYPE, "application/gpx+xml")
        .header("X-Flight-Uuid", uuid);
    if let Some(c) = cookie {
        req = req.header(header::COOKIE, c);
        req = req.header("sec-fetch-site", "same-origin");
    }
    let mut req = req.body(body).unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 41001))));
    let res = router.call(req).await.unwrap();
    let st = res.status();
    let hdrs = res.headers().clone();
    let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    let body: serde_json::Value = if bytes.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(&bytes).unwrap_or(json!({ "raw": String::from_utf8_lossy(&bytes) }))
    };
    (st, hdrs, body)
}

#[tokio::test]
#[serial]
async fn gpx_import_global_inflight_is_503_without_reading_body() {
    let mut fx = setup().await;
    assert_eq!(GPX_IMPORT_MAX_INFLIGHT, 2);
    let mut holds = Vec::new();
    for i in 0..GPX_IMPORT_MAX_INFLIGHT {
        let cookie = account_session(&fx.db, &format!("gpx-hold-{i}@test.example")).await;
        holds.push(hold_import(fx.router.clone(), cookie));
    }
    wait_inflight(&fx.inflight, GPX_IMPORT_MAX_INFLIGHT).await;

    let cookie = account_session(&fx.db, "gpx-global-busy@test.example").await;
    let polls = Arc::new(AtomicUsize::new(0));
    let (st, hdrs, body) = post_import_observed(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        poll_counting_body(Arc::clone(&polls), 64, 1),
    )
    .await;
    assert_import_busy(st, &hdrs, &body);
    assert_eq!(
        polls.load(Ordering::SeqCst),
        0,
        "a full global cap must reject before the body is read"
    );
    assert_eq!(fx.inflight.inflight(), GPX_IMPORT_MAX_INFLIGHT);

    stop_holds(holds).await;
    assert_eq!(fx.inflight.inflight(), 0);
    assert_eq!(fx.inflight.account_entries(), 0);
}

#[tokio::test]
#[serial]
async fn gpx_import_per_account_inflight_blocks_same_account_only() {
    let mut fx = setup().await;
    let cookie_a = account_session(&fx.db, "gpx-acct-a@test.example").await;
    let hold = hold_import(fx.router.clone(), cookie_a.clone());
    wait_inflight(&fx.inflight, 1).await;

    let polls = Arc::new(AtomicUsize::new(0));
    let (st, hdrs, body) = post_import_observed(
        &mut fx.router,
        Some(&cookie_a),
        &Uuid::new_v4().to_string(),
        poll_counting_body(Arc::clone(&polls), 32, 1),
    )
    .await;
    assert_import_busy(st, &hdrs, &body);
    assert_eq!(
        polls.load(Ordering::SeqCst),
        0,
        "a full per-account cap must reject before the body is read"
    );

    let cookie_b = account_session(&fx.db, "gpx-acct-b@test.example").await;
    let gpx = sample_gpx("CC-ACCTB", &[(-33.4, -70.6, "2024-06-01T12:00:00Z")]);
    let (st_b, _, body_b) = post_import(
        &mut fx.router,
        Some(&cookie_b),
        &Uuid::new_v4().to_string(),
        gpx.as_bytes(),
        None,
    )
    .await;
    assert_eq!(st_b, StatusCode::CREATED, "{body_b}");
    assert_eq!(body_b["created"], json!(true));

    stop_holds(vec![hold]).await;
    assert_eq!(fx.inflight.inflight(), 0);
    assert_eq!(fx.inflight.account_entries(), 0);
}

#[tokio::test]
#[serial]
async fn gpx_import_inflight_released_after_success_and_errors() {
    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-rel@test.example").await;
    let gpx = sample_gpx("CC-REL", &[(-33.4, -70.6, "2024-06-01T12:00:00Z")]);

    for i in 0..2 {
        let (st, _, body) = post_import(
            &mut fx.router,
            Some(&cookie),
            &Uuid::new_v4().to_string(),
            gpx.as_bytes(),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "success {i}: {body}");
        assert_eq!(fx.inflight.inflight(), 0, "success {i}");
        assert_eq!(fx.inflight.account_entries(), 0, "success {i}");
    }

    let (st, _, body) = post_import(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        b"not a gpx document",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"], json!("invalid_gpx"));
    assert_eq!(fx.inflight.inflight(), 0);
    assert_eq!(fx.inflight.account_entries(), 0);

    let (st, _, body) = post_import_observed(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        disconnect_import_body(),
    )
    .await;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE, "{body}");
    assert_eq!(body["error"], json!("too_large"));
    assert_eq!(fx.inflight.inflight(), 0);
    assert_eq!(fx.inflight.account_entries(), 0);

    let (st, _, body) = post_import(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        gpx.as_bytes(),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "after errors: {body}");
    assert_eq!(fx.inflight.inflight(), 0);
    assert_eq!(fx.inflight.account_entries(), 0);
}

#[tokio::test]
#[serial]
async fn gpx_import_point_count_at_cap_is_accepted() {
    use crate::club::gpx_parse::{synthetic_gpx_with_trkpt_count, GPX_IMPORT_MAX_POINTS};

    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-pt-cap@test.example").await;
    let gpx = synthetic_gpx_with_trkpt_count(GPX_IMPORT_MAX_POINTS);
    assert!(gpx.len() <= crate::club::gpx_parse::GPX_IMPORT_MAX_BYTES);

    let (st, _, body) = post_import(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        &gpx,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");
    assert_eq!(body["created"], json!(true));
}

#[tokio::test]
#[serial]
async fn gpx_import_point_count_one_over_cap_is_too_large() {
    use crate::club::gpx_parse::{synthetic_gpx_with_trkpt_count, GPX_IMPORT_MAX_POINTS};

    let mut fx = setup().await;
    let cookie = account_session(&fx.db, "gpx-pt-over@test.example").await;
    let gpx = synthetic_gpx_with_trkpt_count(GPX_IMPORT_MAX_POINTS + 1);

    let (st, _, body) = post_import(
        &mut fx.router,
        Some(&cookie),
        &Uuid::new_v4().to_string(),
        &gpx,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE, "{body}");
    assert_eq!(body["error"], json!("too_large"));
}
