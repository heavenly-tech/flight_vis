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
pub const MAX_PUSH_SUBSCRIBE_BODY: usize = 4096;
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

/// Validate Web Push subscription `p256dh` (65-byte uncompressed point) and `auth` (16 bytes).
pub fn validate_subscription_keys(p256dh_b64: &str, auth_b64: &str) -> Result<(), ()> {
    let p256dh = b64url_decode(p256dh_b64)?;
    if p256dh.len() != 65 || p256dh[0] != 0x04 {
        return Err(());
    }
    let auth = b64url_decode(auth_b64)?;
    if auth.len() != 16 {
        return Err(());
    }
    Ok(())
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
    let path = std::env::var("FLIGHT_VAPID_PRIVATE_KEY_FILE")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())?;
    let meta = std::fs::metadata(&path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            eprintln!(
                "warn: Web Push disabled: VAPID private key file {path} is group/world accessible"
            );
            return None;
        }
    }
    let raw = std::fs::read_to_string(&path).ok()?;
    let t = raw.trim();
    if t.is_empty() {
        eprintln!("warn: Web Push disabled: VAPID private key file {path} is empty");
        return None;
    }
    Some(t.to_string())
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
        if !url.username().is_empty() || url.password().is_some() {
            return false;
        }
        match url.port() {
            None | Some(443) => {}
            Some(_) => return false,
        }
        push_url_host_allowed(&url)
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

pub fn endpoint_log_host(endpoint: &str) -> String {
    Url::parse(endpoint.trim())
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| "unknown".into())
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
        let host = endpoint_log_host(&endpoint);
        tasks.push(async move {
            let _permit = permit;
            let result = svc
                .send_json(&endpoint, &p256dh, &auth, &payload, &options)
                .await;
            (ep_for_delete, host, result)
        });
    }
    for (endpoint, host, result) in join_all(tasks).await {
        match result {
            Ok(()) => {}
            Err(PushSendError::Gone) => {
                let _ = db.delete_push_subscription_by_endpoint(&endpoint).await;
            }
            Err(e) => eprintln!("warn: web push failed (host {host}): {e:?}"),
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

fn push_url_host_allowed(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => {
            let ip = IpAddr::V4(ip);
            if is_private_or_non_public_ip(ip) {
                return false;
            }
            false
        }
        Some(url::Host::Ipv6(ip)) => {
            let ip = IpAddr::V6(ip);
            if is_private_or_non_public_ip(ip) {
                return false;
            }
            false
        }
        Some(url::Host::Domain(host)) => {
            if host_is_ip_literal(host) {
                if let Ok(ip) = host
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .parse::<IpAddr>()
                {
                    return !is_private_or_non_public_ip(ip);
                }
                return false;
            }
            push_hostname_allowed(&host.to_ascii_lowercase())
        }
        None => false,
    }
}

fn host_is_ip_literal(host: &str) -> bool {
    if host.starts_with('[') && host.ends_with(']') {
        return host[1..host.len() - 1].parse::<IpAddr>().is_ok();
    }
    host.parse::<IpAddr>().is_ok()
}

fn push_hostname_allowed(host: &str) -> bool {
    if is_blocked_push_host(host) {
        return false;
    }
    if host == "fcm.googleapis.com" {
        return true;
    }
    if host == "notify.windows.com" || host.ends_with(".notify.windows.com") {
        return true;
    }
    if host == "updates.push.services.mozilla.com" || host.ends_with(".push.services.mozilla.com") {
        return true;
    }
    if host == "web.push.apple.com" {
        return true;
    }
    if host == "push.apple.com" || host.ends_with(".push.apple.com") {
        return true;
    }
    false
}

pub(crate) fn is_private_or_non_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            if o[0] == 0 {
                return true;
            }
            if o[0] == 127 {
                return true;
            }
            if o[0] == 10 {
                return true;
            }
            if o[0] == 172 && (16..=31).contains(&o[1]) {
                return true;
            }
            if o[0] == 192 && o[1] == 168 {
                return true;
            }
            if o[0] == 169 && o[1] == 254 {
                return true;
            }
            if o[0] == 100 && (64..=127).contains(&o[1]) {
                return true;
            }
            false
        }
        IpAddr::V6(v6) => {
            if v6.is_unspecified() || v6.is_loopback() {
                return true;
            }
            let o = v6.octets();
            if (o[0] & 0xfe) == 0xfc {
                return true;
            }
            if o[0] == 0xfe && (o[1] & 0xc0) == 0x80 {
                return true;
            }
            if o[0] == 0
                && o[1] == 0
                && o[2] == 0
                && o[3] == 0
                && o[4] == 0
                && o[5] == 0
                && o[6] == 0
                && o[7] == 0
                && o[8] == 0
                && o[9] == 0
                && o[10] == 0xff
                && o[11] == 0xff
            {
                let v4 = u32::from_be_bytes([o[12], o[13], o[14], o[15]]);
                return is_private_or_non_public_ip(IpAddr::from(std::net::Ipv4Addr::from(v4)));
            }
            false
        }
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
    use std::net::Ipv4Addr;

    #[test]
    fn rejects_ip_literal_endpoints() {
        assert!(!WebPushService::endpoint_allowed("https://127.0.0.1/push"));
        assert!(!WebPushService::endpoint_allowed("https://8.8.8.8/push"));
        assert!(!WebPushService::endpoint_allowed("https://[::1]/push"));
    }

    #[test]
    fn allows_mozilla_push_host() {
        assert!(WebPushService::endpoint_allowed(
            "https://updates.push.services.mozilla.com/wpush/v2/gAAAA"
        ));
        assert!(WebPushService::endpoint_allowed(
            "https://foo.push.services.mozilla.com/wpush/v2/gAAAA"
        ));
    }

    #[test]
    fn rejects_ssrf_style_hostnames() {
        assert!(!WebPushService::endpoint_allowed(
            "https://evil.example.com/push"
        ));
        assert!(!WebPushService::endpoint_allowed(
            "https://127.0.0.1.nip.io/push"
        ));
    }

    #[test]
    fn rejects_userinfo_and_non_443_ports() {
        assert!(!WebPushService::endpoint_allowed(
            "https://user:pass@updates.push.services.mozilla.com/wpush/v2/x"
        ));
        assert!(!WebPushService::endpoint_allowed(
            "https://updates.push.services.mozilla.com:8443/wpush/v2/x"
        ));
    }

    #[test]
    fn cgnat_100_64_range_boundary() {
        assert!(is_private_or_non_public_ip(IpAddr::V4(Ipv4Addr::new(
            100, 127, 1, 1
        ))));
        assert!(!is_private_or_non_public_ip(IpAddr::V4(Ipv4Addr::new(
            100, 128, 1, 1
        ))));
    }

    #[test]
    fn private_ip_ranges_for_defence_in_depth() {
        assert!(is_private_or_non_public_ip(IpAddr::V4(Ipv4Addr::new(
            10, 1, 2, 3
        ))));
        assert!(is_private_or_non_public_ip(IpAddr::V4(Ipv4Addr::new(
            127, 0, 0, 1
        ))));
        assert!(is_private_or_non_public_ip(IpAddr::V4(Ipv4Addr::new(
            0, 0, 0, 1
        ))));
        assert!(is_private_or_non_public_ip(IpAddr::V4(Ipv4Addr::new(
            169, 254, 1, 1
        ))));
        assert!(is_private_or_non_public_ip(IpAddr::V4(Ipv4Addr::new(
            100, 64, 1, 1
        ))));
        assert!(is_private_or_non_public_ip("::1".parse().unwrap()));
        assert!(is_private_or_non_public_ip("fc00::1".parse().unwrap()));
        assert!(is_private_or_non_public_ip("fe80::1".parse().unwrap()));
        assert!(is_private_or_non_public_ip(
            "::ffff:127.0.0.1".parse().unwrap()
        ));
    }

    #[test]
    #[serial_test::serial]
    fn vapid_from_env_builds_https_client_without_crypto_provider_panic() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let signing_key = SigningKey::random(&mut rand::thread_rng());
        let priv_b64 = b64url_encode(&signing_key.to_bytes());
        let pub_b64 = b64url_encode(
            signing_key
                .verifying_key()
                .to_encoded_point(false)
                .as_bytes(),
        );
        let file = tempfile::NamedTempFile::new().expect("temp vapid key");
        std::fs::write(file.path(), priv_b64.as_bytes()).expect("write key");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(file.path())
                .expect("metadata")
                .permissions();
            perms.set_mode(0o600);
            std::fs::set_permissions(file.path(), perms).expect("chmod");
        }
        let saved_pub = std::env::var("FLIGHT_VAPID_PUBLIC_KEY").ok();
        let saved_priv = std::env::var("FLIGHT_VAPID_PRIVATE_KEY_FILE").ok();
        let saved_sub = std::env::var("FLIGHT_VAPID_SUBJECT").ok();
        std::env::set_var("FLIGHT_VAPID_PUBLIC_KEY", &pub_b64);
        std::env::set_var(
            "FLIGHT_VAPID_PRIVATE_KEY_FILE",
            file.path().to_str().expect("utf8 path"),
        );
        std::env::set_var("FLIGHT_VAPID_SUBJECT", "mailto:webpush-test@heavenly.cl");
        let service = WebPushService::from_env();
        assert!(service.is_some(), "expected Web Push to initialize");
        restore_vapid_env(saved_pub, saved_priv, saved_sub);
    }

    fn restore_vapid_env(
        saved_pub: Option<String>,
        saved_priv: Option<String>,
        saved_sub: Option<String>,
    ) {
        restore_env_var("FLIGHT_VAPID_PUBLIC_KEY", saved_pub);
        restore_env_var("FLIGHT_VAPID_PRIVATE_KEY_FILE", saved_priv);
        restore_env_var("FLIGHT_VAPID_SUBJECT", saved_sub);
    }

    fn restore_env_var(name: &str, saved: Option<String>) {
        if let Some(v) = saved {
            std::env::set_var(name, v);
        } else {
            std::env::remove_var(name);
        }
    }

    #[test]
    fn vapid_missing_means_disabled() {
        let saved_pub = std::env::var("FLIGHT_VAPID_PUBLIC_KEY").ok();
        std::env::remove_var("FLIGHT_VAPID_PUBLIC_KEY");
        std::env::remove_var("FLIGHT_VAPID_PRIVATE_KEY_FILE");
        assert!(WebPushService::from_env().is_none());
        if let Some(v) = saved_pub {
            std::env::set_var("FLIGHT_VAPID_PUBLIC_KEY", v);
        }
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

    #[test]
    fn subscription_keys_validation() {
        const UA: &str = "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
        const AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";
        assert!(validate_subscription_keys(UA, AUTH).is_ok());
        assert!(validate_subscription_keys("short", AUTH).is_err());
    }
}
