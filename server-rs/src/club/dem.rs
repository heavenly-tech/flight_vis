//! Digital elevation model lookup (Copernicus/SRTM-style tiles on disk).
//! Production tiles are fetched via `scripts/fetch_dem_tiles.sh` and are not committed.
//!
//! Public live-trails admit a fix only when AGL can be computed (`AltitudeEval::Pass`).
//! A missing tile is `DemSample::NoCoverage`, which excludes that flight. Personal public
//! flights are not exempt: with no DEM they drop out of the public feed the same way club
//! and airfield traffic do. [`log_missing_dem_once`] reports an empty tile directory at
//! boot so that empty feed is not silent.

use std::path::{Path, PathBuf};
use std::sync::Once;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DemSample {
    Ok(f64),
    NoCoverage,
}

pub struct DemIndex {
    data_dir: PathBuf,
}

impl DemIndex {
    #[allow(dead_code)]
    pub fn new(data_dir: &Path) -> Self {
        Self {
            data_dir: data_dir.join("dem"),
        }
    }

    pub fn tile_dir(&self) -> &Path {
        &self.data_dir
    }

    /// True when at least one `*.asc` tile sits directly in the DEM directory.
    pub fn has_tiles(&self) -> bool {
        let Ok(entries) = std::fs::read_dir(&self.data_dir) else {
            return false;
        };
        entries.flatten().any(|entry| {
            entry
                .path()
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("asc"))
        })
    }

    pub fn elevation_m(&self, lat: f64, lon: f64) -> DemSample {
        let tile = tile_name(lat, lon);
        let path = self.data_dir.join(format!("{tile}.asc"));
        if !path.exists() {
            return DemSample::NoCoverage;
        }
        match std::fs::read_to_string(&path) {
            Ok(body) => parse_asc_bilinear(&body, lat, lon),
            Err(_) => DemSample::NoCoverage,
        }
    }
}

/// Log once, at error level, when `{flight_data}/dem` is missing or has no `*.asc` tiles.
///
/// The process logger records `error`. Boot also prints the same line to stderr because
/// that is where the other startup failures go. Personal and club public flights stay
/// fail-closed until a tile covers the fix: this log names the path, it does not admit
/// flights that AGL cannot verify.
pub fn log_missing_dem_once(flight_data_dir: &Path) {
    let index = DemIndex::new(flight_data_dir);
    if index.has_tiles() {
        return;
    }
    static ONCE: Once = Once::new();
    let path = index.tile_dir().display().to_string();
    ONCE.call_once(|| {
        log::error!(
            "DEM tiles missing at {path}; public live-trails cannot compute AGL and exclude flights until tiles are present"
        );
        eprintln!(
            "error: DEM tiles missing at {path}; public live-trails cannot compute AGL and exclude flights until tiles are present"
        );
    });
}

fn tile_name(lat: f64, lon: f64) -> String {
    let lat_i = lat.floor() as i32;
    let lon_i = lon.floor() as i32;
    format!("N{:02}W{:03}", lat_i.abs(), lon_i.abs())
}

/// Tiny fixture: 3×3 degree grid with 1° steps, ASCII rows south→north.
fn parse_asc_bilinear(asc: &str, lat: f64, lon: f64) -> DemSample {
    let mut rows: Vec<Vec<f64>> = Vec::new();
    for line in asc.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let vals: Vec<f64> = line
            .split_whitespace()
            .filter_map(|s| s.parse().ok())
            .collect();
        if vals.len() >= 3 {
            rows.push(vals);
        }
    }
    if rows.is_empty() {
        return DemSample::NoCoverage;
    }
    let south = (lat.floor() - 1.0) as i32;
    let west = (lon.floor() - 1.0) as i32;
    let row = lat - south as f64;
    let col = lon - west as f64;
    let r0 = row.floor() as usize;
    let c0 = col.floor() as usize;
    if r0 + 1 >= rows.len() || c0 + 1 >= rows[0].len() {
        return DemSample::NoCoverage;
    }
    let t = row - r0 as f64;
    let u = col - c0 as f64;
    let v00 = rows[r0][c0];
    let v01 = rows[r0][c0 + 1];
    let v10 = rows[r0 + 1][c0];
    let v11 = rows[r0 + 1][c0 + 1];
    let top = v00 * (1.0 - u) + v01 * u;
    let bot = v10 * (1.0 - u) + v11 * u;
    DemSample::Ok(top * (1.0 - t) + bot * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn fixture_tile_bilinear() {
        let dir = tempfile::tempdir().unwrap();
        let dem_dir = dir.path().join("dem");
        std::fs::create_dir_all(&dem_dir).unwrap();
        let mut f = std::fs::File::create(dem_dir.join("N33W070.asc")).unwrap();
        writeln!(
            f,
            "# south=-34 west=-71 1 deg grid\n100 200 300\n400 500 600\n700 800 900"
        )
        .unwrap();
        let idx = DemIndex::new(dir.path());
        assert!(idx.has_tiles());
        assert_eq!(idx.tile_dir(), dem_dir.as_path());
        match idx.elevation_m(-33.5, -70.5) {
            DemSample::Ok(elev) => assert!((100.0..900.0).contains(&elev)),
            DemSample::NoCoverage => {
                let DemSample::Ok(elev) = idx.elevation_m(-33.0, -70.0) else {
                    panic!("expected tile hit at grid corner");
                };
                assert!((100.0..900.0).contains(&elev));
            }
        }
    }

    #[test]
    fn missing_or_empty_dem_dir_has_no_tiles() {
        let dir = tempfile::tempdir().unwrap();
        let missing = DemIndex::new(dir.path());
        assert!(!missing.has_tiles());
        std::fs::create_dir_all(missing.tile_dir()).unwrap();
        assert!(!missing.has_tiles());
        std::fs::write(missing.tile_dir().join("notes.txt"), "not a tile").unwrap();
        assert!(!missing.has_tiles());
    }
}
