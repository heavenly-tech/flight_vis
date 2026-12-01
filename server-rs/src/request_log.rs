//! Helpers for safe request logging (never log raw magic-link tokens).

use axum::{body::Body, extract::Request, middleware::Next, response::Response};

/// Query keys redacted from logged URIs.
const SENSITIVE_QUERY_KEYS: &[&str] = &["token", "nonce", "csrf", "secret", "key"];

pub fn redact_sensitive_query(uri: &str) -> String {
    let (path, query) = match uri.split_once('?') {
        Some((p, q)) => (p, q),
        None => return uri.to_string(),
    };
    let mut out = Vec::new();
    for pair in query.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            out.push(pair.to_string());
            continue;
        };
        if SENSITIVE_QUERY_KEYS
            .iter()
            .any(|sk| k.eq_ignore_ascii_case(sk))
            && !v.is_empty()
        {
            out.push(format!("{k}=[redacted]"));
        } else {
            out.push(pair.to_string());
        }
    }
    format!("{path}?{}", out.join("&"))
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct RedactedUri(pub String);

pub fn format_request_line(method: &axum::http::Method, uri: &axum::http::Uri) -> String {
    format!("{method} {}", redact_sensitive_query(&uri.to_string()))
}

pub async fn redacted_request_log(mut req: Request<Body>, next: Next) -> Response {
    let line = format_request_line(req.method(), req.uri());
    req.extensions_mut().insert(RedactedUri(line.clone()));
    let path = req.uri().path();
    if path.contains("magic") || path.starts_with("/auth/web/") {
        log::debug!("{line}");
    }
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_token_param() {
        let s = redact_sensitive_query("/x?token=abc&next=%2F");
        assert!(s.contains("token=[redacted]"));
        assert!(!s.contains("abc"));
    }

    #[test]
    fn redacts_nonce_and_csrf_params() {
        let s = redact_sensitive_query(
            "/auth/web/magic?token=super-secret-value&nonce=nonce-value&csrf=csrf-value&foo=bar",
        );
        assert!(s.contains("token=[redacted]"));
        assert!(s.contains("nonce=[redacted]"));
        assert!(s.contains("csrf=[redacted]"));
        assert!(s.contains("foo=bar"));
        assert!(!s.contains("super-secret-value"));
        assert!(!s.contains("nonce-value"));
    }
}
