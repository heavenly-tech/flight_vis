#!/bin/sh
# Source from CI Rust steps: CARGO_HOME, CARGO_TARGET_DIR (arch + event), CARGO_INCREMENTAL.
set -eu

arch=$(uname -m)
case "$arch" in
x86_64 | amd64) arch_tag=x86_64 ;;
aarch64 | arm64) arch_tag=aarch64 ;;
*) arch_tag="$arch" ;;
esac

slug="$(sh "$(dirname "$0")/ci-cache-event-slug.sh")"
export CARGO_TARGET_DIR="/cache/target-${arch_tag}-${slug}"
export CARGO_HOME="/cache/cargo-${slug}"
export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"