//! Streaming GPX 1.1 parser for account flight import (no DTD/entity expansion).

use crate::live::{valid_lat_lon, LiveFix, ALT_REF_WGS84_ELLIPSOID};
use quick_xml::events::Event;
use quick_xml::name::{Namespace, ResolveResult};
use quick_xml::NsReader;
use sha2::{Digest, Sha256};
use std::io::Cursor;
use time::OffsetDateTime;

use super::gpx_track::{cap_library_title, FV_GPX_NS, FV_GPX_NS_LEGACY};

/// Account GPX import body cap: 50 MiB (52_428_800 bytes).
///
/// Shared by the `Content-Length` pre-check, this route's `DefaultBodyLimit`,
/// and `to_bytes` on `POST /api/me/flights/import`.
pub const GPX_IMPORT_MAX_BYTES: usize = 50 * 1024 * 1024;
/// Maximum track/rte points per GPX import (matches flightvis-client cap).
pub const GPX_IMPORT_MAX_POINTS: usize = 500_000;
const GPX_MAX_XML_DEPTH: u32 = 64;

#[derive(Debug, Clone)]
pub struct ParsedGpx {
    pub fixes: Vec<LiveFix>,
    pub track_name: Option<String>,
    pub fv_aircraft_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpxParseError {
    InvalidXml,
    DoctypeOrEntity,
    TooDeep,
    TooManyPoints,
    NoTrackpoints,
    BadCoordinates,
    MissingTime,
}

pub fn gpx_content_hash(body: &[u8]) -> String {
    hex::encode(Sha256::digest(body))
}

pub fn gpx_body_has_dangerous_markup(body: &[u8]) -> bool {
    let s = match std::str::from_utf8(body) {
        Ok(v) => v,
        Err(_) => return true,
    };
    let lower = s.to_ascii_lowercase();
    lower.contains("<!doctype") || lower.contains("<!entity")
}

const GPX_NS_10: &[u8] = b"http://www.topografix.com/GPX/1/0";
const GPX_NS_11: &[u8] = b"http://www.topografix.com/GPX/1/1";

pub(crate) fn fv_ns(ns: &ResolveResult<'_>) -> bool {
    matches!(
        ns,
        ResolveResult::Bound(Namespace(b)) if *b == FV_GPX_NS.as_bytes() || *b == FV_GPX_NS_LEGACY.as_bytes()
    )
}

/// GPX 1.0/1.1 standard `speed`/`course`, fv extensions, and unqualified elements.
pub(crate) fn speed_course_ns(ns: &ResolveResult<'_>) -> bool {
    if fv_ns(ns) {
        return true;
    }
    match ns {
        ResolveResult::Unbound => true,
        ResolveResult::Bound(Namespace(b)) => *b == GPX_NS_10 || *b == GPX_NS_11,
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn finish_trkpt(
    lat: Option<f64>,
    lon: Option<f64>,
    t_ms: Option<i64>,
    ele: Option<f64>,
    alt_ref: Option<&str>,
    speed: Option<f64>,
    course: Option<f64>,
    accuracy: Option<f64>,
) -> Result<LiveFix, GpxParseError> {
    let (Some(lat), Some(lon)) = (lat, lon) else {
        return Err(GpxParseError::BadCoordinates);
    };
    if !valid_lat_lon(lat, lon) || !lat.is_finite() || !lon.is_finite() {
        return Err(GpxParseError::BadCoordinates);
    }
    let Some(t_ms) = t_ms else {
        return Err(GpxParseError::MissingTime);
    };
    let mut fix = LiveFix {
        t: t_ms,
        lat,
        lon,
        alt: None,
        alt_ref: None,
        speed,
        course,
        accuracy,
    };
    if let Some(alt) = ele {
        fix.alt = Some(alt);
        if alt_ref == Some(ALT_REF_WGS84_ELLIPSOID) {
            fix.alt_ref = Some(ALT_REF_WGS84_ELLIPSOID.to_string());
        }
    }
    Ok(fix)
}

struct TrkptScratch {
    lat: Option<f64>,
    lon: Option<f64>,
    ele: Option<f64>,
    t_ms: Option<i64>,
    speed: Option<f64>,
    course: Option<f64>,
    accuracy: Option<f64>,
    alt_ref: Option<String>,
}

impl TrkptScratch {
    fn clear(&mut self) {
        self.lat = None;
        self.lon = None;
        self.ele = None;
        self.t_ms = None;
        self.speed = None;
        self.course = None;
        self.accuracy = None;
        self.alt_ref = None;
    }

    fn apply_lat_lon(e: &quick_xml::events::BytesStart<'_>) -> (Option<f64>, Option<f64>) {
        let mut lat = None;
        let mut lon = None;
        for attr in e.attributes().flatten() {
            let key = attr.key.local_name().into_inner().to_vec();
            if key.as_slice() == b"lat" {
                lat = std::str::from_utf8(&attr.value)
                    .ok()
                    .and_then(|s| s.parse().ok());
            } else if key.as_slice() == b"lon" {
                lon = std::str::from_utf8(&attr.value)
                    .ok()
                    .and_then(|s| s.parse().ok());
            }
        }
        (lat, lon)
    }

    fn try_finish(&self) -> Result<Option<LiveFix>, GpxParseError> {
        if self.lat.is_none() && self.lon.is_none() && self.t_ms.is_none() {
            return Ok(None);
        }
        match finish_trkpt(
            self.lat,
            self.lon,
            self.t_ms,
            self.ele,
            self.alt_ref.as_deref(),
            self.speed,
            self.course,
            self.accuracy,
        ) {
            Ok(fix) => Ok(Some(fix)),
            Err(GpxParseError::MissingTime) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

pub fn parse_gpx_document(body: &[u8]) -> Result<ParsedGpx, GpxParseError> {
    if body.is_empty() {
        return Err(GpxParseError::NoTrackpoints);
    }
    if gpx_body_has_dangerous_markup(body) {
        return Err(GpxParseError::DoctypeOrEntity);
    }
    let mut reader = NsReader::from_reader(Cursor::new(body));
    reader.config_mut().check_end_names = true;
    reader.config_mut().trim_text(true);

    let mut buf = Vec::new();
    let mut depth: u32 = 0;
    let mut in_trkpt = false;
    let mut inside_trk = false;
    let mut inside_metadata = false;
    let mut trkpt = TrkptScratch {
        lat: None,
        lon: None,
        ele: None,
        t_ms: None,
        speed: None,
        course: None,
        accuracy: None,
        alt_ref: None,
    };
    let mut pending_text: Option<&'static str> = None;

    let mut fixes: Vec<LiveFix> = Vec::new();
    let mut track_name: Option<String> = None;
    let mut metadata_name: Option<String> = None;
    let mut fv_aircraft_id: Option<String> = None;

    let mut capture_trk_name = false;
    let mut capture_meta_name = false;
    let mut inside_author = false;
    let mut name_buf = String::new();

    loop {
        match reader.read_resolved_event_into(&mut buf) {
            Ok((ns, Event::Start(e))) => {
                depth += 1;
                if depth > GPX_MAX_XML_DEPTH {
                    return Err(GpxParseError::TooDeep);
                }
                let lname = e.local_name().as_ref().to_vec();
                if lname.as_slice() == b"trk" {
                    inside_trk = true;
                } else if lname.as_slice() == b"metadata" {
                    inside_metadata = true;
                } else if lname.as_slice() == b"author" && inside_metadata {
                    inside_author = true;
                } else if lname.as_slice() == b"trkpt" || lname.as_slice() == b"rtept" {
                    in_trkpt = true;
                    trkpt.clear();
                    let (lat, lon) = TrkptScratch::apply_lat_lon(&e);
                    trkpt.lat = lat;
                    trkpt.lon = lon;
                } else if lname.as_slice() == b"name" {
                    capture_trk_name = inside_trk && !in_trkpt;
                    capture_meta_name = inside_metadata && !inside_author;
                    name_buf.clear();
                } else if in_trkpt {
                    match lname.as_slice() {
                        b"ele" => pending_text = Some("ele"),
                        b"time" => pending_text = Some("time"),
                        b"speed" if speed_course_ns(&ns) => pending_text = Some("speed"),
                        b"course" if speed_course_ns(&ns) => pending_text = Some("course"),
                        b"accuracy" if fv_ns(&ns) => pending_text = Some("accuracy"),
                        b"altRef" if fv_ns(&ns) => pending_text = Some("altRef"),
                        _ => {}
                    }
                } else if fv_ns(&ns) && lname.as_slice() == b"aircraftId" {
                    pending_text = Some("aircraftId");
                }
            }
            Ok((ns, Event::Empty(e))) => {
                // Self-closing elements do not affect document depth.
                let lname = e.local_name().as_ref().to_vec();
                if lname.as_slice() == b"trkpt" || lname.as_slice() == b"rtept" {
                    trkpt.clear();
                    let (lat, lon) = TrkptScratch::apply_lat_lon(&e);
                    trkpt.lat = lat;
                    trkpt.lon = lon;
                    if let Some(fix) = trkpt.try_finish()? {
                        fixes.push(fix);
                        if fixes.len() > GPX_IMPORT_MAX_POINTS {
                            return Err(GpxParseError::TooManyPoints);
                        }
                    }
                } else if in_trkpt && lname.as_slice() == b"accuracy" && fv_ns(&ns) {
                    // empty fv:accuracy — ignore
                }
            }
            Ok((_, Event::Text(t))) => {
                if let Ok(txt) = t.unescape() {
                    let trimmed = txt.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if capture_trk_name || capture_meta_name {
                        name_buf.push_str(trimmed);
                    }
                    if let Some(field) = pending_text {
                        match field {
                            "ele" => {
                                trkpt.ele = trimmed.parse().ok().filter(|v: &f64| v.is_finite())
                            }
                            "time" => trkpt.t_ms = parse_iso_time_ms(trimmed),
                            "speed" => {
                                trkpt.speed = trimmed.parse().ok().filter(|v: &f64| v.is_finite())
                            }
                            "course" => {
                                trkpt.course = trimmed.parse().ok().filter(|v: &f64| v.is_finite())
                            }
                            "accuracy" => {
                                trkpt.accuracy =
                                    trimmed.parse().ok().filter(|v: &f64| v.is_finite())
                            }
                            "altRef" => trkpt.alt_ref = Some(trimmed.to_string()),
                            "aircraftId" => fv_aircraft_id = Some(trimmed.to_string()),
                            _ => {}
                        }
                    }
                }
            }
            Ok((_, Event::End(e))) => {
                let lname = e.local_name().as_ref().to_vec();
                if lname.as_slice() == b"trk" {
                    inside_trk = false;
                } else if lname.as_slice() == b"metadata" {
                    inside_metadata = false;
                } else if lname.as_slice() == b"author" {
                    inside_author = false;
                } else if lname.as_slice() == b"trkpt" || lname.as_slice() == b"rtept" {
                    if let Some(fix) = trkpt.try_finish()? {
                        fixes.push(fix);
                    }
                    if fixes.len() > GPX_IMPORT_MAX_POINTS {
                        return Err(GpxParseError::TooManyPoints);
                    }
                    in_trkpt = false;
                    pending_text = None;
                } else if lname.as_slice() == b"name" {
                    if capture_trk_name && !name_buf.is_empty() {
                        track_name = Some(cap_library_title(&name_buf));
                    }
                    if capture_meta_name && metadata_name.is_none() && !name_buf.is_empty() {
                        metadata_name = Some(cap_library_title(&name_buf));
                    }
                    capture_trk_name = false;
                    capture_meta_name = false;
                    name_buf.clear();
                } else {
                    pending_text = None;
                }
                depth = depth.saturating_sub(1);
            }
            Ok((_, Event::Eof)) => break,
            Ok((_, Event::DocType(_))) => return Err(GpxParseError::DoctypeOrEntity),
            Err(_) => return Err(GpxParseError::InvalidXml),
            Ok((_, _)) => {}
        }
        buf.clear();
    }

    if fixes.is_empty() {
        return Err(GpxParseError::NoTrackpoints);
    }
    fixes.sort_by_key(|f| f.t);
    let track_name = track_name.or(metadata_name).filter(|s| !s.is_empty());
    Ok(ParsedGpx {
        fixes,
        track_name,
        fv_aircraft_id,
    })
}

fn parse_iso_time_ms(raw: &str) -> Option<i64> {
    let fmt = time::format_description::well_known::Rfc3339;
    OffsetDateTime::parse(raw, &fmt).ok().map(oodt_to_ms)
}

fn oodt_to_ms(odt: OffsetDateTime) -> i64 {
    odt.unix_timestamp() * 1000 + i64::from(odt.nanosecond() / 1_000_000)
}

/// Deterministic GPX 1.1 document with exactly `point_count` `<trkpt>` elements (tests only).
#[cfg(test)]
pub(crate) fn synthetic_gpx_with_trkpt_count(point_count: usize) -> Vec<u8> {
    const HEADER: &[u8] =
        b"<?xml version=\"1.0\"?><gpx xmlns=\"http://www.topografix.com/GPX/1/1\"><trk><trkseg>";
    const FOOTER: &[u8] = b"</trkseg></trk></gpx>";
    let mut out = Vec::with_capacity(HEADER.len() + FOOTER.len() + point_count.saturating_mul(88));
    out.extend_from_slice(HEADER);
    for i in 0..point_count {
        let day = 1 + (i / 86_400) % 28;
        let hour = (i / 3_600) % 24;
        let min = (i / 60) % 60;
        let sec = i % 60;
        let line = format!(
            r#"<trkpt lat="-33.{lat:06}" lon="-70.{lon:06}"><time>2024-01-{day:02}T{hour:02}:{min:02}:{sec:02}Z</time></trkpt>"#,
            lat = i % 1_000_000,
            lon = i % 1_000_000,
        );
        out.extend_from_slice(line.as_bytes());
    }
    out.extend_from_slice(FOOTER);
    out
}

/// ~50 MiB synthetic GPX at the point cap (pads with an XML comment when below byte cap).
#[cfg(test)]
pub(crate) fn synthetic_worst_case_import_gpx() -> Vec<u8> {
    let body = synthetic_gpx_with_trkpt_count(GPX_IMPORT_MAX_POINTS);
    if body.len() >= GPX_IMPORT_MAX_BYTES {
        return body;
    }
    let marker = b"</trkseg>";
    let pos = body
        .windows(marker.len())
        .rposition(|w| w == marker)
        .expect("trkseg close");
    let pad_inner = GPX_IMPORT_MAX_BYTES
        .saturating_sub(body.len())
        .saturating_sub(7);
    let mut padded = Vec::with_capacity(GPX_IMPORT_MAX_BYTES);
    padded.extend_from_slice(&body[..pos]);
    padded.extend_from_slice(b"<!--");
    padded.extend(std::iter::repeat_n(b' ', pad_inner));
    padded.extend_from_slice(b"-->");
    padded.extend_from_slice(&body[pos..]);
    assert_eq!(padded.len(), GPX_IMPORT_MAX_BYTES);
    let _ = parse_gpx_document(&padded).expect("padded worst-case GPX still parses");
    padded
}

#[cfg(test)]
#[cfg(target_os = "linux")]
fn process_rss_bytes() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status.lines().find_map(|line| {
                let mut parts = line.split_whitespace();
                match (parts.next(), parts.next()) {
                    (Some("VmRSS:"), Some(kb)) => kb.parse::<u64>().ok().map(|k| k * 1024),
                    _ => None,
                }
            })
        })
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<gpx version="1.0" xmlns="http://www.topografix.com/GPX/1/0">
  <trk><name>CC-DEMO1</name><trkseg>
    <trkpt lat="-33.45" lon="-70.55">
      <ele>900</ele>
      <time>2024-06-01T12:00:00.000Z</time>
      <speed>12.5</speed>
    </trkpt>
  </trkseg></trk>
</gpx>"#;

    #[test]
    fn parses_happy_path() {
        let parsed = parse_gpx_document(SAMPLE.as_bytes()).unwrap();
        assert_eq!(parsed.fixes.len(), 1);
        assert_eq!(parsed.track_name.as_deref(), Some("CC-DEMO1"));
        assert_eq!(parsed.fixes[0].speed, Some(12.5));
    }

    #[test]
    fn parses_gpx11_plain_speed_and_course() {
        let body = r#"<?xml version="1.0"?><gpx xmlns="http://www.topografix.com/GPX/1/1">
  <trk><trkseg>
    <trkpt lat="-33.0" lon="-70.0">
      <time>2024-06-01T12:00:00Z</time>
      <speed>9.5</speed>
      <course>270</course>
    </trkpt>
  </trkseg></trk>
</gpx>"#;
        let parsed = parse_gpx_document(body.as_bytes()).unwrap();
        assert_eq!(parsed.fixes[0].speed, Some(9.5));
        assert_eq!(parsed.fixes[0].course, Some(270.0));
    }

    #[test]
    fn ignores_speed_in_foreign_namespace() {
        let body = r#"<?xml version="1.0"?><gpx xmlns="http://www.topografix.com/GPX/1/1" xmlns:garmin="http://www.garmin.com/xmlschemas/GpxExtensions/v3">
  <trk><trkseg>
    <trkpt lat="-33.0" lon="-70.0">
      <time>2024-06-01T12:00:00Z</time>
      <garmin:speed>999</garmin:speed>
    </trkpt>
  </trkseg></trk>
</gpx>"#;
        let parsed = parse_gpx_document(body.as_bytes()).unwrap();
        assert_eq!(parsed.fixes[0].speed, None);
    }

    #[test]
    fn reads_canonical_fv_namespace_client_shape() {
        let body = r#"<?xml version="1.0" encoding="UTF-8"?>
<gpx version="1.1" xmlns="http://www.topografix.com/GPX/1/1" xmlns:fv="https://flight.heavenly.cl/xmlns/gpx/1">
  <metadata><extensions><fv:aircraftId>CC-APP01</fv:aircraftId></extensions></metadata>
  <trk><name>Track 1</name><trkseg>
    <trkpt lat="-33.4" lon="-70.6">
      <ele>100</ele>
      <time>2024-06-01T12:00:00.000Z</time>
      <extensions>
        <fv:speed>15.2</fv:speed>
        <fv:course>180</fv:course>
        <fv:altRef>wgs84_ellipsoid</fv:altRef>
      </extensions>
    </trkpt>
  </trkseg></trk>
</gpx>"#;
        let parsed = parse_gpx_document(body.as_bytes()).unwrap();
        assert_eq!(parsed.fv_aircraft_id.as_deref(), Some("CC-APP01"));
        assert_eq!(parsed.fixes[0].speed, Some(15.2));
        assert_eq!(parsed.fixes[0].course, Some(180.0));
    }

    #[test]
    fn captures_track_name_with_bounds_before_trk() {
        let body = r#"<?xml version="1.0"?><gpx xmlns="http://www.topografix.com/GPX/1/1">
  <metadata><bounds minlat="0" maxlat="1" minlon="0" maxlon="1"/></metadata>
  <trk><name>My Flight Title</name><trkseg>
    <trkpt lat="-33.0" lon="-70.0"><time>2024-06-01T12:00:00Z</time></trkpt>
  </trkseg></trk>
</gpx>"#;
        let parsed = parse_gpx_document(body.as_bytes()).unwrap();
        assert_eq!(parsed.track_name.as_deref(), Some("My Flight Title"));
    }

    #[test]
    fn many_self_closing_fv_fix_elements_do_not_exceed_depth() {
        let pts: String = (0..70)
            .map(|i| {
                format!(
                    r#"<trkpt lat="-33.{i}" lon="-70.{i}"><time>2024-06-01T12:{i:02}:00Z</time><fv:fix/></trkpt>"#,
                    i = i % 60
                )
            })
            .collect();
        let body = format!(
            r#"<?xml version="1.0"?><gpx xmlns="http://www.topografix.com/GPX/1/1" xmlns:fv="{FV_GPX_NS}">
  <trk><name>deep</name><trkseg>{pts}</trkseg></trk></gpx>"#
        );
        let parsed = parse_gpx_document(body.as_bytes()).unwrap();
        assert_eq!(parsed.fixes.len(), 70);
    }

    #[test]
    fn parses_self_closing_trkpt_skips_missing_time() {
        let body = r#"<?xml version="1.0"?><gpx xmlns="http://www.topografix.com/GPX/1/1">
  <trk><trkseg>
    <trkpt lat="-33.0" lon="-70.0"><time>2024-06-01T12:00:00Z</time></trkpt>
    <trkpt lat="-33.1" lon="-70.1"/>
  </trkseg></trk>
</gpx>"#;
        let parsed = parse_gpx_document(body.as_bytes()).unwrap();
        assert_eq!(parsed.fixes.len(), 1);
    }

    #[test]
    fn rejects_doctype() {
        let body = r#"<?xml version="1.0"?><!DOCTYPE foo [<!ENTITY x "1">]><gpx></gpx>"#;
        assert!(matches!(
            parse_gpx_document(body.as_bytes()),
            Err(GpxParseError::DoctypeOrEntity)
        ));
    }

    #[test]
    fn metadata_author_name_does_not_set_library_title() {
        let body = r#"<?xml version="1.0"?><gpx xmlns="http://www.topografix.com/GPX/1/1">
  <metadata>
    <author><name>Pilot Author</name></author>
    <name>Wrong metadata direct</name>
  </metadata>
  <trk><name>Track Title</name><trkseg>
    <trkpt lat="-33.0" lon="-70.0"><time>2024-06-01T12:00:00Z</time></trkpt>
  </trkseg></trk>
</gpx>"#;
        let parsed = parse_gpx_document(body.as_bytes()).unwrap();
        assert_eq!(parsed.track_name.as_deref(), Some("Track Title"));
    }

    #[test]
    fn accepts_exactly_max_point_count() {
        let body = synthetic_gpx_with_trkpt_count(GPX_IMPORT_MAX_POINTS);
        let parsed = parse_gpx_document(&body).expect("at cap");
        assert_eq!(parsed.fixes.len(), GPX_IMPORT_MAX_POINTS);
        assert!(body.len() <= GPX_IMPORT_MAX_BYTES);
    }

    #[test]
    fn rejects_one_point_over_max() {
        let body = synthetic_gpx_with_trkpt_count(GPX_IMPORT_MAX_POINTS + 1);
        assert!(matches!(
            parse_gpx_document(&body),
            Err(GpxParseError::TooManyPoints)
        ));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn worst_case_two_concurrent_import_parses_stay_within_512_mib() {
        /// Production container memory limit (documented in deploy).
        const CONTAINER_LIMIT_BYTES: u64 = 512 * 1024 * 1024;
        /// Reserve for baseline process, DB pool, and allocator fragmentation.
        const HEADROOM_BYTES: u64 = 96 * 1024 * 1024;
        /// Steady-state API process RSS excluding a concurrent import parse peak.
        const TYPICAL_PROCESS_RSS_BYTES: u64 = 150 * 1024 * 1024;
        /// Two worst-case bodies plus parsed fixes while both are in memory (~207–248 MiB measured).
        const MAX_DUAL_IMPORT_PARSE_BYTES: u64 = 260 * 1024 * 1024;
        const CONTAINER_BUDGET_BYTES: u64 = CONTAINER_LIMIT_BYTES - HEADROOM_BYTES;

        let baseline = process_rss_bytes();
        let gpx_a = synthetic_worst_case_import_gpx();
        let gpx_b = synthetic_worst_case_import_gpx();
        assert_eq!(gpx_a.len(), GPX_IMPORT_MAX_BYTES);

        let mut peak = process_rss_bytes();
        let parsed_a = parse_gpx_document(&gpx_a).expect("first parse");
        peak = peak.max(process_rss_bytes());
        let hold_a = (gpx_a, parsed_a);
        let parsed_b = parse_gpx_document(&gpx_b).expect("second parse");
        peak = peak.max(process_rss_bytes());
        let hold_b = (gpx_b, parsed_b);
        let _ = (&hold_a, &hold_b);

        let incremental = peak.saturating_sub(baseline);
        let live_fix_bytes = std::mem::size_of::<LiveFix>();
        let fixes_bytes = GPX_IMPORT_MAX_POINTS * live_fix_bytes * 2;
        eprintln!(
            "gpx_import peak memory: baseline_rss_mib={} peak_rss_mib={} incremental_rss_mib={} bodies_mib={} fixes_estimate_mib={} live_fix_bytes={}",
            baseline / 1024 / 1024,
            peak / 1024 / 1024,
            incremental / 1024 / 1024,
            (GPX_IMPORT_MAX_BYTES * 2) / 1024 / 1024,
            fixes_bytes / 1024 / 1024,
            live_fix_bytes,
        );

        assert!(
            incremental <= MAX_DUAL_IMPORT_PARSE_BYTES,
            "dual-import parse incremental VmRSS {incremental} exceeds cap {MAX_DUAL_IMPORT_PARSE_BYTES}"
        );
        assert!(
            incremental + TYPICAL_PROCESS_RSS_BYTES <= CONTAINER_BUDGET_BYTES,
            "incremental {incremental} + typical process {TYPICAL_PROCESS_RSS_BYTES} exceeds container budget {CONTAINER_BUDGET_BYTES} (512 MiB minus headroom)"
        );
    }
}
