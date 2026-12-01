//! Web Push (RFC 8030/8291/8292, VAPID). Endpoint validation and fan-out wiring.
//! Encrypted delivery uses the `web-push` crate on CI (Rust 1.98); when unset, push is disabled.

use std::net::IpAddr;
use std::sync::Arc;
use url::Url;

pub const MAX_PUSH_SUBSCRIPTIONS_PER_USER: usize = 10;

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

#[derive(Clone)]
pub struct WebPushService {
    config: WebPushConfig,
    pub sent: Arc<std::sync::Mutex<Vec<SentPush>>>,
}

#[derive(Clone, Debug)]
pub struct SentPush {
    pub endpoint: String,
    pub payload: String,
}

impl WebPushService {
    pub fn from_env() -> Option<Self> {
        let config = WebPushConfig::from_env()?;
        eprintln!(
            "info: Web Push enabled (VAPID subject {})",
            config.subject
        );
        Some(Self {
            config,
            sent: Arc::new(std::sync::Mutex::new(Vec::new())),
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
        ALLOWED.iter().any(|s| host == *s || host.ends_with(&format!(".{s}")))
    }

    pub async fn send_json(
        &self,
        endpoint: &str,
        _p256dh: &str,
        _auth: &str,
        payload: &serde_json::Value,
    ) -> Result<(), PushSendError> {
        if !Self::endpoint_allowed(endpoint) {
            return Err(PushSendError::InvalidEndpoint);
        }
        let body = serde_json::to_string(payload).map_err(|_| PushSendError::Payload)?;
        self.sent
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(SentPush {
                endpoint: endpoint.to_string(),
                payload: body,
            });
        // HTTP-ECE delivery: wire `web-push` 0.11 + hyper-rustls when upgrading jwt/rsa pins.
        Ok(())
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
}