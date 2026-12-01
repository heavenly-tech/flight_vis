//! GPX serialization for club flights and account-library globe export.

use crate::live::{LiveFix, ALT_REF_WGS84_ELLIPSOID};
use time::{Duration, OffsetDateTime};

/// Namespace written by FlightVis clients (canonical).
pub const FV_GPX_NS: &str = "https://flight.heavenly.cl/xmlns/gpx/1";
/// Legacy namespace still accepted on import and older exports.
pub const FV_GPX_NS_LEGACY: &str = "http://flight_vis.local/gpx/1";

pub fn cap_library_title(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    trimmed.chars().take(120).collect()
}

fn xml_escape_attr(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn xml_escape_text(text: &str) -> String {
    xml_escape_attr(text)
}

#[allow(deprecated)]
pub fn unix_ms_to_rfc3339(ms: i64) -> String {
    let sec = ms.div_euclid(1000);
    let sub_ms = ms.rem_euclid(1000);
    match OffsetDateTime::from_unix_timestamp(sec) {
        Ok(dt) => {
            let dt = dt + Duration::milliseconds(sub_ms);
            let fmt = time::format_description::parse(
                "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond]Z",
            )
            .unwrap();
            dt.format(&fmt)
                .unwrap_or_else(|_| "1970-01-01T00:00:00.000Z".to_string())
        }
        Err(_) => "1970-01-01T00:00:00.000Z".to_string(),
    }
}

pub fn fixes_to_gpx(track_name: &str, fixes: &[LiveFix]) -> String {
    let safe_name = xml_escape_attr(track_name);
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<gpx version=\"1.1\" creator=\"flight_vis\" xmlns=\"http://www.topografix.com/GPX/1/1\" xmlns:fv=\"{FV_GPX_NS}\"><trk><name>{safe_name}</name><trkseg>\n"
    );
    for f in fixes {
        out.push_str(&format!("<trkpt lat=\"{}\" lon=\"{}\">", f.lat, f.lon));
        if let Some(alt) = f.alt {
            out.push_str(&format!("<ele>{alt}</ele>"));
        }
        out.push_str(&format!("<time>{}</time>", unix_ms_to_rfc3339(f.t)));
        let mut ext = String::new();
        if f.alt_ref.as_deref() == Some(ALT_REF_WGS84_ELLIPSOID) {
            ext.push_str(&format!(
                "<fv:altRef>{}</fv:altRef>",
                xml_escape_text(ALT_REF_WGS84_ELLIPSOID)
            ));
        }
        if let Some(acc) = f.accuracy {
            ext.push_str(&format!("<fv:accuracy>{acc}</fv:accuracy>"));
        }
        if let Some(speed) = f.speed {
            ext.push_str(&format!("<fv:speed>{speed}</fv:speed>"));
        }
        if let Some(course) = f.course {
            ext.push_str(&format!("<fv:course>{course}</fv:course>"));
        }
        if !ext.is_empty() {
            out.push_str(&format!("<extensions>{ext}</extensions>"));
        }
        out.push_str("</trkpt>\n");
    }
    out.push_str("</trkseg></trk></gpx>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::ALT_REF_WGS84_ELLIPSOID;

    fn assert_trkpt_child_order(trkpt: &str) {
        let ele = trkpt.find("<ele>").unwrap_or(usize::MAX);
        let time = trkpt.find("<time>").unwrap_or(usize::MAX);
        let ext = trkpt.find("<extensions>").unwrap_or(usize::MAX);
        assert!(ele < time, "ele before time: {trkpt}");
        assert!(time < ext, "time before extensions: {trkpt}");
        let after_time = &trkpt[time..];
        assert!(
            !after_time.contains("<speed>") && !after_time.contains("<course>"),
            "no bare speed/course outside extensions: {trkpt}"
        );
        let before_ext = ext.min(trkpt.len());
        let prefix = &trkpt[..before_ext];
        assert!(
            !prefix.contains("fv:"),
            "no fv:* before extensions: {trkpt}"
        );
    }

    #[test]
    fn export_is_gpx11_ordered_with_fv_in_extensions() {
        let gpx = fixes_to_gpx(
            "Demo",
            &[LiveFix {
                t: 1_716_248_400_123,
                lat: -33.4,
                lon: -70.6,
                alt: Some(900.0),
                alt_ref: Some(ALT_REF_WGS84_ELLIPSOID.to_string()),
                speed: Some(12.5),
                course: Some(90.0),
                accuracy: Some(4.0),
            }],
        );
        assert!(gpx.contains("xmlns:fv=\"https://flight.heavenly.cl/xmlns/gpx/1\""));
        assert!(gpx.contains(".123Z"));
        let trkpt = gpx.split("<trkpt").nth(1).expect("trkpt");
        assert_trkpt_child_order(trkpt);
        assert!(trkpt.contains("<fv:speed>12.5</fv:speed>"));
        assert!(trkpt.contains("<fv:course>90</fv:course>"));
        assert!(trkpt.contains("<fv:altRef>"));
    }
}
