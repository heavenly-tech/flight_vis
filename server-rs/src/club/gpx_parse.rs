//! Streaming GPX 1.1 parser for account flight import (no DTD/entity expansion).

use crate::live::{valid_lat_lon, LiveFix, ALT_REF_WGS84_ELLIPSOID};
use quick_xml::events::Event;
use quick_xml::Reader;
use sha2::{Digest, Sha256};
use std::io::Cursor;
use time::OffsetDateTime;

pub const GPX_IMPORT_MAX_BYTES: usize = 10 * 1024 * 1024;
pub const GPX_IMPORT_MAX_POINTS: usize = 200_000;
const GPX_MAX_XML_DEPTH: u32 = 64;
const FV_PREFIX: &[u8] = b"{http://flight_vis.local/gpx/1}";

#[derive(Debug, Clone)]
pub struct ParsedGpx {
    pub fixes: Vec<LiveFix>,
    pub track_name: Option<String>,
    pub aircraft_id: Option<String>,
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

pub fn parse_gpx_document(body: &[u8]) -> Result<ParsedGpx, GpxParseError> {
    if body.is_empty() {
        return Err(GpxParseError::NoTrackpoints);
    }
    if gpx_body_has_dangerous_markup(body) {
        return Err(GpxParseError::DoctypeOrEntity);
    }
    let mut reader = Reader::from_reader(Cursor::new(body));
    reader.config_mut().check_end_names = true;
    reader.config_mut().trim_text(true);

    let mut buf = Vec::new();
    let mut depth: u32 = 0;
    let mut in_trkpt = false;
    let mut lat: Option<f64> = None;
    let mut lon: Option<f64> = None;
    let mut ele: Option<f64> = None;
    let mut t_ms: Option<i64> = None;
    let mut speed: Option<f64> = None;
    let mut course: Option<f64> = None;
    let mut accuracy: Option<f64> = None;
    let mut alt_ref: Option<String> = None;
    let mut pending_text: Option<&'static str> = None;

    let mut fixes: Vec<LiveFix> = Vec::new();
    let mut track_name: Option<String> = None;
    let mut metadata_name: Option<String> = None;
    let mut aircraft_id: Option<String> = None;

    let mut capture_trk_name = false;
    let mut capture_meta_name = false;
    let mut name_buf = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                depth += 1;
                if depth > GPX_MAX_XML_DEPTH {
                    return Err(GpxParseError::TooDeep);
                }
                let local = e.local_name();
                let lname = local.as_ref().to_vec();
                let full_name = e.name().as_ref().to_vec();
                let fv = full_name.as_slice().starts_with(FV_PREFIX);

                match lname.as_slice() {
                    b"trkpt" | b"rtept" => {
                        in_trkpt = true;
                        lat = None;
                        lon = None;
                        ele = None;
                        t_ms = None;
                        speed = None;
                        course = None;
                        accuracy = None;
                        alt_ref = None;
                        for attr in e.attributes().flatten() {
                            if attr.key.as_ref() == b"lat" {
                                lat = std::str::from_utf8(&attr.value)
                                    .ok()
                                    .and_then(|s| s.parse().ok());
                            } else if attr.key.as_ref() == b"lon" {
                                lon = std::str::from_utf8(&attr.value)
                                    .ok()
                                    .and_then(|s| s.parse().ok());
                            }
                        }
                    }
                    b"name" => {
                        capture_trk_name = depth == 3;
                        capture_meta_name = depth == 3;
                        name_buf.clear();
                    }
                    b"ele" if in_trkpt => pending_text = Some("ele"),
                    b"time" if in_trkpt => pending_text = Some("time"),
                    b"speed" if in_trkpt => pending_text = Some("speed"),
                    b"course" if in_trkpt => pending_text = Some("course"),
                    b"accuracy" if in_trkpt && fv => pending_text = Some("accuracy"),
                    b"altRef" if in_trkpt && fv => pending_text = Some("altRef"),
                    b"aircraftId" if fv => pending_text = Some("aircraftId"),
                    _ => {}
                }
            }
            Ok(Event::Text(t)) => {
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
                            "ele" => ele = trimmed.parse().ok().filter(|v: &f64| v.is_finite()),
                            "time" => t_ms = parse_iso_time_ms(trimmed),
                            "speed" => speed = trimmed.parse().ok().filter(|v: &f64| v.is_finite()),
                            "course" => {
                                course = trimmed.parse().ok().filter(|v: &f64| v.is_finite())
                            }
                            "accuracy" => {
                                accuracy = trimmed.parse().ok().filter(|v: &f64| v.is_finite())
                            }
                            "altRef" => alt_ref = Some(trimmed.to_string()),
                            "aircraftId" => aircraft_id = Some(trimmed.to_string()),
                            _ => {}
                        }
                    }
                }
            }
            Ok(Event::End(e)) => {
                let lname = e.local_name().as_ref().to_vec();
                match lname.as_slice() {
                    b"trkpt" | b"rtept" => {
                        let fix = finish_trkpt(
                            lat,
                            lon,
                            t_ms,
                            ele,
                            alt_ref.as_deref(),
                            speed,
                            course,
                            accuracy,
                        )?;
                        fixes.push(fix);
                        if fixes.len() > GPX_IMPORT_MAX_POINTS {
                            return Err(GpxParseError::TooManyPoints);
                        }
                        in_trkpt = false;
                        pending_text = None;
                    }
                    b"name" => {
                        if capture_trk_name && !name_buf.is_empty() {
                            track_name = Some(name_buf.clone());
                        }
                        if capture_meta_name && metadata_name.is_none() && !name_buf.is_empty() {
                            metadata_name = Some(name_buf.clone());
                        }
                        capture_trk_name = false;
                        capture_meta_name = false;
                        name_buf.clear();
                    }
                    _ => {
                        pending_text = None;
                    }
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Ok(Event::DocType(_)) => {
                return Err(GpxParseError::DoctypeOrEntity);
            }
            Err(_) => return Err(GpxParseError::InvalidXml),
            _ => {}
        }
        buf.clear();
    }

    if fixes.is_empty() {
        return Err(GpxParseError::NoTrackpoints);
    }
    fixes.sort_by_key(|f| f.t);
    let track_name = track_name.or(metadata_name);
    Ok(ParsedGpx {
        fixes,
        track_name,
        aircraft_id,
    })
}

fn parse_iso_time_ms(raw: &str) -> Option<i64> {
    let fmt = time::format_description::well_known::Rfc3339;
    OffsetDateTime::parse(raw, &fmt)
        .ok()
        .map(oodt_to_ms)
}

fn oodt_to_ms(odt: OffsetDateTime) -> i64 {
    odt.unix_timestamp() * 1000 + i64::from(odt.nanosecond() / 1_000_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<gpx version="1.1" xmlns="http://www.topografix.com/GPX/1/1" xmlns:fv="http://flight_vis.local/gpx/1">
  <trk><name>CC-DEMO1</name><trkseg>
    <trkpt lat="-33.45" lon="-70.55">
      <ele>900</ele>
      <time>2024-06-01T12:00:00Z</time>
      <speed>12.5</speed>
      <fv:accuracy>4.0</fv:accuracy>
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
    fn rejects_doctype() {
        let body = r#"<?xml version="1.0"?><!DOCTYPE foo [<!ENTITY x "1">]><gpx></gpx>"#;
        assert!(matches!(
            parse_gpx_document(body.as_bytes()),
            Err(GpxParseError::DoctypeOrEntity)
        ));
    }
}
