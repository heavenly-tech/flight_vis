//! Copernicus GLO-90 elevation lookup.
//!
//! Tiles are 1°×1° GeoTIFFs named by their south-west corner (`S34W071` covers
//! latitude [-34, -33) and longitude [-71, -70)) and live in `{FLIGHT_DATA}/dem`.
//! `scripts/fetch_dem_tiles.sh` downloads them from
//! `scripts/dem_tiles_chile.txt` (mainland Chile). They are not committed.
//!
//! A missing tile, a nodata sample, or a fix outside the tile is
//! [`DemSample::NoCoverage`]. Public live-trails treat that as fail-closed for
//! personal and club flights alike. [`log_missing_dem_once`] reports an empty
//! tile directory once at boot.

use crate::club::geotiff::{read_geotiff, DemGrid};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, OnceLock};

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

    /// True when at least one GeoTIFF tile sits directly in the DEM directory.
    pub fn has_tiles(&self) -> bool {
        let Ok(entries) = std::fs::read_dir(&self.data_dir) else {
            return false;
        };
        entries.flatten().any(|entry| is_tiff_name(&entry.path()))
    }

    pub fn elevation_m(&self, lat: f64, lon: f64) -> DemSample {
        if !lat.is_finite() || !lon.is_finite() {
            return DemSample::NoCoverage;
        }
        let Some(name) = tile_name(lat, lon) else {
            return DemSample::NoCoverage;
        };
        if let Some(grid) = self.grid_named(&name) {
            if let Some(elev) = grid.sample(lat, lon) {
                return DemSample::Ok(elev);
            }
            // Nodata inside the raster stays excluded. A point just outside
            // this file can still sit on the neighbor's half-pixel overhang:
            // GLO-90 is pixel-is-point, so the south and east slivers of a
            // 1° cell live in the next tile.
            if grid.contains(lat, lon) {
                return DemSample::NoCoverage;
            }
            for extra in raster_edge_neighbors(&grid, lat, lon) {
                if let Some(elev) = self.sample_named(&extra, lat, lon) {
                    return DemSample::Ok(elev);
                }
            }
            return DemSample::NoCoverage;
        }
        for extra in missing_edge_neighbors(lat, lon) {
            if let Some(elev) = self.sample_named(&extra, lat, lon) {
                return DemSample::Ok(elev);
            }
        }
        DemSample::NoCoverage
    }

    fn grid_named(&self, name: &str) -> Option<std::sync::Arc<DemGrid>> {
        let path = tile_path(&self.data_dir, name)?;
        cached_grid(&path)
    }

    fn sample_named(&self, name: &str, lat: f64, lon: f64) -> Option<f64> {
        self.grid_named(name)?.sample(lat, lon)
    }
}

/// Half a 3 arc-second sample, with a little slack. Used only when the named
/// tile file is absent, so an interior miss does not decode a neighbor.
const EDGE_SLIVER_DEG: f64 = 0.001;

fn raster_edge_neighbors(grid: &DemGrid, lat: f64, lon: f64) -> Vec<String> {
    let (_west, east, south, _north) = grid.extent();
    let south_of = lat < south && south - lat <= grid.scale_y;
    let east_of = lon >= east && lon - east <= grid.scale_x;
    edge_tiles(lat, lon, south_of, east_of)
}

fn missing_edge_neighbors(lat: f64, lon: f64) -> Vec<String> {
    let from_south = lat - lat.floor();
    let from_west = lon - lon.floor();
    let south_of = from_south < EDGE_SLIVER_DEG;
    let east_of = (1.0 - from_west) < EDGE_SLIVER_DEG;
    edge_tiles(lat, lon, south_of, east_of)
}

fn edge_tiles(lat: f64, lon: f64, south: bool, east: bool) -> Vec<String> {
    let mut names = Vec::new();
    if south {
        if let Some(name) = tile_name(lat - 1.0, lon) {
            names.push(name);
        }
    }
    if east {
        if let Some(name) = tile_name(lat, lon + 1.0) {
            names.push(name);
        }
    }
    if south && east {
        if let Some(name) = tile_name(lat - 1.0, lon + 1.0) {
            names.push(name);
        }
    }
    names
}

fn is_tiff_name(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("tif") || ext.eq_ignore_ascii_case("tiff"))
}

fn tile_path(dir: &Path, name: &str) -> Option<PathBuf> {
    let tif = dir.join(format!("{name}.tif"));
    if tif.is_file() {
        return Some(tif);
    }
    let tiff = dir.join(format!("{name}.tiff"));
    if tiff.is_file() {
        return Some(tiff);
    }
    None
}

/// South-west corner name. `S34W071` is latitude [-34, -33) and longitude [-71, -70).
/// The boundary itself belongs to the tile whose corner is that point (`-33` is `S33`).
pub fn tile_name(lat: f64, lon: f64) -> Option<String> {
    if !(-90.0..90.0).contains(&lat) || !lon.is_finite() {
        return None;
    }
    let mut lon = lon;
    if lon == 180.0 {
        lon = -180.0;
    }
    if !(-180.0..180.0).contains(&lon) {
        return None;
    }
    let lat_sw = lat.floor() as i32;
    let lon_sw = lon.floor() as i32;
    Some(format_sw(lat_sw, lon_sw))
}

fn format_sw(lat_sw: i32, lon_sw: i32) -> String {
    let (lat_hemi, lat_n) = if lat_sw >= 0 {
        ('N', lat_sw)
    } else {
        ('S', -lat_sw)
    };
    let (lon_hemi, lon_n) = if lon_sw >= 0 {
        ('E', lon_sw)
    } else {
        ('W', -lon_sw)
    };
    format!("{lat_hemi}{lat_n:02}{lon_hemi}{lon_n:03}")
}

/// Parse a `S34W071` / `N00E000` stem into `(lat_sw, lon_sw)` degrees.
#[cfg(test)]
fn parse_tile_stem(stem: &str) -> Option<(i32, i32)> {
    let bytes = stem.as_bytes();
    if bytes.len() != 7 {
        return None;
    }
    let lat_n: i32 = stem[1..3].parse().ok()?;
    let lon_n: i32 = stem[4..7].parse().ok()?;
    let lat_sw = match bytes[0] {
        b'N' | b'n' => lat_n,
        b'S' | b's' => -lat_n,
        _ => return None,
    };
    let lon_sw = match bytes[3] {
        b'E' | b'e' => lon_n,
        b'W' | b'w' => -lon_n,
        _ => return None,
    };
    if !(0..=90).contains(&lat_n) || !(0..=180).contains(&lon_n) {
        return None;
    }
    Some((lat_sw, lon_sw))
}

/// Log once, at error level, when `{flight_data}/dem` has no GeoTIFF tiles.
///
/// Personal and club public flights stay fail-closed until a tile covers the
/// fix. The log names the path so an empty feed is not silent.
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

const CACHE_MAX_BYTES: usize = 64 * 1024 * 1024;
const CACHE_MAX_TILES: usize = 12;

struct TileCache {
    order: VecDeque<PathBuf>,
    map: HashMap<PathBuf, std::sync::Arc<DemGrid>>,
    bytes: usize,
    max_bytes: usize,
    max_tiles: usize,
}

impl TileCache {
    fn new() -> Self {
        Self {
            order: VecDeque::new(),
            map: HashMap::new(),
            bytes: 0,
            max_bytes: CACHE_MAX_BYTES,
            max_tiles: CACHE_MAX_TILES,
        }
    }

    fn get(&mut self, path: &Path) -> Option<std::sync::Arc<DemGrid>> {
        if !self.map.contains_key(path) {
            return None;
        }
        self.order.retain(|p| p != path);
        self.order.push_back(path.to_path_buf());
        self.map.get(path).cloned()
    }

    fn insert(&mut self, path: PathBuf, grid: DemGrid) {
        if let Some(prev) = self.map.remove(&path) {
            self.bytes = self.bytes.saturating_sub(prev.byte_len());
            self.order.retain(|p| p != &path);
        }
        let nbytes = grid.byte_len();
        self.map.insert(path.clone(), std::sync::Arc::new(grid));
        self.order.push_back(path);
        self.bytes += nbytes;
        self.evict();
    }

    fn evict(&mut self) {
        while self.map.len() > self.max_tiles || self.bytes > self.max_bytes {
            let Some(old) = self.order.pop_front() else {
                break;
            };
            if let Some(grid) = self.map.remove(&old) {
                self.bytes = self.bytes.saturating_sub(grid.byte_len());
            }
        }
    }
}

fn cache() -> &'static Mutex<TileCache> {
    static CACHE: OnceLock<Mutex<TileCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(TileCache::new()))
}

fn with_cache<R>(f: impl FnOnce(&mut TileCache) -> R) -> R {
    let mut guard = cache().lock().unwrap_or_else(|err| err.into_inner());
    f(&mut guard)
}

fn cached_grid(path: &Path) -> Option<std::sync::Arc<DemGrid>> {
    if let Some(hit) = with_cache(|c| c.get(path)) {
        return Some(hit);
    }
    let grid = match read_geotiff(path) {
        Ok(grid) => grid,
        Err(error) => {
            log::warn!("DEM tile {}: {error}", path.display());
            return None;
        }
    };
    let path_buf = path.to_path_buf();
    Some(with_cache(|c| {
        if let Some(hit) = c.get(&path_buf) {
            return hit;
        }
        c.insert(path_buf.clone(), grid);
        c.get(&path_buf).expect("tile just inserted")
    }))
}

/// Flat 2×2 pixel-is-area tile covering the named 1° cell. Test fixtures only.
#[cfg(test)]
pub fn write_flat_tile(dem_dir: &Path, stem: &str, elev_m: f64) {
    let (lat_sw, lon_sw) = parse_tile_stem(stem).unwrap_or_else(|| panic!("bad tile stem {stem}"));
    let grid = DemGrid {
        width: 2,
        height: 2,
        origin_x: lon_sw as f64,
        origin_y: (lat_sw + 1) as f64,
        tie_i: 0.0,
        tie_j: 0.0,
        scale_x: 0.5,
        scale_y: 0.5,
        pixel_is_point: false,
        nodata: Some(-32767.0),
        samples: vec![elev_m as f32; 4],
    };
    crate::club::geotiff::write_geotiff(&dem_dir.join(format!("{stem}.tif")), &grid).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::club::geotiff::write_geotiff;

    fn grid_point(values: [f32; 4]) -> DemGrid {
        DemGrid {
            width: 2,
            height: 2,
            origin_x: -71.0,
            origin_y: -33.0,
            tie_i: 0.0,
            tie_j: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            pixel_is_point: true,
            nodata: Some(-32767.0),
            samples: values.to_vec(),
        }
    }

    #[test]
    fn sw_corner_names_include_negative_boundaries() {
        assert_eq!(tile_name(-33.5, -70.5).as_deref(), Some("S34W071"));
        assert_eq!(tile_name(-34.0, -71.0).as_deref(), Some("S34W071"));
        assert_eq!(tile_name(-33.0, -70.0).as_deref(), Some("S33W070"));
        assert_eq!(tile_name(-0.1, -0.1).as_deref(), Some("S01W001"));
        assert_eq!(tile_name(0.0, 0.0).as_deref(), Some("N00E000"));
        assert_eq!(tile_name(33.2, 70.8).as_deref(), Some("N33E070"));
        assert_eq!(tile_name(33.0, -180.0).as_deref(), Some("N33W180"));
        assert_eq!(parse_tile_stem("S34W071"), Some((-34, -71)));
        assert_eq!(parse_tile_stem("N00E000"), Some((0, 0)));
    }

    #[test]
    fn known_flat_tile_and_bilinear_corners() {
        let dir = tempfile::tempdir().unwrap();
        let dem = dir.path().join("dem");
        write_flat_tile(&dem, "S34W071", 650.0);
        let idx = DemIndex::new(dir.path());
        assert!(idx.has_tiles());
        match idx.elevation_m(-33.456, -70.548) {
            DemSample::Ok(elev) => assert!((elev - 650.0).abs() < 1e-3),
            DemSample::NoCoverage => panic!("flat tile missed SCTB"),
        }
        assert!(matches!(
            idx.elevation_m(-34.05, -70.548),
            DemSample::NoCoverage
        ));

        let ramp = grid_point([10.0, 20.0, 30.0, 40.0]);
        let path = dem.join("ramp.tif");
        write_geotiff(&path, &ramp).unwrap();
        let loaded = read_geotiff(&path).unwrap();
        assert!(loaded.pixel_is_point);
        let at = |lat, lon| loaded.sample(lat, lon).unwrap();
        assert!((at(-33.0, -71.0) - 10.0).abs() < 1e-3);
        assert!((at(-33.0, -70.5) - 15.0).abs() < 1e-3);
        assert!((at(-33.5, -71.0) - 20.0).abs() < 1e-3);
        assert!((at(-33.5, -70.5) - 25.0).abs() < 1e-3);
        assert!((at(-34.0, -71.0) - 30.0).abs() < 1e-3);
        assert!((at(-34.0, -70.0) - 40.0).abs() < 1e-3);
    }

    #[test]
    fn pixel_is_area_bilinear_and_nodata() {
        let mut area = DemGrid {
            width: 2,
            height: 2,
            origin_x: -71.0,
            origin_y: -33.0,
            tie_i: 0.0,
            tie_j: 0.0,
            scale_x: 0.5,
            scale_y: 0.5,
            pixel_is_point: false,
            nodata: Some(-32767.0),
            samples: vec![100.0, 200.0, 300.0, 400.0],
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("area.tif");
        write_geotiff(&path, &area).unwrap();
        let loaded = read_geotiff(&path).unwrap();
        assert!(!loaded.pixel_is_point);
        let center = loaded.sample(-33.5, -70.5).unwrap();
        assert!((center - 250.0).abs() < 1e-2);
        let nw = loaded.sample(-33.25, -70.75).unwrap();
        assert!((nw - 100.0).abs() < 1e-2);
        let sw = loaded.sample(-34.0, -71.0).unwrap();
        assert!((sw - 300.0).abs() < 1e-2);
        assert!(loaded.sample(-33.0, -70.0).is_none());

        area.samples[0] = -32767.0;
        assert!(area.sample(-33.25, -70.75).is_none());
        assert!(area.sample(-33.5, -70.5).is_none());
        let se = area.sample(-33.75, -70.25).unwrap();
        assert!((se - 400.0).abs() < 1e-2);
    }

    #[test]
    fn pixel_is_point_sliver_comes_from_the_neighbor_tile() {
        // GLO-90 puts the NW sample on the integer corner and the opposite
        // corner one sample short, so the south and east edges of the named
        // cell are in the next tile. Scale 0.5 makes that sliver obvious.
        let dir = tempfile::tempdir().unwrap();
        let dem = dir.path().join("dem");
        let point = |stem: &str, origin_x: f64, origin_y: f64, elev: f32| {
            write_geotiff(
                &dem.join(format!("{stem}.tif")),
                &DemGrid {
                    width: 2,
                    height: 2,
                    origin_x,
                    origin_y,
                    tie_i: 0.0,
                    tie_j: 0.0,
                    scale_x: 0.5,
                    scale_y: 0.5,
                    pixel_is_point: true,
                    nodata: Some(-32767.0),
                    samples: vec![elev; 4],
                },
            )
            .unwrap();
        };
        point("S34W071", -71.0, -33.0, 100.0);
        point("S35W071", -71.0, -34.0, 200.0);
        point("S34W070", -70.0, -33.0, 300.0);
        let idx = DemIndex::new(dir.path());
        assert_eq!(idx.elevation_m(-33.5, -70.5), DemSample::Ok(100.0));
        assert_eq!(idx.elevation_m(-33.9, -70.5), DemSample::Ok(200.0));
        assert_eq!(idx.elevation_m(-33.5, -70.1), DemSample::Ok(300.0));
    }

    #[test]
    fn missing_tile_and_empty_dir() {
        let dir = tempfile::tempdir().unwrap();
        let idx = DemIndex::new(dir.path());
        assert!(!idx.has_tiles());
        assert!(matches!(
            idx.elevation_m(-33.45, -70.55),
            DemSample::NoCoverage
        ));
        std::fs::create_dir_all(idx.tile_dir()).unwrap();
        std::fs::write(idx.tile_dir().join("notes.txt"), "not a tile").unwrap();
        assert!(!idx.has_tiles());
    }

    #[test]
    fn lru_evicts_down_to_the_budget() {
        let mut cache = TileCache::new();
        cache.max_tiles = 2;
        cache.max_bytes = 64;
        let dir = tempfile::tempdir().unwrap();
        let mut paths = Vec::new();
        for i in 0..3 {
            let path = dir.path().join(format!("t{i}.tif"));
            let grid = DemGrid {
                width: 8,
                height: 1,
                origin_x: 0.0,
                origin_y: 1.0,
                tie_i: 0.0,
                tie_j: 0.0,
                scale_x: 1.0,
                scale_y: 1.0,
                pixel_is_point: false,
                nodata: None,
                samples: vec![i as f32; 8],
            };
            cache.insert(path.clone(), grid);
            paths.push(path);
        }
        assert!(cache.map.len() <= cache.max_tiles);
        assert!(cache.bytes <= cache.max_bytes);
        assert!(!cache.map.contains_key(&paths[0]));
        assert!(cache.map.contains_key(&paths[2]));
    }

    #[test]
    fn ground_phone_near_sctb_is_under_300_ft() {
        use crate::club::geo::{egm96_undulation_m, METERS_PER_FOOT};
        use crate::club::map_filter::{evaluate_public_altitude, AltitudeEval, AltitudeMode};
        use crate::live::LiveFix;

        let n = egm96_undulation_m(-33.456, -70.548);
        assert!(
            (25.0..=30.0).contains(&n),
            "EGM96 N near SCTB should be about +25..30 m, got {n}"
        );
        let dir = tempfile::tempdir().unwrap();
        write_flat_tile(&dir.path().join("dem"), "S34W071", 650.0);
        let dem = DemIndex::new(dir.path());
        let hae = 650.0 + n;
        let fix = LiveFix {
            t: 0,
            lat: -33.456,
            lon: -70.548,
            alt: Some(hae),
            alt_ref: Some("wgs84_ellipsoid".into()),
            speed: None,
            course: None,
            accuracy: None,
        };
        let eval = evaluate_public_altitude(&fix, AltitudeMode::Agl, 300.0, &dem);
        assert_eq!(eval, AltitudeEval::Fail);
        let agl_ft = (hae - n - 650.0) / METERS_PER_FOOT;
        assert!(agl_ft.abs() < 1.0, "ground AGL was {agl_ft} ft");

        let msl = LiveFix {
            alt_ref: Some("msl".into()),
            alt: Some(650.0),
            ..fix
        };
        assert_eq!(
            evaluate_public_altitude(&msl, AltitudeMode::Agl, 300.0, &dem),
            AltitudeEval::Fail
        );
    }
}
