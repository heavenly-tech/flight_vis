//! Minimal GeoTIFF DEM tile reader (and a test writer).
//!
//! Production tiles are Copernicus GLO-90 Cloud Optimized GeoTIFFs: Float32,
//! geographic, ModelPixelScale + ModelTiepoint. Decoding uses the pure-Rust
//! `tiff` crate (`deflate` and `lzw` only). The test writer emits a classic
//! little-endian uncompressed tile so bilinear tests do not need a real COG.

use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::Path;

use tiff::decoder::{Decoder, DecodingResult, Limits};
use tiff::tags::Tag;

const GDAL_NODATA: Tag = Tag::GdalNodata;
const RASTER_PIXEL_IS_POINT: u16 = 2;
const GT_RASTER_TYPE_GEO_KEY: u16 = 1025;

#[derive(Debug, Clone)]
pub struct DemGrid {
    pub width: usize,
    pub height: usize,
    /// World X (longitude) of the tiepoint.
    pub origin_x: f64,
    /// World Y (latitude) of the tiepoint.
    pub origin_y: f64,
    pub tie_i: f64,
    pub tie_j: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    /// GeoTIFF `GTRasterTypeGeoKey`: point means the tiepoint is a pixel center.
    pub pixel_is_point: bool,
    pub nodata: Option<f64>,
    pub samples: Vec<f32>,
}

impl DemGrid {
    pub fn byte_len(&self) -> usize {
        self.samples.len() * std::mem::size_of::<f32>()
    }

    /// Geographic footprint. The south and west edges are inclusive; the north
    /// and east edges belong to the next 1° tile.
    pub fn contains(&self, lat: f64, lon: f64) -> bool {
        let (west, east, south, north) = self.extent();
        lon >= west && lon < east && lat >= south && lat < north
    }

    pub fn extent(&self) -> (f64, f64, f64, f64) {
        let (lon0, lat0) = self.pixel_center(0, 0);
        let (lon1, lat1) = self.pixel_center(self.width - 1, self.height - 1);
        let hx = self.scale_x * 0.5;
        let hy = self.scale_y * 0.5;
        let west = lon0.min(lon1) - hx;
        let east = lon0.max(lon1) + hx;
        let south = lat0.min(lat1) - hy;
        let north = lat0.max(lat1) + hy;
        (west, east, south, north)
    }

    fn pixel_center(&self, col: usize, row: usize) -> (f64, f64) {
        let (i, j) = if self.pixel_is_point {
            (col as f64, row as f64)
        } else {
            (col as f64 + 0.5, row as f64 + 0.5)
        };
        let lon = self.origin_x + (i - self.tie_i) * self.scale_x;
        let lat = self.origin_y - (j - self.tie_j) * self.scale_y;
        (lon, lat)
    }

    /// Bilinear elevation in meters. `None` when the point is outside the tile,
    /// or any contributing sample is nodata / non-finite.
    pub fn sample(&self, lat: f64, lon: f64) -> Option<f64> {
        if !self.contains(lat, lon) || self.width == 0 || self.height == 0 {
            return None;
        }
        let (col_f, row_f) = if self.pixel_is_point {
            (
                self.tie_i + (lon - self.origin_x) / self.scale_x,
                self.tie_j + (self.origin_y - lat) / self.scale_y,
            )
        } else {
            (
                self.tie_i + (lon - self.origin_x) / self.scale_x - 0.5,
                self.tie_j + (self.origin_y - lat) / self.scale_y - 0.5,
            )
        };
        if !col_f.is_finite() || !row_f.is_finite() {
            return None;
        }
        let max_c = (self.width - 1) as f64;
        let max_r = (self.height - 1) as f64;
        if col_f < -0.5 || row_f < -0.5 || col_f > max_c + 0.5 || row_f > max_r + 0.5 {
            return None;
        }
        let col_f = col_f.clamp(0.0, max_c);
        let row_f = row_f.clamp(0.0, max_r);
        let c0 = col_f.floor() as usize;
        let r0 = row_f.floor() as usize;
        let c1 = (c0 + 1).min(self.width - 1);
        let r1 = (r0 + 1).min(self.height - 1);
        let u = col_f - c0 as f64;
        let t = row_f - r0 as f64;
        let v00 = self.at(r0, c0)?;
        let v01 = self.at(r0, c1)?;
        let v10 = self.at(r1, c0)?;
        let v11 = self.at(r1, c1)?;
        let top = v00 * (1.0 - u) + v01 * u;
        let bot = v10 * (1.0 - u) + v11 * u;
        Some(top * (1.0 - t) + bot * t)
    }

    fn at(&self, row: usize, col: usize) -> Option<f64> {
        let v = *self.samples.get(row * self.width + col)?;
        if !v.is_finite() {
            return None;
        }
        if let Some(nodata) = self.nodata {
            if (f64::from(v) - nodata).abs() <= 1e-3 {
                return None;
            }
        }
        Some(f64::from(v))
    }
}

pub fn read_geotiff(path: &Path) -> Result<DemGrid, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let reader = BufReader::new(file);
    read_geotiff_from(reader)
}

fn read_geotiff_from<R: Read + Seek>(reader: R) -> Result<DemGrid, String> {
    let mut decoder = Decoder::new(reader).map_err(|e| e.to_string())?;
    let mut limits = Limits::default();
    limits.decoding_buffer_size = 64 * 1024 * 1024;
    decoder = decoder.with_limits(limits);

    let (width, height) = decoder.dimensions().map_err(|e| e.to_string())?;
    let width = width as usize;
    let height = height as usize;
    if width == 0 || height == 0 || width.saturating_mul(height) > 16_000_000 {
        return Err("dem tile dimensions out of range".into());
    }

    let scale = decoder
        .get_tag_f64_vec(Tag::ModelPixelScaleTag)
        .map_err(|e| e.to_string())?;
    let tie = decoder
        .get_tag_f64_vec(Tag::ModelTiepointTag)
        .map_err(|e| e.to_string())?;
    if scale.len() < 2 || tie.len() < 6 || scale[0] <= 0.0 || scale[1] <= 0.0 {
        return Err("dem tile georeferencing is incomplete".into());
    }

    let pixel_is_point = decoder
        .get_tag_u16_vec(Tag::GeoKeyDirectoryTag)
        .ok()
        .map(|keys| raster_is_point(&keys))
        .unwrap_or(false);
    let nodata = decoder
        .get_tag_ascii_string(GDAL_NODATA)
        .ok()
        .and_then(|raw| parse_nodata(&raw));

    let decoded = decoder.read_image().map_err(|e| e.to_string())?;
    let samples = samples_f32(decoded, width * height)?;

    Ok(DemGrid {
        width,
        height,
        origin_x: tie[3],
        origin_y: tie[4],
        tie_i: tie[0],
        tie_j: tie[1],
        scale_x: scale[0],
        scale_y: scale[1].abs(),
        pixel_is_point,
        nodata,
        samples,
    })
}

fn raster_is_point(keys: &[u16]) -> bool {
    if keys.len() < 4 {
        return false;
    }
    let count = keys[3] as usize;
    let mut i = 4;
    for _ in 0..count {
        if i + 4 > keys.len() {
            break;
        }
        let id = keys[i];
        let location = keys[i + 1];
        let value = keys[i + 3];
        if id == GT_RASTER_TYPE_GEO_KEY && location == 0 {
            return value == RASTER_PIXEL_IS_POINT;
        }
        i += 4;
    }
    false
}

fn parse_nodata(raw: &str) -> Option<f64> {
    let trimmed = raw.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("nan") {
        return None;
    }
    trimmed.parse::<f64>().ok().filter(|n| n.is_finite())
}

fn samples_f32(decoded: DecodingResult, expected: usize) -> Result<Vec<f32>, String> {
    let samples = match decoded {
        DecodingResult::F32(v) => v,
        DecodingResult::F64(v) => v.into_iter().map(|n| n as f32).collect(),
        DecodingResult::I16(v) => v.into_iter().map(f32::from).collect(),
        DecodingResult::U16(v) => v.into_iter().map(f32::from).collect(),
        DecodingResult::I32(v) => v.into_iter().map(|n| n as f32).collect(),
        DecodingResult::U32(v) => v.into_iter().map(|n| n as f32).collect(),
        other => {
            return Err(format!(
                "dem tile sample type is not an elevation grid ({other:?})"
            ))
        }
    };
    if samples.len() != expected {
        return Err(format!(
            "dem tile has {} samples, expected {expected}",
            samples.len()
        ));
    }
    Ok(samples)
}

/// Classic little-endian uncompressed Float32 GeoTIFF for tests.
#[cfg(test)]
pub fn write_geotiff(path: &Path, grid: &DemGrid) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let bytes = encode_geotiff(grid);
    std::fs::write(path, bytes)
}

#[cfg(test)]
fn encode_geotiff(grid: &DemGrid) -> Vec<u8> {
    let mut buf = vec![0u8; 8];
    buf[0] = b'I';
    buf[1] = b'I';
    buf[2..4].copy_from_slice(&42u16.to_le_bytes());

    for sample in &grid.samples {
        buf.extend_from_slice(&sample.to_le_bytes());
    }
    let pixels_off = 8u32;
    let pixels_len = (grid.samples.len() * 4) as u32;

    let scale_off = align2(&mut buf);
    for n in [grid.scale_x, grid.scale_y, 0.0] {
        buf.extend_from_slice(&n.to_le_bytes());
    }
    let tie_off = align2(&mut buf);
    for n in [
        grid.tie_i,
        grid.tie_j,
        0.0,
        grid.origin_x,
        grid.origin_y,
        0.0,
    ] {
        buf.extend_from_slice(&n.to_le_bytes());
    }

    let raster_type = if grid.pixel_is_point { 2u16 } else { 1 };
    // version, revision, minor, key count, then 3 keys of 4 shorts.
    let mut keys = Vec::new();
    for n in [1u16, 1, 0, 3] {
        keys.extend_from_slice(&n.to_le_bytes());
    }
    // GTModelTypeGeoKey = 2 (geographic), stored inline.
    for n in [1024u16, 0, 1, 2] {
        keys.extend_from_slice(&n.to_le_bytes());
    }
    for n in [GT_RASTER_TYPE_GEO_KEY, 0, 1, raster_type] {
        keys.extend_from_slice(&n.to_le_bytes());
    }
    // GeographicTypeGeoKey = 4326.
    for n in [2048u16, 0, 1, 4326] {
        keys.extend_from_slice(&n.to_le_bytes());
    }
    let keys_off = align2(&mut buf);
    let keys_count = (keys.len() / 2) as u32;
    buf.extend_from_slice(&keys);

    let nodata_bytes = grid.nodata.map(|n| {
        let mut s = format!("{n}");
        s.push('\0');
        s.into_bytes()
    });
    let nodata_off = nodata_bytes.as_ref().map(|raw| {
        let off = align2(&mut buf);
        buf.extend_from_slice(raw);
        off
    });

    let ifd_off = align2(&mut buf);
    buf[4..8].copy_from_slice(&ifd_off.to_le_bytes());

    let mut entries: Vec<(u16, u16, u32, [u8; 4])> = Vec::new();
    let push_short = |entries: &mut Vec<_>, tag, value: u16| {
        let mut inline = [0u8; 4];
        inline[..2].copy_from_slice(&value.to_le_bytes());
        entries.push((tag, 3, 1, inline));
    };
    let push_long = |entries: &mut Vec<_>, tag, value: u32| {
        entries.push((tag, 4, 1, value.to_le_bytes()));
    };
    push_long(&mut entries, 256, grid.width as u32);
    push_long(&mut entries, 257, grid.height as u32);
    push_short(&mut entries, 258, 32);
    push_short(&mut entries, 259, 1);
    push_short(&mut entries, 262, 1);
    push_long(&mut entries, 273, pixels_off);
    push_short(&mut entries, 277, 1);
    push_long(&mut entries, 278, grid.height as u32);
    push_long(&mut entries, 279, pixels_len);
    push_short(&mut entries, 284, 1);
    push_short(&mut entries, 339, 3);
    entries.push((33550, 12, 3, scale_off.to_le_bytes()));
    entries.push((33922, 12, 6, tie_off.to_le_bytes()));
    entries.push((34735, 3, keys_count, keys_off.to_le_bytes()));
    if let (Some(raw), Some(off)) = (nodata_bytes.as_ref(), nodata_off) {
        entries.push((42113, 2, raw.len() as u32, off.to_le_bytes()));
    }
    entries.sort_by_key(|e| e.0);

    buf.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    for (tag, typ, count, inline) in entries {
        buf.extend_from_slice(&tag.to_le_bytes());
        buf.extend_from_slice(&typ.to_le_bytes());
        buf.extend_from_slice(&count.to_le_bytes());
        buf.extend_from_slice(&inline);
    }
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf
}

#[cfg(test)]
fn align2(buf: &mut Vec<u8>) -> u32 {
    if buf.len() % 2 == 1 {
        buf.push(0);
    }
    buf.len() as u32
}
