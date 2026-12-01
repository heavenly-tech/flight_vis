//! Helpers for safe request logging (never log raw magic-link tokens).

#[allow(dead_code)]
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
        if k.eq_ignore_ascii_case("token") && !v.is_empty() {
            out.push(format!("{k}=[redacted]"));
        } else {
            out.push(pair.to_string());
        }
    }
    format!("{path}?{}", out.join("&"))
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
}
