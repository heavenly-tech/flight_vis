#!/usr/bin/env bash
# Download Copernicus GLO-90 DSM 1° Cloud Optimized GeoTIFFs into $FLIGHT_DATA/dem.
#
# Each file is Float32, about 3 arc-seconds, from the public AWS bucket. The
# saved name is the south-west corner: S34W071.tif covers latitude [-34, -33)
# and longitude [-71, -70). Ocean tiles that 404 or 403 are skipped.
#
# With no bounds, the script reads server-rs/scripts/dem_tiles_chile.txt:
# the 1° cells that intersect mainland Chile (S18–S56), including the coast
# and the southern fjords, and omitting Easter Island and Juan Fernández.
# That list is not a bounding box, so cells that are only Argentina are left out.
#
# Override with --bbox SOUTH,NORTH,WEST,EAST (integer degrees; south and west
# inclusive, north and east exclusive) or with --south/--north/--west/--east.
#
# Heights in these tiles are orthometric (EGM2008). The server converts WGS84
# ellipsoid fixes with the committed EGM96 0.25° grid at
# public/geoid/egm96-025deg.bin (N ≈ +27 m near Santiago). This script does not
# re-download that grid.
#
# Usage:
#   FLIGHT_DATA=./data server-rs/scripts/fetch_dem_tiles.sh
#   server-rs/scripts/fetch_dem_tiles.sh --bbox -34,-33,-71,-70
#   server-rs/scripts/fetch_dem_tiles.sh --dry-run
set -euo pipefail

SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd)
LIST_FILE="${SCRIPT_DIR}/dem_tiles_chile.txt"
SOUTH=""
NORTH=""
WEST=""
EAST=""
USE_BBOX=0
DRY_RUN=0

usage() {
  sed -n '2,22p' "$0"
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --bbox)
      IFS=',' read -r SOUTH NORTH WEST EAST <<< "$2"
      USE_BBOX=1
      shift 2
      ;;
    --south) SOUTH="$2"; USE_BBOX=1; shift 2 ;;
    --north) NORTH="$2"; USE_BBOX=1; shift 2 ;;
    --west) WEST="$2"; USE_BBOX=1; shift 2 ;;
    --east) EAST="$2"; USE_BBOX=1; shift 2 ;;
    --dry-run) DRY_RUN=1; shift ;;
    -h|--help)
      usage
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

is_int() {
  [[ "$1" =~ ^-?[0-9]+$ ]]
}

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

parse_tile() {
  local name="$1"
  [[ "$name" =~ ^[NS][0-9]{2}[EW][0-9]{3}$ ]] || return 1
  local lat_n=$((10#${name:1:2})) lon_n=$((10#${name:4:3}))
  if [[ "${name:0:1}" == "S" ]]; then TILE_LAT=$(( -lat_n )); else TILE_LAT=$lat_n; fi
  if [[ "${name:3:1}" == "W" ]]; then TILE_LON=$(( -lon_n )); else TILE_LON=$lon_n; fi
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

disk_bytes() {
  if [[ ! -d "$DEM_DIR" ]]; then
    echo 0
    return
  fi
  find "$DEM_DIR" -maxdepth 1 -type f \( -name '*.tif' -o -name '*.tiff' \) -printf '%s\n' \
    | awk '{s+=$1} END {print s+0}'
}

tiles=()
if [[ "$USE_BBOX" -eq 1 ]]; then
  for v in "$SOUTH" "$NORTH" "$WEST" "$EAST"; do
    if ! is_int "$v"; then
      echo "error: --bbox needs four integer degrees SOUTH,NORTH,WEST,EAST" >&2
      exit 2
    fi
  done
  if (( SOUTH >= NORTH || WEST >= EAST )); then
    echo "error: bbox is empty (south < north and west < east)" >&2
    exit 2
  fi
  lat=$SOUTH
  while (( lat < NORTH )); do
    lon=$WEST
    while (( lon < EAST )); do
      tiles+=("$(tile_name "$lat" "$lon")")
      lon=$(( lon + 1 ))
    done
    lat=$(( lat + 1 ))
  done
else
  if [[ ! -f "$LIST_FILE" ]]; then
    echo "error: tile list not found: ${LIST_FILE}" >&2
    exit 1
  fi
  while IFS= read -r line || [[ -n "$line" ]]; do
    line="${line%%#*}"
    line="${line//[[:space:]]/}"
    [[ -z "$line" ]] && continue
    tiles+=("$line")
  done < "$LIST_FILE"
fi

if [[ "$DRY_RUN" -eq 0 ]]; then
  mkdir -p "${DEM_DIR}"
fi

kept=0
downloaded=0
skipped=0
for name in "${tiles[@]}"; do
  if ! parse_tile "$name"; then
    echo "error: bad tile name ${name}" >&2
    exit 1
  fi
  url=$(copernicus_url "$TILE_LAT" "$TILE_LON")
  dest="${DEM_DIR}/${name}.tif"
  if [[ "$DRY_RUN" -eq 1 ]]; then
    printf '%s %s\n' "$name" "$url"
    continue
  fi
  if [[ -f "$dest" ]] && tiff_ok "$dest"; then
    echo "keep ${name}"
    kept=$(( kept + 1 ))
    continue
  fi
  tmp=$(mktemp "${DEM_DIR}/.${name}.XXXXXX.tif")
  code=$(curl -sS --retry 2 --retry-all-errors -o "$tmp" -w '%{http_code}' "$url" || true)
  if [[ "$code" == "404" || "$code" == "403" ]]; then
    rm -f "$tmp"
    echo "skip ${name} (HTTP ${code})"
    skipped=$(( skipped + 1 ))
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
done

bytes=$(disk_bytes)
mib=$(awk -v b="$bytes" 'BEGIN {printf "%.1f", b/1048576}')
echo "dem: list=${#tiles[@]} present=${kept} downloaded=${downloaded} skipped=${skipped} bytes=${bytes} (${mib} MiB) dir=${DEM_DIR}"
