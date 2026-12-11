#!/bin/sh
# Validate FLIGHT_VIS_CACHE_MAX_GB and convert GiB → bytes (no interpolation into awk source).
CI_CACHE_MAX_GB_DEFAULT=3.5

ci_cache_max_gb_invalid() {
	raw="$1"
	case "$raw" in
	'') return 0 ;;
	esac
	case "$raw" in
	*,*) return 0 ;;
	esac
	case "$raw" in
	-*) return 0 ;;
	esac
	case "$raw" in
	*.*.*) return 0 ;;
	esac
	case "$raw" in
	*[!0-9.]* | . | *.) return 0 ;;
	esac
	return 1
}

ci_normalize_cache_max_gb() {
	raw="${1:-${FLIGHT_VIS_CACHE_MAX_GB:-$CI_CACHE_MAX_GB_DEFAULT}}"
	if ci_cache_max_gb_invalid "$raw"; then
		echo "ci-cache-max-gb: warning: invalid FLIGHT_VIS_CACHE_MAX_GB=${raw}; using ${CI_CACHE_MAX_GB_DEFAULT}" >&2
		raw="$CI_CACHE_MAX_GB_DEFAULT"
	fi
	printf '%s' "$raw"
}

ci_cache_max_bytes_from_gb() {
	g="$1"
	awk -v g="$g" 'BEGIN { printf "%.0f", g * 1024 * 1024 * 1024 }'
}

ci_cache_sweep_max_gib_from_gb() {
	g="$1"
	awk -v g="$g" 'BEGIN { printf "%.1f", g * 5 / 8 }'
}