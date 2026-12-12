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

parsed=$(ci_parse_cache_max_gb "3.5") || fail "parse 3.5 failed"
[ "$parsed" = "3.5" ] || fail "parse 3.5 => $parsed"

for bad in '' '3,5' garbage '-1' '..1' '1.2.3'; do
	if parsed=$(ci_parse_cache_max_gb "$bad" 2>/dev/null); then
		fail "parse must reject invalid ${bad} (got ${parsed})"
	fi
done

bytes=$(ci_cache_max_bytes_from_gb "$(ci_parse_cache_max_gb "3.5")")
[ "$bytes" = "3758096384" ] || fail "3.5 GiB bytes => $bytes"

tmp=$(mktemp -d)
printf x >"$tmp/f"
bytes=$(ci_du_disk_bytes "$tmp") || fail "ci_du_disk_bytes failed"
[ "$bytes" -ge 1 ] 2>/dev/null || fail "ci_du_disk_bytes unexpected: $bytes"
rm -rf "$tmp"

trim_sh="$root/scripts/ci-trim-cache.sh"
grep -q 'cargo_workspace_dir' "$trim_sh" || fail "ci-trim-cache.sh must set cargo_workspace_dir from repo manifest"
grep -q 'cargo sweep --installed "\$cargo_workspace_dir"' "$trim_sh" ||
	fail "cargo sweep --installed must use cargo_workspace_dir (server-rs)"
grep -q 'cargo sweep --maxsize.*"\$cargo_workspace_dir"' "$trim_sh" ||
	fail "cargo sweep --maxsize must use cargo_workspace_dir (server-rs)"
grep -q 'cargo metadata --manifest-path "\$manifest_path"' "$trim_sh" ||
	fail "cargo metadata must use absolute manifest_path under CI_WORKSPACE"

echo "ci-cache-max-bytes: awk GiB conversion, fail-closed parse, du disk bytes, and trim paths ok"