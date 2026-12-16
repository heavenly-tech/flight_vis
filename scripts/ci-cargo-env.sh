#!/bin/sh
# Print export statements for CARGO_HOME / CARGO_TARGET_DIR (arch + PR vs main split).
# Optional suffix (e.g. release-build) nests under the arch/event target dir so parallel
# cargo invocations do not share one target tree.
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

if [ -n "$suffix" ]; then
	printf 'export CARGO_TARGET_DIR=/cache/target-%s-%s/%s\n' "$arch_tag" "$slug" "$suffix"
else
	printf 'export CARGO_TARGET_DIR=/cache/target-%s-%s\n' "$arch_tag" "$slug"
fi
printf 'export CARGO_HOME=/cache/cargo-%s\n' "$slug"
printf 'export CARGO_INCREMENTAL=%s\n' "${CARGO_INCREMENTAL:-0}"
