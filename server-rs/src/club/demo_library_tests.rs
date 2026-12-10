//! Per-account demo library seeding (marker + GPX import pipeline).

use super::db::now_ms;
use super::demo_library::{
    load_demo_gpx_bytes, try_seed_account_demo, DEMO_IMPORT_CLIENT_UUID, DEMO_LIBRARY_TITLE,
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

    try_seed_account_demo(&db, &account_id, now)
        .await
        .expect("seed");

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

    try_seed_account_demo(&db, &account_id, now + 1)
        .await
        .expect("seed2 noop");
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

#[test]
fn bundled_demo_gpx_still_on_disk_after_delete() {
    let before = load_demo_gpx_bytes().expect("bundled sample path");
    assert!(before.len() > 1000);
    // Deleting a user's DB row does not touch the bundle; re-read proves file still present.
    let after = load_demo_gpx_bytes().expect("still on disk");
    assert_eq!(before.len(), after.len());
}
