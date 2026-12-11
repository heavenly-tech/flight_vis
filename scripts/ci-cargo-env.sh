#!/bin/sh
# Source from CI Rust steps: CARGO_HOME, CARGO_TARGET_DIR (arch-specific), CARGO_INCREMENTAL.
set -eu

arch=$(uname -m)
case "$arch" in
x86_64 | amd64) export CARGO_TARGET_DIR=/cache/target-x86_64 ;;
aarch64 | arm64) export CARGO_TARGET_DIR=/cache/target-aarch64 ;;
*) export CARGO_TARGET_DIR="/cache/target-${arch}" ;;
esac

export CARGO_HOME="${CARGO_HOME:-/cache/cargo}"
export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"