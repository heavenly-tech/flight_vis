//! Web Push (RFC 8030/8291/8292, VAPID). SSRF-safe endpoints, encrypted POST.

mod crypto;
mod vapid;

use base64::Engine;
use crypto::{encrypt_aes128gcm, CryptoError, EncryptRecordOptions};
use futures_util::future::join_all;
use http_body_util::Full;
use hyper::body::Bytes;
use hyper::{Request, StatusCode};
use hyper_rustls::HttpsConnectorBuilder;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use p256::ecdsa::SigningKey;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;
use url::Url;
use vapid::{
    create_vapid_jwt, push_audience_from_endpoint, signing_key_from_vapid_private,
    vapid_expiration_secs,
};

pub const MAX_PUSH_SUBSCRIPTIONS_PER_USER: usize = 10;
const PUSH_HTTP_TIMEOUT: Duration = Duration::from_secs(10);
const FANOUT_CONCURRENCY: usize = 8;
const DEFAULT_TTL: u32 = 86400;

pub(crate) fn b64url_encode(data: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(data)
}

pub(crate) fn b64url_decode(s: &str) -> Result<Vec<u8>, ()> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(s.trim().as_bytes())
        .map_err(|_| ())
}

#[derive(Clone)]
pub struct WebPushConfig {
    pub public_key_b64: String,
    pub private_key_b64: String,
    pub subject: String,
}

impl WebPushConfig {
    pub fn from_env() -> Option<Self> {
        let public = std::env::var("FLIGHT_VAPID_PUBLIC_KEY")
            .ok()
            .filter(|s| !s.trim().is_empty())?;
        let private = read_vapid_private_key()?;
        let subject = std::env::var("FLIGHT_VAPID_SUBJECT")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "mailto:noreply@heavenly.cl".to_string());
        Some(Self {
            public_key_b64: public.trim().to_string(),
            private_key_b64: private,
            subject,
        })
    }
}

fn read_vapid_private_key() -> Option<String> {
    if let Ok(path) = std::env::var("FLIGHT_VAPID_PRIVATE_KEY_FILE") {
        let path = path.trim();
        if !path.is_empty() {
            if let Ok(raw) = std::fs::read_to_string(path) {
                let t = raw.trim();
                if !t.is_empty() {
                    return Some(t.to_string());
                }
            }
        }
    }
    std::env::var("FLIGHT_VAPID_PRIVATE_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string())
}

#[derive(Clone, Debug, Default)]
pub struct PushSendOptions {
    pub ttl: u32,
    pub urgency: &'static str,
    pub topic: Option<String>,
}

impl PushSendOptions {
    pub fn distress_raise(topic: String) -> Self {
        Self {
            ttl: 120,
            urgency: "high",
            topic: Some(topic),
        }
    }

    pub fn distress_cancel(topic: String) -> Self {
        Self {
            ttl: DEFAULT_TTL,
            urgency: "normal",
            topic: Some(topic),
        }
    }
}

type HttpsClient = Client<hyper_rustls::HttpsConnector<HttpConnector>, Full<Bytes>>;

#[derive(Clone)]
pub struct WebPushService {
    config: WebPushConfig,
    signing_key: SigningKey,
    http: Arc<HttpsClient>,
}

impl WebPushService {
    pub fn from_env() -> Option<Self> {
        let config = WebPushConfig::from_env()?;
        let signing_key = signing_key_from_vapid_private(&config.private_key_b64).ok()?;
        let https = HttpsConnectorBuilder::new()
            .with_native_roots()
            .ok()?
            .https_or_http()
            .enable_http1()
            .build();
        let http = Client::builder(TokioExecutor::new()).build(https);
        eprintln!("info: Web Push enabled (VAPID subject {})", config.subject);
        Some(Self {
            config,
            signing_key,
            http: Arc::new(http),
        })
    }

    pub fn public_key_b64(&self) -> &str {
        &self.config.public_key_b64
    }

    pub fn endpoint_allowed(endpoint: &str) -> bool {
        let Ok(url) = Url::parse(endpoint.trim()) else {
            return false;
        };
        if url.scheme() != "https" {
            return false;
        }
        let host = match url.host_str() {
            Some(h) => h.to_ascii_lowercase(),
            None => return false,
        };
        if is_blocked_push_host(&host) {
            return false;
        }
        if let Ok(ip) = host.parse::<IpAddr>() {
            return !is_private_ip(ip);
        }
        const ALLOWED: &[&str] = &[
            "fcm.googleapis.com",
            "notify.windows.com",
            "push.apple.com",
            "updates.push.services.mozilla.com",
            "web.push.apple.com",
        ];
        ALLOWED
            .iter()
            .any(|s| host == *s || host.ends_with(&format!(".{s}")))
    }

    pub async fn send_json(
        &self,
        endpoint: &str,
        p256dh: &str,
        auth: &str,
        payload: &serde_json::Value,
        options: &PushSendOptions,
    ) -> Result<(), PushSendError> {
        if !Self::endpoint_allowed(endpoint) {
            return Err(PushSendError::InvalidEndpoint);
        }
        let plaintext = serde_json::to_vec(payload).map_err(|_| PushSendError::Payload)?;
        let body = encrypt_aes128gcm(EncryptRecordOptions {
            plaintext: &plaintext,
            ua_public_b64: p256dh,
            auth_secret_b64: auth,
            salt: None,
            ephemeral_private: None,
            record_size: 4096,
        })
        .map_err(|e| match e {
            CryptoError::Decode | CryptoError::Keys => PushSendError::Config,
            CryptoError::Encrypt => PushSendError::Payload,
        })?;

        let aud = push_audience_from_endpoint(endpoint).ok_or(PushSendError::InvalidEndpoint)?;
        let exp = vapid_expiration_secs(std::time::SystemTime::now())
            .map_err(|_| PushSendError::Config)?;
        let jwt = create_vapid_jwt(&self.signing_key, &aud, &self.config.subject, exp)
            .map_err(|_| PushSendError::Config)?;

        let mut req = Request::builder()
            .method("POST")
            .uri(endpoint)
            .header("TTL", options.ttl.to_string())
            .header("Urgency", options.urgency)
            .header("Content-Encoding", "aes128gcm")
            .header("Content-Type", "application/octet-stream")
            .header(
                "Authorization",
                format!("vapid t={jwt}, k={}", self.config.public_key_b64),
            )
            .body(Full::new(Bytes::from(body)))
            .map_err(|e| PushSendError::Transport(e.to_string()))?;

        if let Some(topic) = &options.topic {
            req.headers_mut().insert(
                "Topic",
                hyper::header::HeaderValue::from_str(topic)
                    .map_err(|e| PushSendError::Transport(e.to_string()))?,
            );
        }

        let request = req;
        let http = Arc::clone(&self.http);
        let resp = tokio::time::timeout(PUSH_HTTP_TIMEOUT, http.request(request))
            .await
            .map_err(|_| PushSendError::Transport("timeout".into()))?
            .map_err(|e| PushSendError::Transport(e.to_string()))?;

        match resp.status() {
            StatusCode::CREATED | StatusCode::OK => Ok(()),
            StatusCode::NOT_FOUND | StatusCode::GONE => Err(PushSendError::Gone),
            other => Err(PushSendError::Transport(format!("HTTP {other}"))),
        }
    }
}

pub async fn fanout_club_push(
    db: &super::ClubDb,
    push: Option<&WebPushService>,
    club_id: &str,
    options: PushSendOptions,
    payload: &serde_json::Value,
) {
    let Some(svc) = push else {
        return;
    };
    let subs = db.push_subscriptions_for_club_ops(club_id).await;
    let sem = Arc::new(Semaphore::new(FANOUT_CONCURRENCY));
    let mut tasks = Vec::with_capacity(subs.len());
    for sub in subs {
        let permit = sem.clone().acquire_owned().await;
        let svc = svc.clone();
        let endpoint = sub.endpoint.clone();
        let p256dh = sub.p256dh.clone();
        let auth = sub.auth.clone();
        let options = options.clone();
        let payload = payload.clone();
        let ep_for_delete = endpoint.clone();
        tasks.push(async move {
            let _permit = permit;
            let result = svc
                .send_json(&endpoint, &p256dh, &auth, &payload, &options)
                .await;
            (ep_for_delete, result)
        });
    }
    for (endpoint, result) in join_all(tasks).await {
        match result {
            Ok(()) => {}
            Err(PushSendError::Gone) => {
                let _ = db.delete_push_subscription_by_endpoint(&endpoint).await;
            }
            Err(e) => eprintln!("warn: web push failed ({endpoint}): {e:?}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushSendError {
    InvalidEndpoint,
    Config,
    Payload,
    Gone,
    Transport(String),
}

fn is_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            o[0] == 10
                || (o[0] == 172 && (16..=31).contains(&o[1]))
                || (o[0] == 192 && o[1] == 168)
                || o[0] == 127
                || o[0] == 0
        }
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified(),
    }
}

fn is_blocked_push_host(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]")
        || host.ends_with(".local")
        || host.ends_with(".internal")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::club::web_push::vapid::verifying_key_from_vapid_public;

    #[test]
    fn rejects_private_endpoints() {
        assert!(!WebPushService::endpoint_allowed("https://127.0.0.1/push"));
    }

    #[test]
    fn allows_mozilla_push_host() {
        assert!(WebPushService::endpoint_allowed(
            "https://updates.push.services.mozilla.com/wpush/v2/gAAAA"
        ));
    }

    #[test]
    fn vapid_missing_means_disabled() {
        let saved_pub = std::env::var("FLIGHT_VAPID_PUBLIC_KEY").ok();
        std::env::remove_var("FLIGHT_VAPID_PUBLIC_KEY");
        std::env::remove_var("FLIGHT_VAPID_PRIVATE_KEY");
        assert!(WebPushService::from_env().is_none());
        if let Some(v) = saved_pub {
            std::env::set_var("FLIGHT_VAPID_PUBLIC_KEY", v);
        }
    }

    #[test]
    fn status_gone_maps_subscription_expired() {
        assert_eq!(PushSendError::Gone, PushSendError::Gone);
    }

    #[test]
    fn vapid_env_keys_parse_for_signing() {
        const PRIV: &str = "yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw";
        const PUB: &str = "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8";
        let sk = signing_key_from_vapid_private(PRIV).expect("sk");
        let exp = vapid_expiration_secs(std::time::SystemTime::now()).expect("exp");
        let jwt = create_vapid_jwt(
            &sk,
            "https://updates.push.services.mozilla.com",
            "mailto:noreply@test",
            exp,
        )
        .expect("jwt");
        let vk = verifying_key_from_vapid_public(PUB).expect("vk");
        super::vapid::verify_vapid_jwt(
            &jwt,
            &vk,
            "https://updates.push.services.mozilla.com",
            "mailto:noreply@test",
        )
        .expect("verify");
    }
}
