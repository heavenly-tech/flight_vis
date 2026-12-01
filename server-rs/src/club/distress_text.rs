//! Distress field sanitization (no CR/LF injection; tight charsets).

pub const MAX_AIRCRAFT_REG_LEN: usize = 16;
pub const MAX_AIRCRAFT_TYPE_LEN: usize = 16;
pub const MAX_APP_VERSION_LEN: usize = 32;
pub const MAX_RESOLVE_NOTE_LEN: usize = 280;
pub const MAX_OPS_EMAIL_LEN: usize = 254;

/// Strip `\r` and `\n`; returns `None` if input contained them (reject) or is empty after trim.
pub fn strip_crlf_strict(s: &str) -> Option<String> {
    if s.contains('\r') || s.contains('\n') {
        return None;
    }
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    Some(t.to_string())
}

/// Uppercase `[A-Z0-9-]`, max 16.
pub fn parse_aircraft_registration(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    if s.is_empty() || s.contains('\r') || s.contains('\n') {
        return None;
    }
    let upper: String = s.chars().flat_map(char::to_uppercase).collect();
    if upper.len() > MAX_AIRCRAFT_REG_LEN {
        return None;
    }
    if !upper
        .bytes()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
    {
        return None;
    }
    Some(upper)
}

/// Aircraft type code: ASCII alnum + hyphen, max 16.
pub fn parse_aircraft_type_code(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    if s.is_empty() || s.contains('\r') || s.contains('\n') {
        return None;
    }
    if s.len() > MAX_AIRCRAFT_TYPE_LEN {
        return None;
    }
    if !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return None;
    }
    Some(s.to_string())
}

pub fn parse_app_version(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    if s.is_empty() || s.contains('\r') || s.contains('\n') {
        return None;
    }
    if s.chars().count() > MAX_APP_VERSION_LEN {
        return None;
    }
    if !s.chars().all(|c| c.is_ascii() && !c.is_ascii_control()) {
        return None;
    }
    Some(s.to_string())
}

pub fn parse_resolve_note(raw: Option<&str>) -> Result<Option<String>, ()> {
    let Some(s) = raw else {
        return Ok(None);
    };
    let t = s.trim();
    if t.is_empty() {
        return Ok(None);
    }
    if t.contains('\r') || t.contains('\n') {
        return Err(());
    }
    if t.chars().count() > MAX_RESOLVE_NOTE_LEN {
        return Err(());
    }
    if !t.chars().all(|c| !c.is_ascii_control()) {
        return Err(());
    }
    Ok(Some(t.to_string()))
}

/// Push `type` field and similar tokens: short alphanumeric + underscore.
pub fn parse_push_payload_type(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() || t.len() > 32 {
        return None;
    }
    if t.contains('\r') || t.contains('\n') {
        return None;
    }
    if !t
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return None;
    }
    Some(t.to_string())
}

/// Single addr-spec: one `@`, no commas, no CR/LF, printable ASCII, max 254.
pub fn parse_ops_contact_email(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() || t.len() > MAX_OPS_EMAIL_LEN {
        return None;
    }
    if t.contains('\r') || t.contains('\n') || t.contains(',') {
        return None;
    }
    if !t.is_ascii() {
        return None;
    }
    let parts: Vec<&str> = t.split('@').collect();
    if parts.len() != 2 || parts[0].is_empty() || parts[1].is_empty() {
        return None;
    }
    if parts[0]
        .chars()
        .any(|c| c.is_ascii_control() || c.is_whitespace())
        || parts[1]
            .chars()
            .any(|c| c.is_ascii_control() || c.is_whitespace())
    {
        return None;
    }
    Some(t.to_ascii_lowercase())
}

/// Emergency label: strip CR/LF, no ASCII controls, max len elsewhere.
pub fn sanitize_emergency_label(raw: &str) -> Option<String> {
    if raw.contains('\r') || raw.contains('\n') {
        return None;
    }
    let t = raw.trim();
    if t.is_empty() || t.chars().any(|c| c.is_ascii_control()) {
        return None;
    }
    Some(t.to_string())
}

pub fn sanitize_emergency_number_digits(raw: &str) -> Option<String> {
    if raw.contains('\r') || raw.contains('\n') {
        return None;
    }
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    if !t.bytes().all(|b| b.is_ascii_digit() || b == b'+') {
        return None;
    }
    Some(t.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_xss_registration() {
        assert!(parse_aircraft_registration(Some("<img src=x onerror=alert(1)>")).is_none());
    }

    #[test]
    fn accepts_normal_registration() {
        assert_eq!(
            parse_aircraft_registration(Some("cc-lkm")).as_deref(),
            Some("CC-LKM")
        );
    }

    #[test]
    fn ops_email_rejects_comma_list() {
        assert!(parse_ops_contact_email("a@b.com,c@d.com").is_none());
    }
}
