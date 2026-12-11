#!/bin/sh
# Validate FLIGHT_VIS_CACHE_MAX_GB and convert GiB → bytes (no interpolation into awk source).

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

# Print valid GiB cap on stdout; exit 1 if unset, empty, or invalid (fail closed — no default).
ci_parse_cache_max_gb() {
	raw="${1-}"
	if ci_cache_max_gb_invalid "$raw"; then
		return 1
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

# Disk bytes (1-byte blocks) for cap checks; matches host ci-clean. Falls back to du -sk×1024.
ci_du_disk_bytes() {
	path="$1"
	if bytes=$(du -s --block-size=1 "$path" 2>/dev/null | awk '{print $1}'); then
		[ -n "$bytes" ] || return 1
		printf '%s' "$bytes"
		return 0
	fi
	if kib=$(du -sk "$path" 2>/dev/null | awk '{print $1}'); then
		[ -n "$kib" ] || return 1
		echo "$((kib * 1024))"
		return 0
	fi
	return 1
}