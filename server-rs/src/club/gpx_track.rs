//! GPX serialization for club flights and account-library globe export.

use crate::live::{LiveFix, ALT_REF_WGS84_ELLIPSOID};
use time::{Duration, OffsetDateTime};

pub const FV_GPX_NS: &str = "http://flight_vis.local/gpx/1";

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
        if f.alt_ref.as_deref() == Some(ALT_REF_WGS84_ELLIPSOID) {
            out.push_str(&format!("<fv:altRef>{ALT_REF_WGS84_ELLIPSOID}</fv:altRef>"));
        }
        if let Some(speed) = f.speed {
            out.push_str(&format!("<speed>{speed}</speed>"));
        }
        if let Some(course) = f.course {
            out.push_str(&format!("<course>{course}</course>"));
        }
        if let Some(acc) = f.accuracy {
            out.push_str(&format!("<fv:accuracy>{acc}</fv:accuracy>"));
        }
        out.push_str(&format!(
            "<time>{}</time></trkpt>\n",
            unix_ms_to_rfc3339(f.t)
        ));
    }
    out.push_str("</trkseg></trk></gpx>");
    out
}
