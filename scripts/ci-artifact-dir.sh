#!/bin/sh
# Print /cache/artifacts/<sha>-<arch> (arch matches ci-cargo-env TARGET suffix).
set -eu

sha="${CI_COMMIT_SHA:-}"
if [ -z "$sha" ]; then
	echo "ci-artifact-dir: CI_COMMIT_SHA unset" >&2
	exit 1
fi

cargo_env=$(sh "$(dirname "$0")/ci-cargo-env.sh") || exit $?
eval "$cargo_env"
case "$CARGO_TARGET_DIR" in
/cache/target-x86_64-*) suffix=x86_64 ;;
/cache/target-aarch64-*) suffix=aarch64 ;;
*) suffix=$(uname -m) ;;
esac

echo "/cache/artifacts/${sha}-${suffix}"
