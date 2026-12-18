#!/bin/sh
# Print export statements for CARGO_HOME / CARGO_TARGET_DIR (arch + PR vs main split).
#
# CARGO_HOME is shared per event slug (read-mostly crates.io/git cache).
# CARGO_TARGET_DIR is per-pipeline so concurrent flight_vis workflows cannot
# clobber each other's test binaries (seen when two PR jobs shared target-*-pr).
# Optional suffix (e.g. release-build) nests under that per-pipeline target dir
# so rust nextest/clippy and release-build can run in parallel safely.
#
# Usage: cargo_env=$(sh scripts/ci-cargo-env.sh [suffix]); eval "$cargo_env"
#        or set CI_CARGO_TARGET_SUFFIX and call with no args.
set -eu

arch=$(uname -m)
case "$arch" in
x86_64 | amd64) arch_tag=x86_64 ;;
aarch64 | arm64) arch_tag=aarch64 ;;
*) arch_tag="$arch" ;;
esac

slug="$(sh "$(dirname "$0")/ci-cache-event-slug.sh")"
suffix="${1:-${CI_CARGO_TARGET_SUFFIX:-}}"

# Prefer pipeline number (stable, short). Fall back to pipeline id, then local.
pipeline_raw="${CI_PIPELINE_NUMBER:-${CI_PIPELINE_ID:-local}}"
# Path-safe: alphanumerics, dot, underscore, hyphen only.
pipeline=$(printf '%s' "$pipeline_raw" | tr -c 'A-Za-z0-9._-' '_')
# Avoid empty after sanitize.
[ -n "$pipeline" ] || pipeline=local

base="/cache/target-${arch_tag}-${slug}-p${pipeline}"

if [ -n "$suffix" ]; then
	# Keep suffix path-safe as well (release-build, etc.).
	suffix_safe=$(printf '%s' "$suffix" | tr -c 'A-Za-z0-9._-' '_')
	[ -n "$suffix_safe" ] || suffix_safe=suffix
	printf 'export CARGO_TARGET_DIR=%s/%s\n' "$base" "$suffix_safe"
else
	printf 'export CARGO_TARGET_DIR=%s\n' "$base"
fi
printf 'export CARGO_HOME=/cache/cargo-%s\n' "$slug"
printf 'export CARGO_INCREMENTAL=%s\n' "${CARGO_INCREMENTAL:-0}"
