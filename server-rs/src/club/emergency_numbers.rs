//! Per-club emergency phone numbers for distress disclaimer copy (Chile defaults).

use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EmergencyNumber {
    pub number: String,
    pub label: String,
}

pub const MAX_EMERGENCY_NUMBERS: usize = 5;
pub const MAX_EMERGENCY_LABEL_LEN: usize = 64;

fn valid_number(s: &str) -> bool {
    super::distress_text::sanitize_emergency_number_digits(s)
        .map(|v| v.len() <= 24)
        .unwrap_or(false)
}

fn valid_label(s: &str) -> bool {
    let Some(t) = super::distress_text::sanitize_emergency_label(s) else {
        return false;
    };
    t.chars().count() <= MAX_EMERGENCY_LABEL_LEN
}

/// Parse and validate a JSON array of `{number, label}`; `None` / empty uses defaults.
pub fn parse_emergency_numbers_json(raw: &serde_json::Value) -> Result<Vec<EmergencyNumber>, ()> {
    let arr = match raw {
        serde_json::Value::Null => return Ok(default_emergency_numbers()),
        serde_json::Value::Array(a) if a.is_empty() => return Ok(default_emergency_numbers()),
        serde_json::Value::Array(a) => a,
        _ => return Err(()),
    };
    if arr.len() > MAX_EMERGENCY_NUMBERS {
        return Err(());
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let obj = item.as_object().ok_or(())?;
        let number = obj
            .get("number")
            .or_else(|| obj.get("Number"))
            .and_then(|v| v.as_str())
            .ok_or(())?;
        let label = obj
            .get("label")
            .or_else(|| obj.get("Label"))
            .and_then(|v| v.as_str())
            .ok_or(())?;
        if !valid_number(number) || !valid_label(label) {
            return Err(());
        }
        let number = super::distress_text::sanitize_emergency_number_digits(number).ok_or(())?;
        let label = super::distress_text::sanitize_emergency_label(label).ok_or(())?;
        out.push(EmergencyNumber { number, label });
    }
    if out.is_empty() {
        return Ok(default_emergency_numbers());
    }
    Ok(out)
}

pub fn default_emergency_numbers() -> Vec<EmergencyNumber> {
    vec![
        EmergencyNumber {
            number: "133".into(),
            label: "Carabineros".into(),
        },
        EmergencyNumber {
            number: "131".into(),
            label: "ambulancia".into(),
        },
    ]
}

pub fn emergency_numbers_to_json(nums: &[EmergencyNumber]) -> serde_json::Value {
    json!(nums)
}

/// es-CL backup disclaimer for web, email, and API (tú register; no voseo; never mentions 112).
pub fn distress_backup_disclaimer_es(numbers: &[EmergencyNumber]) -> String {
    let list = numbers
        .iter()
        .map(|n| format!("{} {}", n.number.trim(), n.label.trim()))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "Esta alerta complementa, no reemplaza, a 121.5 MHz, al ATC, al ELT y a los números de emergencia ({list})."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_disclaimer_renders_chile_numbers_without_112() {
        let nums = default_emergency_numbers();
        let text = distress_backup_disclaimer_es(&nums);
        assert!(text.contains("133 Carabineros"));
        assert!(text.contains("131 ambulancia"));
        assert!(text.contains("121.5 MHz"));
        assert!(!text.contains("112"));
    }

    #[test]
    fn override_disclaimer_renders_custom_numbers_without_112() {
        let nums = vec![
            EmergencyNumber {
                number: "1405".to_string(),
                label: "Bomberos".to_string(),
            },
            EmergencyNumber {
                number: "133".to_string(),
                label: "Carabineros".to_string(),
            },
        ];
        let text = distress_backup_disclaimer_es(&nums);
        assert!(text.contains("1405 Bomberos"));
        assert!(text.contains("133 Carabineros"));
        assert!(!text.contains("112"));
    }

    #[test]
    fn rejects_invalid_number_chars() {
        let raw = json!([{"number": "12a", "label": "x"}]);
        assert!(parse_emergency_numbers_json(&raw).is_err());
    }

    #[test]
    fn rejects_label_with_crlf() {
        let raw = json!([{"number": "133", "label": "Carabineros\n"}]);
        assert!(parse_emergency_numbers_json(&raw).is_err());
    }

    #[test]
    fn accepts_plus_prefix() {
        let raw = json!([{"number": "+56912345678", "label": "base"}]);
        let nums = parse_emergency_numbers_json(&raw).unwrap();
        assert_eq!(nums[0].number, "+56912345678");
    }
}
