use std::f64::consts::PI;

const EARTH_RADIUS_KM: f64 = 6371.0;

pub fn haversine_km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let lat1 = lat1.to_radians();
    let lat2 = lat2.to_radians();
    let dlat = lat2 - lat1;
    let dlon = (lon2 - lon1).to_radians();
    let a = (dlat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon / 2.0).sin().powi(2);
    let c = 2.0 * a.sqrt().asin();
    EARTH_RADIUS_KM * c
}

/// Rough bounding box for SQL prefilter (includes corners slightly outside the circle).
#[allow(dead_code)]
pub fn bbox_for_radius_km(lat: f64, lon: f64, radius_km: f64) -> (f64, f64, f64, f64) {
    let dlat = radius_km / EARTH_RADIUS_KM * (180.0 / PI);
    let dlon = radius_km / (EARTH_RADIUS_KM * lat.to_radians().cos()) * (180.0 / PI);
    (lat - dlat, lat + dlat, lon - dlon, lon + dlon)
}

/// Spherical-cap bounding box for SQL prefiltering a great-circle radius query.
///
/// Returns `(min_lat, max_lat, lon_range)`. `lon_range` is `None` whenever the search
/// circle reaches/covers a pole or crosses the antimeridian (`±180°`), so callers can
/// skip the longitude SQL prefilter and rely on exact `haversine_km` filtering.
pub fn safe_bbox_for_radius_km(
    lat: f64,
    lon: f64,
    radius_km: f64,
) -> (f64, f64, Option<(f64, f64)>) {
    const EPS_DEG: f64 = 1e-6;
    let angular_r = radius_km / EARTH_RADIUS_KM;
    let dlat_deg = angular_r.to_degrees() + EPS_DEG;
    let raw_min_lat = lat - dlat_deg;
    let raw_max_lat = lat + dlat_deg;
    let min_lat = raw_min_lat.max(-90.0);
    let max_lat = raw_max_lat.min(90.0);

    if raw_min_lat <= -90.0 || raw_max_lat >= 90.0 {
        return (min_lat, max_lat, None);
    }

    let sin_dlon = angular_r.sin() / lat.to_radians().cos();
    if !sin_dlon.is_finite() || sin_dlon >= 1.0 {
        return (min_lat, max_lat, None);
    }

    let dlon_deg = sin_dlon.asin().to_degrees() + EPS_DEG;
    let min_lon = lon - dlon_deg;
    let max_lon = lon + dlon_deg;
    if !min_lon.is_finite() || !max_lon.is_finite() || min_lon < -180.0 || max_lon > 180.0 {
        return (min_lat, max_lat, None);
    }

    (min_lat, max_lat, Some((min_lon, max_lon)))
}

/// EGM96 geoid undulation N in meters, from the committed 0.25° grid
/// (`public/geoid/egm96-025deg.bin`, the same NGA grid the web client uses).
///
/// Ellipsoidal height = orthometric height + N. Around Santiago N is about +27 m.
/// GLO-90 terrain is orthometric, so AGL for a WGS84 ellipsoid fix is `HAE - N - terrain`.
pub fn egm96_undulation_m(lat: f64, lon: f64) -> f64 {
    let grid = geoid_values();
    geoid_bilinear(grid, lat, lon)
}

const GEOID_STEP_DEG: f64 = 0.25;
const GEOID_LAT_MIN: f64 = -90.0;
const GEOID_LAT_MAX: f64 = 90.0;
const GEOID_LON_MIN: f64 = -180.0;
const GEOID_LON_MAX: f64 = 179.75;
const GEOID_LAT_COUNT: usize = 721;
const GEOID_LON_COUNT: usize = 1440;

fn geoid_values() -> &'static [f32] {
    static GRID: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();
    GRID.get_or_init(|| {
        let bytes = include_bytes!("../../../public/geoid/egm96-025deg.bin");
        assert_eq!(
            bytes.len(),
            GEOID_LAT_COUNT * GEOID_LON_COUNT * 4,
            "EGM96 grid size"
        );
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| f32::from_le_bytes(*chunk))
            .collect()
    })
}

fn geoid_bilinear(grid: &[f32], lat: f64, lon: f64) -> f64 {
    let lat = lat.clamp(GEOID_LAT_MIN, GEOID_LAT_MAX - 1e-9);
    let mut lon = lon;
    while lon < GEOID_LON_MIN {
        lon += 360.0;
    }
    while lon > GEOID_LON_MAX + GEOID_STEP_DEG {
        lon -= 360.0;
    }
    let lon = lon.clamp(GEOID_LON_MIN, GEOID_LON_MAX);
    let lat_idx = (GEOID_LAT_MAX - lat) / GEOID_STEP_DEG;
    let lon_idx = (lon - GEOID_LON_MIN) / GEOID_STEP_DEG;
    let lat0 = lat_idx.floor() as usize;
    let lon0 = lon_idx.floor() as usize;
    let lat1 = (lat0 + 1).min(GEOID_LAT_COUNT - 1);
    let lon1 = (lon0 + 1).min(GEOID_LON_COUNT - 1);
    let ty = lat_idx - lat0 as f64;
    let tx = lon_idx - lon0 as f64;
    let at = |row: usize, col: usize| f64::from(grid[row * GEOID_LON_COUNT + col]);
    let n00 = at(lat0, lon0);
    let n01 = at(lat0, lon1);
    let n10 = at(lat1, lon0);
    let n11 = at(lat1, lon1);
    let n0 = n00 * (1.0 - tx) + n01 * tx;
    let n1 = n10 * (1.0 - tx) + n11 * tx;
    n0 * (1.0 - ty) + n1 * ty
}

pub const METERS_PER_FOOT: f64 = 0.3048;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn egm96_santiago_is_about_plus_27_m() {
        let n = egm96_undulation_m(-33.4, -70.57);
        assert!(
            (n - 27.467).abs() <= 0.25,
            "Santiago N was {n}, expected ~27.467"
        );
        assert!((25.0..=30.0).contains(&n));
    }

    #[test]
    fn haversine_known_distance() {
        let km = haversine_km(-33.45, -70.65, -33.40, -70.65);
        assert!(km > 5.0 && km < 6.0);
    }

    #[test]
    fn bbox_contains_center() {
        let (min_lat, max_lat, min_lon, max_lon) = bbox_for_radius_km(-33.0, -70.0, 100.0);
        assert!(min_lat < -33.0 && max_lat > -33.0);
        assert!(min_lon < -70.0 && max_lon > -70.0);
    }

    #[test]
    fn safe_bbox_handles_mid_lat_high_lat_poles_and_antimeridian() {
        // Mid-latitude
        let (min_lat, max_lat, lon_range) = safe_bbox_for_radius_km(-33.456, -70.548, 20.0);
        let (min_lon, max_lon) = lon_range.expect("mid-lat lon range");
        assert!(min_lat < -33.456 && max_lat > -33.456);
        assert!(min_lon < -70.548 && max_lon > -70.548);

        // High-latitude tangent point inside 500 km circle must stay inside lon_range
        let (hi_min_lat, hi_max_lat, hi_lon_range) = safe_bbox_for_radius_km(60.0, 0.0, 500.0);
        let (hi_min_lon, hi_max_lon) = hi_lon_range.expect("60N lon range");
        assert!(haversine_km(60.0, 0.0, 60.35, 9.01) <= 500.0);
        assert!((hi_min_lat..=hi_max_lat).contains(&60.35));
        assert!((hi_min_lon..=hi_max_lon).contains(&9.01));

        // Covers north pole -> lon prefilter skipped
        let (p_min_lat, p_max_lat, p_lon_range) = safe_bbox_for_radius_km(88.0, 10.0, 500.0);
        assert!(p_min_lat < 88.0 && p_max_lat == 90.0);
        assert!(p_lon_range.is_none());

        // Crosses antimeridian -> lon prefilter skipped, and haversine wraps cleanly
        let (_, _, am_lon_range) = safe_bbox_for_radius_km(0.0, 179.95, 20.0);
        assert!(am_lon_range.is_none());
        let cross_km = haversine_km(0.0, 179.95, 0.0, -179.95);
        assert!(cross_km > 10.0 && cross_km < 12.0);
    }
}
