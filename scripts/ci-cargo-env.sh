#!/bin/sh
# Print export statements for CARGO_HOME / CARGO_TARGET_DIR (arch + PR vs main split).
# Usage: cargo_env=$(sh scripts/ci-cargo-env.sh) && eval "$cargo_env"
set -eu

arch=$(uname -m)
case "$arch" in
x86_64 | amd64) arch_tag=x86_64 ;;
aarch64 | arm64) arch_tag=aarch64 ;;
*) arch_tag="$arch" ;;
esac

slug="$(sh "$(dirname "$0")/ci-cache-event-slug.sh")"

printf 'export CARGO_TARGET_DIR=/cache/target-%s-%s\n' "$arch_tag" "$slug"
printf 'export CARGO_HOME=/cache/cargo-%s\n' "$slug"
printf 'export CARGO_INCREMENTAL=%s\n' "${CARGO_INCREMENTAL:-0}"