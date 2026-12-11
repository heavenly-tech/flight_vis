//! Per-account demo library seeding (marker + GPX import pipeline).

use super::db::now_ms;
use super::demo_library::{
    load_demo_gpx_bytes, try_seed_account_demo, DemoSeedOutcome, DEMO_IMPORT_CLIENT_UUID,
    DEMO_LIBRARY_TITLE,
};
use super::library_globe::{delete_account_import, flight_record_for_account_import};
use super::{auth::new_id, ClubDb};

async fn test_db() -> ClubDb {
    ClubDb::open_test().await.expect("test db")
}

#[tokio::test]
#[serial_test::serial]
async fn new_account_gets_one_demo_import() {
    let db = test_db().await;
    let now = now_ms();
    let account_id = new_id();
    sqlx::query("INSERT INTO accounts (id, email, created_at) VALUES ($1, $2, $3)")
        .bind(&account_id)
        .bind(format!("demo-seed-{account_id}@test.local"))
        .bind(now)
        .execute(&db.pool)
        .await
        .expect("account");

    assert_eq!(
        try_seed_account_demo(&db, &account_id, now)
            .await
            .expect("seed"),
        DemoSeedOutcome::Seeded
    );

    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM flight_gpx_imports
         WHERE account_id = $1 AND client_uuid = $2 AND flight_id IS NOT NULL",
    )
    .bind(&account_id)
    .bind(DEMO_IMPORT_CLIENT_UUID)
    .fetch_one(&db.pool)
    .await
    .expect("count");
    assert_eq!(count, 1);

    let title: String = sqlx::query_scalar(
        "SELECT COALESCE(library_title, '') FROM flights f
         INNER JOIN flight_gpx_imports gi ON gi.flight_id = f.id
         WHERE gi.account_id = $1 AND gi.client_uuid = $2",
    )
    .bind(&account_id)
    .bind(DEMO_IMPORT_CLIENT_UUID)
    .fetch_one(&db.pool)
    .await
    .expect("title");
    assert_eq!(title, DEMO_LIBRARY_TITLE);
}

#[tokio::test]
#[serial_test::serial]
async fn demo_not_reseeded_after_delete_or_second_call() {
    let db = test_db().await;
    let now = now_ms();
    let account_id = new_id();
    sqlx::query("INSERT INTO accounts (id, email, created_at) VALUES ($1, $2, $3)")
        .bind(&account_id)
        .bind(format!("demo-del-{account_id}@test.local"))
        .bind(now)
        .execute(&db.pool)
        .await
        .expect("account");

    try_seed_account_demo(&db, &account_id, now)
        .await
        .expect("seed1");
    let flight_id: String = sqlx::query_scalar(
        "SELECT flight_id FROM flight_gpx_imports WHERE account_id = $1 AND client_uuid = $2",
    )
    .bind(&account_id)
    .bind(DEMO_IMPORT_CLIENT_UUID)
    .fetch_one(&db.pool)
    .await
    .expect("flight id");

    let deleted = delete_account_import(&db, &account_id, &flight_id)
        .await
        .expect("delete");
    assert!(deleted);

    assert_eq!(
        try_seed_account_demo(&db, &account_id, now + 1)
            .await
            .expect("seed2 noop"),
        DemoSeedOutcome::Skipped
    );
    let after: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM flight_gpx_imports
         WHERE account_id = $1 AND client_uuid = $2 AND flight_id IS NOT NULL",
    )
    .bind(&account_id)
    .bind(DEMO_IMPORT_CLIENT_UUID)
    .fetch_one(&db.pool)
    .await
    .expect("count");
    assert_eq!(after, 0);
}

#[tokio::test]
#[serial_test::serial]
async fn backfill_is_idempotent_per_account() {
    let db = test_db().await;
    let now = now_ms();
    let account_id = new_id();
    sqlx::query("INSERT INTO accounts (id, email, created_at) VALUES ($1, $2, $3)")
        .bind(&account_id)
        .bind(format!("demo-bf-{account_id}@test.local"))
        .bind(now)
        .execute(&db.pool)
        .await
        .expect("account");

    super::demo_library::backfill_account_demos(&db, now)
        .await
        .expect("bf1");
    super::demo_library::backfill_account_demos(&db, now + 1)
        .await
        .expect("bf2");
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM flight_gpx_imports WHERE account_id = $1 AND client_uuid = $2",
    )
    .bind(&account_id)
    .bind(DEMO_IMPORT_CLIENT_UUID)
    .fetch_one(&db.pool)
    .await
    .expect("count");
    assert_eq!(count, 1);
}

#[tokio::test]
#[serial_test::serial]
async fn user_cannot_read_other_accounts_demo_flight() {
    let db = test_db().await;
    let now = now_ms();
    let a = new_id();
    let b = new_id();
    for (id, label) in [(&a, "a"), (&b, "b")] {
        sqlx::query("INSERT INTO accounts (id, email, created_at) VALUES ($1, $2, $3)")
            .bind(id)
            .bind(format!("cross-{label}-{id}@test.local"))
            .bind(now)
            .execute(&db.pool)
            .await
            .expect("account");
        try_seed_account_demo(&db, id, now).await.expect("seed");
    }
    let flight_b: String = sqlx::query_scalar(
        "SELECT flight_id FROM flight_gpx_imports WHERE account_id = $1 AND client_uuid = $2",
    )
    .bind(&b)
    .bind(DEMO_IMPORT_CLIENT_UUID)
    .fetch_one(&db.pool)
    .await
    .expect("b flight");

    assert!(flight_record_for_account_import(&db, &a, &flight_b)
        .await
        .is_none());
}

#[tokio::test]
#[serial_test::serial]
async fn backfill_continues_after_per_account_failure() {
    let db = test_db().await;
    let now = now_ms();
    let fail_id = new_id();
    let ok_id = new_id();
    for (id, label) in [(&fail_id, "fail"), (&ok_id, "ok")] {
        sqlx::query("INSERT INTO accounts (id, email, created_at) VALUES ($1, $2, $3)")
            .bind(id)
            .bind(format!("demo-bf-{label}-{id}@test.local"))
            .bind(now)
            .execute(&db.pool)
            .await
            .expect("account");
    }
    sqlx::query(
        "INSERT INTO flight_gpx_imports (account_id, client_uuid, content_hash, flight_id, created_at)
         VALUES ($1, $2, $3, NULL, $4)",
    )
    .bind(&fail_id)
    .bind(DEMO_IMPORT_CLIENT_UUID)
    .bind("synthetic-conflict-hash")
    .bind(now)
    .execute(&db.pool)
    .await
    .expect("stub import");

    sqlx::query("UPDATE accounts SET created_at = $1 WHERE id = $2")
        .bind(now - 1)
        .bind(&fail_id)
        .execute(&db.pool)
        .await
        .expect("order fail first");

    let seeded = super::demo_library::backfill_account_demos(&db, now + 2)
        .await
        .expect("backfill");
    assert_eq!(seeded, 1);

    let ok_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM flight_gpx_imports
         WHERE account_id = $1 AND client_uuid = $2 AND flight_id IS NOT NULL",
    )
    .bind(&ok_id)
    .bind(DEMO_IMPORT_CLIENT_UUID)
    .fetch_one(&db.pool)
    .await
    .expect("ok import");
    assert_eq!(ok_count, 1);

    let fail_marker: Option<i64> =
        sqlx::query_scalar("SELECT demo_seeded_at FROM accounts WHERE id = $1")
            .bind(&fail_id)
            .fetch_one(&db.pool)
            .await
            .expect("fail marker");
    assert!(fail_marker.is_none());
}

#[tokio::test]
#[serial_test::serial]
async fn failed_demo_seed_leaves_demo_seeded_at_null() {
    let db = test_db().await;
    let now = now_ms();
    let account_id = new_id();
    sqlx::query("INSERT INTO accounts (id, email, created_at) VALUES ($1, $2, $3)")
        .bind(&account_id)
        .bind(format!("demo-fail-{account_id}@test.local"))
        .bind(now)
        .execute(&db.pool)
        .await
        .expect("account");

    sqlx::query(
        "INSERT INTO flight_gpx_imports (account_id, client_uuid, content_hash, flight_id, created_at)
         VALUES ($1, $2, $3, NULL, $4)",
    )
    .bind(&account_id)
    .bind(DEMO_IMPORT_CLIENT_UUID)
    .bind("synthetic-conflict-hash")
    .bind(now)
    .execute(&db.pool)
    .await
    .expect("stub import");

    let err = try_seed_account_demo(&db, &account_id, now + 1)
        .await
        .expect_err("hash conflict");
    assert!(err.to_string().contains("hash conflict"));

    let marker: Option<i64> =
        sqlx::query_scalar("SELECT demo_seeded_at FROM accounts WHERE id = $1")
            .bind(&account_id)
            .fetch_one(&db.pool)
            .await
            .expect("marker row");
    assert!(marker.is_none(), "failed seed must not set demo_seeded_at");
}

#[test]
fn embedded_demo_gpx_is_stable() {
    let a = load_demo_gpx_bytes().expect("bytes");
    let b = load_demo_gpx_bytes().expect("bytes again");
    assert_eq!(a, b);
    assert!(a.len() > 1000);
}
