#!/bin/sh
# Create shared Woodpecker cache dirs on flight_vis-ci-cache (/cache). Safe under concurrency: 1.
set -eu

arch="$(uname -m)"
target_default="/cache/target-${arch}"

case "${CARGO_HOME:-/cache/cargo}" in
/cache/cargo) ;;
*)
	echo "ci-init-cache: refuse (unexpected CARGO_HOME=${CARGO_HOME:-<unset>})" >&2
	exit 1
	;;
esac

case "${CARGO_TARGET_DIR:-$target_default}" in
/cache/target-*) ;;
*)
	echo "ci-init-cache: refuse (unexpected CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-<unset>})" >&2
	exit 1
	;;
esac

ensure_dir() {
	path="$1"
	if [ -d "$path" ]; then
		return 0
	fi
	if mkdir -p "$path" 2>/dev/null; then
		return 0
	fi
	if [ -d "$path" ]; then
		return 0
	fi
	echo "ci-init-cache: cannot create ${path}" >&2
	exit 1
}

ensure_dir /cache/cargo
ensure_dir /cache/cargo/registry
ensure_dir /cache/cargo/git
ensure_dir "${CARGO_TARGET_DIR:-$target_default}"
ensure_dir /cache/npm
ensure_dir /cache/apt/archives
ensure_dir /cache/apt/lists

event="${CI_PIPELINE_EVENT:-unknown}"
ensure_dir "/cache/tools-${event}"