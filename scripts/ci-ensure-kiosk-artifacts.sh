#!/bin/sh
# Ensure /cache/artifacts/<sha>-<arch>/ exists; build from cargo cache if ci ran on another agent.
set -eu

if sh "$(dirname "$0")/ci-artifacts-ready.sh"; then
	dest="$(sh "$(dirname "$0")/ci-artifact-dir.sh")"
	echo "ci-ensure-kiosk-artifacts: cache hit ${dest}"
	exit 0
fi

echo "ci-ensure-kiosk-artifacts: FALLBACK — artifacts missing on this agent; building release + dist from flight_vis-ci-cache" >&2

. "$(dirname "$0")/ci-cargo-env.sh"
export CARGO_PROFILE_DEV_DEBUG="${CARGO_PROFILE_DEV_DEBUG:-line-tables-only}"
export CARGO_PROFILE_TEST_DEBUG="${CARGO_PROFILE_TEST_DEBUG:-line-tables-only}"
sh "$(dirname "$0")/ci-init-cache.sh"
sh "$(dirname "$0")/ci-apt-install.sh" rust

cargo build --release --manifest-path server-rs/Cargo.toml

export npm_config_cache="${npm_config_cache:-/cache/npm}"
. "$(dirname "$0")/ci-ensure-node22.sh"
npm ci
npm run build

sh "$(dirname "$0")/ci-artifacts-publish-atomic.sh"
echo "ci-ensure-kiosk-artifacts: FALLBACK complete"