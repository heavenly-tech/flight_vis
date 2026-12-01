use super::auth::new_id;
use super::db::{now_ms, ClubDb, DbError};
use super::web_push::{PushSendError, WebPushService, MAX_PUSH_SUBSCRIPTIONS_PER_USER};

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct PushSubscriptionRow {
    pub id: String,
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
}

impl ClubDb {
    pub async fn push_subscription_count(&self, account_id: &str, club_id: &str) -> i64 {
        sqlx::query_scalar(
            "SELECT COUNT(*) FROM web_push_subscriptions WHERE account_id = $1 AND club_id = $2",
        )
        .bind(account_id)
        .bind(club_id)
        .fetch_one(&self.pool)
        .await
        .unwrap_or(0)
    }

    pub async fn insert_push_subscription(
        &self,
        account_id: &str,
        club_id: &str,
        endpoint: &str,
        p256dh: &str,
        auth: &str,
    ) -> Result<String, DbError> {
        let count = self.push_subscription_count(account_id, club_id).await;
        if count as usize >= MAX_PUSH_SUBSCRIPTIONS_PER_USER {
            return Err(sqlx::Error::RowNotFound);
        }
        let id = new_id();
        let now = now_ms();
        sqlx::query(
            "INSERT INTO web_push_subscriptions (id, account_id, club_id, endpoint, p256dh, auth, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (endpoint) DO UPDATE SET
               account_id = excluded.account_id,
               club_id = excluded.club_id,
               p256dh = excluded.p256dh,
               auth = excluded.auth",
        )
        .bind(&id)
        .bind(account_id)
        .bind(club_id)
        .bind(endpoint)
        .bind(p256dh)
        .bind(auth)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(id)
    }

    pub async fn delete_push_subscription(
        &self,
        account_id: &str,
        endpoint: &str,
    ) -> Result<(), DbError> {
        sqlx::query("DELETE FROM web_push_subscriptions WHERE account_id = $1 AND endpoint = $2")
            .bind(account_id)
            .bind(endpoint)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn push_subscriptions_for_club_ops(&self, club_id: &str) -> Vec<PushSubscriptionRow> {
        let rows = sqlx::query_as::<_, (String, String, String, String)>(
            "SELECT id, endpoint, p256dh, auth FROM web_push_subscriptions WHERE club_id = $1",
        )
        .bind(club_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        rows.into_iter()
            .map(|(id, endpoint, p256dh, auth)| PushSubscriptionRow {
                id,
                endpoint,
                p256dh,
                auth,
            })
            .collect()
    }

    pub async fn push_subscriptions_for_account_club(
        &self,
        account_id: &str,
        club_id: &str,
    ) -> Vec<PushSubscriptionRow> {
        let rows = sqlx::query_as::<_, (String, String, String, String)>(
            "SELECT id, endpoint, p256dh, auth FROM web_push_subscriptions
             WHERE account_id = $1 AND club_id = $2",
        )
        .bind(account_id)
        .bind(club_id)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();
        rows.into_iter()
            .map(|(id, endpoint, p256dh, auth)| PushSubscriptionRow {
                id,
                endpoint,
                p256dh,
                auth,
            })
            .collect()
    }

    pub async fn delete_push_subscription_by_endpoint(
        &self,
        endpoint: &str,
    ) -> Result<(), DbError> {
        sqlx::query("DELETE FROM web_push_subscriptions WHERE endpoint = $1")
            .bind(endpoint)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

pub async fn fanout_account_test_push(
    db: &ClubDb,
    push: &WebPushService,
    account_id: &str,
    club_id: &str,
) -> u32 {
    let subs = db
        .push_subscriptions_for_account_club(account_id, club_id)
        .await;
    let payload = serde_json::json!({
        "type": "test",
        "message": "flight_vis test push",
    });
    let options = super::web_push::PushSendOptions {
        ttl: 60,
        urgency: "normal",
        topic: Some("flight-vis-test".into()),
    };
    let mut sent = 0u32;
    for sub in subs {
        match push
            .send_json(&sub.endpoint, &sub.p256dh, &sub.auth, &payload, &options)
            .await
        {
            Ok(()) => sent += 1,
            Err(PushSendError::Gone) => {
                let _ = db.delete_push_subscription_by_endpoint(&sub.endpoint).await;
            }
            Err(e) => eprintln!("warn: test push failed: {e:?}"),
        }
    }
    sent
}
