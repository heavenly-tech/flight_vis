#!/usr/bin/env bash
# Download Copernicus GLO-90 DSM 1° Cloud Optimized GeoTIFFs into $FLIGHT_DATA/dem.
#
# Each file is Float32, about 3 arc-seconds, from the public AWS bucket. The
# saved name is the south-west corner: S34W071.tif covers latitude [-34, -33)
# and longitude [-71, -70). Ocean tiles that 404 or 403 are skipped.
#
# Default bbox is central Chile, latitudes [-38, -30) and longitudes [-74, -68)
# (tiles S38..S31, W074..W069). Override with SOUTH/NORTH/WEST/EAST (integer
# degrees, south and west inclusive, north and east exclusive) or the flags below.
#
# Heights in these tiles are orthometric (EGM2008). The server converts WGS84
# ellipsoid fixes with the committed EGM96 0.25° grid at
# public/geoid/egm96-025deg.bin (N ≈ +27 m near Santiago). This script does not
# re-download that grid.
#
# Usage:
#   FLIGHT_DATA=./data server-rs/scripts/fetch_dem_tiles.sh
#   server-rs/scripts/fetch_dem_tiles.sh --south -34 --north -33 --west -71 --east -70
#   server-rs/scripts/fetch_dem_tiles.sh --dry-run
set -euo pipefail

SOUTH="${SOUTH:--38}"
NORTH="${NORTH:--30}"
WEST="${WEST:--74}"
EAST="${EAST:--68}"
DRY_RUN=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --south) SOUTH="$2"; shift 2 ;;
    --north) NORTH="$2"; shift 2 ;;
    --west) WEST="$2"; shift 2 ;;
    --east) EAST="$2"; shift 2 ;;
    --dry-run) DRY_RUN=1; shift ;;
    -h|--help)
      sed -n '2,20p' "$0"
      exit 0
      ;;
    *)
      echo "unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

DATA_DIR="${FLIGHT_DATA:-./data}"
DEM_DIR="${DATA_DIR}/dem"
BASE="https://copernicus-dem-90m.s3.amazonaws.com"
MIN_BYTES=65536

if [[ "$DRY_RUN" -eq 0 ]]; then
  mkdir -p "${DEM_DIR}"
fi

tile_name() {
  local lat_sw="$1" lon_sw="$2"
  local lat_hemi lat_n lon_hemi lon_n
  if (( lat_sw >= 0 )); then lat_hemi="N"; lat_n="$lat_sw"; else lat_hemi="S"; lat_n=$(( -lat_sw )); fi
  if (( lon_sw >= 0 )); then lon_hemi="E"; lon_n="$lon_sw"; else lon_hemi="W"; lon_n=$(( -lon_sw )); fi
  printf '%s%02d%s%03d' "$lat_hemi" "$lat_n" "$lon_hemi" "$lon_n"
}

copernicus_url() {
  local lat_sw="$1" lon_sw="$2"
  local lat_hemi lat_n lon_hemi lon_n product
  if (( lat_sw >= 0 )); then lat_hemi="N"; lat_n="$lat_sw"; else lat_hemi="S"; lat_n=$(( -lat_sw )); fi
  if (( lon_sw >= 0 )); then lon_hemi="E"; lon_n="$lon_sw"; else lon_hemi="W"; lon_n=$(( -lon_sw )); fi
  printf -v product 'Copernicus_DSM_COG_30_%s%02d_00_%s%03d_00_DEM' \
    "$lat_hemi" "$lat_n" "$lon_hemi" "$lon_n"
  printf '%s/%s/%s.tif' "$BASE" "$product" "$product"
}

tiff_ok() {
  local file="$1" size sig
  [[ -f "$file" ]] || return 1
  size=$(wc -c < "$file" | tr -d ' ')
  if (( size < MIN_BYTES )); then
    echo "reject ${file}: ${size} bytes is below ${MIN_BYTES}" >&2
    return 1
  fi
  sig=$(od -An -t x1 -N 4 "$file" | tr -d ' \n')
  case "$sig" in
    49492a00|4d4d002a|49492b00|4d4d002b) return 0 ;;
    *)
      echo "reject ${file}: not a GeoTIFF (magic ${sig})" >&2
      return 1
      ;;
  esac
}

kept=0
downloaded=0
skipped=0
lat=$SOUTH
while (( lat < NORTH )); do
  lon=$WEST
  while (( lon < EAST )); do
    name=$(tile_name "$lat" "$lon")
    url=$(copernicus_url "$lat" "$lon")
    dest="${DEM_DIR}/${name}.tif"
    if [[ "$DRY_RUN" -eq 1 ]]; then
      printf '%s %s\n' "$name" "$url"
      lon=$(( lon + 1 ))
      continue
    fi
    if [[ -f "$dest" ]] && tiff_ok "$dest"; then
      echo "keep ${name}"
      kept=$(( kept + 1 ))
      lon=$(( lon + 1 ))
      continue
    fi
    tmp=$(mktemp "${DEM_DIR}/.${name}.XXXXXX.tif")
    code=$(curl -sS --retry 2 --retry-all-errors -o "$tmp" -w '%{http_code}' "$url" || true)
    if [[ "$code" == "404" || "$code" == "403" ]]; then
      rm -f "$tmp"
      echo "skip ${name} (HTTP ${code})"
      skipped=$(( skipped + 1 ))
      lon=$(( lon + 1 ))
      continue
    fi
    if [[ "$code" != "200" ]]; then
      rm -f "$tmp"
      echo "error: ${name} HTTP ${code}" >&2
      exit 1
    fi
    if ! tiff_ok "$tmp"; then
      rm -f "$tmp"
      echo "error: ${name} failed GeoTIFF checks" >&2
      exit 1
    fi
    sum=$(sha256sum "$tmp" | awk '{print $1}')
    mv -f "$tmp" "$dest"
    printf '%s  %s\n' "$sum" "${name}.tif" > "${dest}.sha256"
    echo "saved ${name} (${sum})"
    downloaded=$(( downloaded + 1 ))
    lon=$(( lon + 1 ))
  done
  lat=$(( lat + 1 ))
done

if [[ "$DRY_RUN" -eq 0 ]]; then
  echo "dem: kept=${kept} downloaded=${downloaded} skipped=${skipped} dir=${DEM_DIR}"
fi
