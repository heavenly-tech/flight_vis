#!/bin/sh
# Policy lint: cache cap GiB→bytes must not overflow awk integer (use %.0f + -v g=).
set -eu

root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
. "$root/scripts/ci-cache-gb-bytes.sh"

fail() {
	echo "check-ci-cache-max-bytes: $*" >&2
	exit 1
}

bytes_with_awk() {
	gb=$1
	shift
	"$@" -v g="$gb" 'BEGIN { printf "%.0f", g * 1024 * 1024 * 1024 }'
}

test_bytes() {
	label=$1
	gb=$2
	want=$3
	shift 3
	got=$(bytes_with_awk "$gb" "$@")
	[ "$got" = "$want" ] || fail "$label ($*): ${gb} GiB => got $got want $want"
}

command -v awk >/dev/null 2>&1 || fail "missing awk on PATH"
test_bytes "3.5 GiB (mawk)" 3.5 3758096384 awk
test_bytes "6 GiB (mawk)" 6 6442450944 awk

if command -v busybox >/dev/null 2>&1 && busybox awk 'BEGIN { exit 0 }' 2>/dev/null; then
	test_bytes "3.5 GiB (busybox)" 3.5 3758096384 busybox awk
	test_bytes "6 GiB (busybox)" 6 6442450944 busybox awk
fi

norm=$(ci_normalize_cache_max_gb "3.5")
[ "$norm" = "3.5" ] || fail "normalize 3.5 => $norm"

for bad in '' '3,5' garbage '-1' '..1' '1.2.3'; do
	norm=$(ci_normalize_cache_max_gb "$bad" 2>/dev/null || true)
	[ "$norm" = "3.5" ] || fail "normalize invalid ${bad} => $norm"
done

bytes=$(ci_cache_max_bytes_from_gb "$(ci_normalize_cache_max_gb)")
[ "$bytes" = "3758096384" ] || fail "default bytes => $bytes"

echo "ci-cache-max-bytes: awk GiB conversion and FLIGHT_VIS_CACHE_MAX_GB fallback ok"