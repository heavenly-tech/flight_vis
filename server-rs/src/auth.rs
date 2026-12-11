//! Session auth with byte-parity to the Node implementation: identical cookie
//! format (`v1.{exp}.{hmac-sha256-hex}`), key derivation, timing-safe
//! comparison, 7-day TTL, cookie flags, redirect sanitizing, and login flows.
use hmac::{Hmac, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;

pub const COOKIE: &str = "fv_session";
pub const TTL_SEC: u64 = 7 * 24 * 3600;
const SALT: &[u8] = b"flight-vis-login-v1";

fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0xf) as usize] as char);
    }
    out
}

fn sign_key(secret: &str) -> Vec<u8> {
    use sha2::Digest;
    let mut hasher = Sha256::new();
    hasher.update(SALT);
    hasher.update(secret.as_bytes());
    hasher.finalize().to_vec()
}

fn hmac_hex(key: &[u8], payload: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("hmac key");
    mac.update(payload.as_bytes());
    hex(&mac.finalize().into_bytes())
}

fn sha256_hex(input: &str) -> String {
    use sha2::Digest;
    hex(&Sha256::digest(input.as_bytes()))
}

fn timing_equal(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.ct_eq(b).into()
}

#[derive(Clone)]
pub struct Auth {
    password: String,
}

impl Auth {
    pub fn from_env() -> Self {
        Self {
            password: std::env::var("FLIGHT_VIS_PASSWORD")
                .unwrap_or_default()
                .trim()
                .to_string(),
        }
    }

    #[cfg(test)]
    pub fn with_password(password: impl Into<String>) -> Self {
        Self {
            password: password.into().trim().to_string(),
        }
    }

    pub fn configured(&self) -> bool {
        !self.password.is_empty()
    }

    pub fn mint(&self, now: u64) -> String {
        let exp = now + TTL_SEC;
        let payload = format!("v1.{exp}");
        let sig = hmac_hex(&sign_key(&self.password), &payload);
        format!("{payload}.{sig}")
    }

    pub fn check_password(&self, candidate: &str) -> bool {
        if !self.configured() {
            return false;
        }
        timing_equal(
            sha256_hex(&self.password).as_bytes(),
            sha256_hex(candidate).as_bytes(),
        )
    }

    pub fn verify(&self, token: &str, now: u64) -> bool {
        if !self.configured() || token.is_empty() {
            return false;
        }
        let mut parts = token.split('.');
        let (Some(tag), Some(exp_raw), Some(sig), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return false;
        };
        if tag != "v1" {
            return false;
        }
        let Ok(exp) = exp_raw.parse::<u64>() else {
            return false;
        };
        let payload = format!("v1.{exp_raw}");
        let expect = hmac_hex(&sign_key(&self.password), &payload);
        if !timing_equal(expect.as_bytes(), sig.as_bytes()) {
            return false;
        }
        exp > now
    }
}

pub fn parse_cookie(header: Option<&str>) -> Option<String> {
    let header = header?;
    for part in header.split(';') {
        let part = part.trim();
        let mut kv = part.splitn(2, '=');
        let key = kv.next().unwrap_or("");
        let value = kv.next().unwrap_or("");
        if key == COOKIE {
            return Some(value.to_string());
        }
    }
    None
}

/// Decode `%`-escapes in a query parameter or path segment (UTF-8 lossy).
pub(crate) fn percent_decode_query_value(s: &str) -> String {
    percent_decode_path(s)
}

fn percent_decode_path(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(byte) =
                u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""), 16)
            {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn has_unsafe_path_chars(s: &str) -> bool {
    s.bytes().any(|b| b < 0x20 || b == 0x7f) || s.contains('\\')
}

const LEGACY_KIOSK_LAYOUT_ADMIN: &str = "/club-admin-kiosk-layout.html";

pub fn login_destination_after_account_auth(input: &str) -> String {
    let safe = safe_next(input);
    if safe == LEGACY_KIOSK_LAYOUT_ADMIN {
        return "/club-screen.html?layoutEdit=1".to_string();
    }
    if let Some(query) = safe.strip_prefix(&format!("{LEGACY_KIOSK_LAYOUT_ADMIN}?")) {
        return format!("/club-screen.html?layoutEdit=1&{query}");
    }
    safe
}

/// Default signed-in landing when `next` normalizes to `/` (map-first home).
pub const ACCOUNT_HOME_PATH: &str = "/home.html";

pub fn account_login_landing_path(input: &str) -> String {
    let dest = login_destination_after_account_auth(input);
    if dest == "/" {
        ACCOUNT_HOME_PATH.to_string()
    } else {
        dest
    }
}

pub fn safe_next(input: &str) -> String {
    let raw = input.trim();
    let value = percent_decode_path(raw);
    if has_unsafe_path_chars(raw) || has_unsafe_path_chars(&value) {
        return "/".to_string();
    }
    if !value.starts_with('/') || value.starts_with("//") {
        return "/".to_string();
    }
    if value.contains("://") {
        return "/".to_string();
    }
    if value == "/login" || value.starts_with("/login?") {
        return "/".to_string();
    }
    if value == "/club-login.html" || value.starts_with("/club-login.html?") {
        return "/".to_string();
    }
    if value == "/login-legacy.html" || value.starts_with("/login-legacy.html?") {
        return "/".to_string();
    }
    if value == "/login/legacy" || value.starts_with("/login/legacy?") {
        return "/".to_string();
    }
    if value == "/login.html" || value.starts_with("/login.html?") {
        return "/".to_string();
    }
    value.to_string()
}

pub fn set_cookie_header(token: &str, secure: bool) -> String {
    let mut flags = format!("{COOKIE}={token}; Path=/; Max-Age={TTL_SEC}; HttpOnly; SameSite=Lax");
    if secure {
        flags.push_str("; Secure");
    }
    flags
}

pub fn clear_cookie_header(secure: bool) -> String {
    let mut flags = format!("{COOKIE}=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax");
    if secure {
        flags.push_str("; Secure");
    }
    flags
}

pub fn is_secure_request(forwarded_proto: Option<&str>) -> bool {
    forwarded_proto
        .unwrap_or("")
        .split(',')
        .next()
        .map(str::trim)
        .map(|proto| proto.eq_ignore_ascii_case("https"))
        .unwrap_or(false)
}

/// Exact media type match (case-insensitive); parameters such as `charset` are ignored.
pub fn media_type_is_json(value: &str) -> bool {
    media_type_exact(value, "application/json")
}

pub fn media_type_is_form_urlencoded(value: &str) -> bool {
    media_type_exact(value, "application/x-www-form-urlencoded")
}

pub fn media_type_is_text_plain(value: &str) -> bool {
    media_type_exact(value, "text/plain")
}

fn media_type_exact(value: &str, expected: &str) -> bool {
    value
        .split(';')
        .next()
        .map(str::trim)
        .is_some_and(|m| m.eq_ignore_ascii_case(expected))
}

pub fn accept_wants_json(accept: &str) -> bool {
    accept
        .split(',')
        .any(|part| media_type_is_json(part.trim()))
}

pub fn wants_json(accept: &str, content_type: &str) -> bool {
    accept_wants_json(accept) || media_type_is_json(content_type)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Cross-implementation vector generated by server/auth.mjs with
    // FLIGHT_VIS_PASSWORD=secret at now=1700000000.
    const VECTOR_TOKEN: &str =
        "v1.1700604800.c8dfb2b0d238c9e31dfe63622d8cd6975c0bc3be1c3052a7525f4adea25774ee";

    #[test]
    fn token_is_byte_identical_to_node() {
        let auth = Auth::with_password("secret");
        assert_eq!(auth.mint(1_700_000_000), VECTOR_TOKEN);
    }

    #[test]
    fn rejects_when_password_unset() {
        let auth = Auth::with_password("");
        assert!(!auth.configured());
        assert!(!auth.check_password("anything"));
        assert!(!auth.verify(&auth.mint(1_700_000_000), 1_700_000_000));
    }

    #[test]
    fn mints_and_verifies_session() {
        let auth = Auth::with_password("secret");
        assert!(auth.configured());
        assert!(auth.check_password("secret"));
        assert!(!auth.check_password("nope"));
        let now = 1_700_000_000;
        assert!(auth.verify(&auth.mint(now), now));
    }

    #[test]
    fn rejects_expired_or_foreign_tokens() {
        let auth = Auth::with_password("secret");
        let now = 1_700_000_000;
        let token = auth.mint(now);
        assert!(auth.verify(&token, now + 10));
        assert!(!auth.verify(&token, now + 8 * 24 * 3600));
        let other = Auth::with_password("other");
        assert!(!other.verify(&token, now + 10));
        assert!(!auth.verify("v1.abc.def", now));
        assert!(!auth.verify("bogus", now));
    }

    #[test]
    fn json_media_type_exact_match_ignores_params() {
        assert!(super::media_type_is_json("application/json; charset=utf-8"));
        assert!(!super::media_type_is_json("application/json+xml"));
        assert!(!super::media_type_is_json("text/application/json"));
        assert!(super::accept_wants_json(
            "text/html, application/json;q=0.9"
        ));
    }

    #[test]
    fn parses_cookie_and_sanitizes_next() {
        assert_eq!(
            parse_cookie(Some("a=1; fv_session=v1.1.abc; b=2")).as_deref(),
            Some("v1.1.abc")
        );
        assert_eq!(parse_cookie(Some("fv_session=")).as_deref(), Some(""));
        assert_eq!(parse_cookie(None), None);
        assert_eq!(safe_next("/vuelo-5"), "/vuelo-5");
        assert_eq!(safe_next("//evil"), "/");
        assert_eq!(safe_next("/\\evil.com"), "/");
        assert_eq!(safe_next("https://evil.example"), "/");
        assert_eq!(safe_next("/login"), "/");
        assert_eq!(safe_next("/club-login.html?next=/x"), "/");
        assert_eq!(safe_next("/login-legacy.html?next=/x"), "/");
        assert_eq!(safe_next("/%09/evil.com"), "/");
        assert_eq!(safe_next("/%0a/evil"), "/");
        assert_eq!(safe_next("/%0d%0a/evil"), "/");
        assert_eq!(safe_next("/%5Cevil"), "/");
        assert_eq!(safe_next("/\t/evil"), "/");
        assert_eq!(safe_next("/\n/evil"), "/");
        assert_eq!(account_login_landing_path("/"), "/home.html");
        assert_eq!(account_login_landing_path("/vuelo-5"), "/vuelo-5");
        assert_eq!(
            login_destination_after_account_auth("/club-admin-kiosk-layout.html"),
            "/club-screen.html?layoutEdit=1"
        );
        assert_eq!(
            login_destination_after_account_auth("/club-admin-types.html"),
            "/club-admin-types.html"
        );
    }
}
