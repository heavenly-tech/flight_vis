#!/bin/sh
# Create shared Woodpecker cache dirs on flight_vis-ci-cache (/cache).
set -eu

cargo_env=$(sh "$(dirname "$0")/ci-cargo-env.sh") || exit $?
eval "$cargo_env"

case "$CARGO_HOME" in
/cache/cargo-*) ;;
*)
	echo "ci-init-cache: refuse (unexpected CARGO_HOME=${CARGO_HOME})" >&2
	exit 1
	;;
esac

case "$CARGO_TARGET_DIR" in
/cache/target-*-*) ;;
*)
	echo "ci-init-cache: refuse (unexpected CARGO_TARGET_DIR=${CARGO_TARGET_DIR})" >&2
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

ensure_dir "$CARGO_HOME"
ensure_dir "$CARGO_HOME/registry"
ensure_dir "$CARGO_HOME/git"
ensure_dir "$CARGO_TARGET_DIR"
ensure_dir /cache/npm
ensure_dir /cache/apt/archives
ensure_dir /cache/apt/lists
ensure_dir /cache/artifacts

event="${CI_PIPELINE_EVENT:-unknown}"
ensure_dir "/cache/tools-${event}"
