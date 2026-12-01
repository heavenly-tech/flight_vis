//! RFC 8292 VAPID ES256 JWT (`aud` = push origin, `sub`, `exp` under 24h).

use base64::Engine;
use ecdsa::signature::{Signer, Verifier};
use p256::ecdsa::{Signature, SigningKey, VerifyingKey};
use p256::SecretKey;
use std::time::{SystemTime, UNIX_EPOCH};

use super::b64url_decode;
use super::b64url_encode;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VapidError {
    Decode,
    Config,
    #[allow(dead_code)]
    Sign,
}

pub fn signing_key_from_vapid_private(private_b64: &str) -> Result<SigningKey, VapidError> {
    let raw = b64url_decode(private_b64).map_err(|_| VapidError::Decode)?;
    let sk = SecretKey::from_slice(&raw).map_err(|_| VapidError::Decode)?;
    Ok(SigningKey::from(&sk))
}

#[allow(dead_code)]
pub fn verifying_key_from_vapid_public(public_b64: &str) -> Result<VerifyingKey, VapidError> {
    let raw = b64url_decode(public_b64).map_err(|_| VapidError::Decode)?;
    VerifyingKey::from_sec1_bytes(&raw).map_err(|_| VapidError::Decode)
}

/// `aud` must be the push service origin (scheme + host, no path).
pub fn create_vapid_jwt(
    signing_key: &SigningKey,
    aud: &str,
    subject: &str,
    exp_unix: u64,
) -> Result<String, VapidError> {
    let header = br#"{"typ":"JWT","alg":"ES256"}"#;
    let sub_json = serde_json::to_string(subject).map_err(|_| VapidError::Config)?;
    let payload = format!(r#"{{"aud":"{aud}","exp":{exp_unix},"sub":{sub_json}}}"#);
    let signing_input = format!(
        "{}.{}",
        b64url_encode(header),
        b64url_encode(payload.as_bytes())
    );
    sign_jwt_es256(signing_key, &signing_input)
}

fn sign_jwt_es256(signing_key: &SigningKey, signing_input: &str) -> Result<String, VapidError> {
    let sig: Signature = signing_key.sign(signing_input.as_bytes());
    Ok(format!(
        "{}.{}",
        signing_input,
        b64url_encode(&sig.to_bytes())
    ))
}

pub fn vapid_expiration_secs(now: SystemTime) -> Result<u64, VapidError> {
    let now = now
        .duration_since(UNIX_EPOCH)
        .map_err(|_| VapidError::Config)?
        .as_secs();
    Ok(now + 12 * 3600)
}

pub fn push_audience_from_endpoint(endpoint: &str) -> Option<String> {
    let url = url::Url::parse(endpoint.trim()).ok()?;
    let host = url.host_str()?;
    let default_port = if url.scheme() == "https" { 443 } else { 80 };
    let port = url.port().unwrap_or(default_port);
    if port == default_port {
        Some(format!("{}://{}", url.scheme(), host))
    } else {
        Some(format!("{}://{}:{}", url.scheme(), host, port))
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn verify_vapid_jwt(
    jwt: &str,
    vk: &VerifyingKey,
    expected_aud: &str,
    expected_sub: &str,
) -> Result<(), VapidError> {
    let (signing_input, sig_b64) = jwt.rsplit_once('.').ok_or(VapidError::Decode)?;
    let head_payload = signing_input.split_once('.').ok_or(VapidError::Decode)?;
    let _header = base64_decode_url(head_payload.0)?;
    let payload_bytes = base64_decode_url(head_payload.1)?;
    let payload: serde_json::Value =
        serde_json::from_slice(&payload_bytes).map_err(|_| VapidError::Decode)?;
    let aud = payload
        .get("aud")
        .and_then(|v| v.as_str())
        .ok_or(VapidError::Decode)?;
    let sub = payload
        .get("sub")
        .and_then(|v| v.as_str())
        .ok_or(VapidError::Decode)?;
    let exp = payload
        .get("exp")
        .and_then(|v| v.as_u64())
        .ok_or(VapidError::Decode)?;
    if aud != expected_aud || sub != expected_sub {
        return Err(VapidError::Decode);
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| VapidError::Config)?
        .as_secs();
    if exp <= now || exp > now + 24 * 3600 {
        return Err(VapidError::Decode);
    }
    let sig_raw = base64_decode_url(sig_b64)?;
    if sig_raw.len() != 64 {
        return Err(VapidError::Decode);
    }
    let sig = Signature::from_slice(&sig_raw).map_err(|_| VapidError::Decode)?;
    vk.verify(signing_input.as_bytes(), &sig)
        .map_err(|_| VapidError::Decode)?;
    Ok(())
}

fn base64_decode_url(s: &str) -> Result<Vec<u8>, VapidError> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(s.as_bytes())
        .map_err(|_| VapidError::Decode)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_audience_includes_non_default_port() {
        let aud = push_audience_from_endpoint(
            "https://updates.push.services.mozilla.com:8443/wpush/v2/x",
        )
        .expect("aud");
        assert_eq!(aud, "https://updates.push.services.mozilla.com:8443");
    }

    #[test]
    fn vapid_jwt_verifies_with_public_key() {
        const PRIV: &str = "yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw";
        const PUB: &str = "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8";
        const AUD: &str = "https://push.example.net";
        const SUB: &str = "mailto:admin@example.com";

        let sk = signing_key_from_vapid_private(PRIV).expect("sk");
        let vk = verifying_key_from_vapid_public(PUB).expect("vk");
        let exp = vapid_expiration_secs(SystemTime::now()).expect("exp");
        let jwt = create_vapid_jwt(&sk, AUD, SUB, exp).expect("jwt");
        verify_vapid_jwt(&jwt, &vk, AUD, SUB).expect("verify");
    }
}
