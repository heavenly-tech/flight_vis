#!/bin/sh
# Ensure cached artifacts exist for kiosk; optional full (release+dist) or release-only.
set -eu

mode="${CI_ENSURE_KIOSK_ARTIFACTS:-full}"
export CI_ARTIFACTS_REQUIRE_DIST=0
if [ "$mode" = "full" ]; then
	export CI_ARTIFACTS_REQUIRE_DIST=1
fi

if sh "$(dirname "$0")/ci-artifacts-ready.sh"; then
	dest="$(sh "$(dirname "$0")/ci-artifact-dir.sh")"
	echo "ci-ensure-kiosk-artifacts: cache hit ${dest} (mode=${mode})"
	exit 0
fi

echo "ci-ensure-kiosk-artifacts: FALLBACK — artifacts missing on this agent; mode=${mode}" >&2

cargo_env=$(sh "$(dirname "$0")/ci-cargo-env.sh") || exit $?
eval "$cargo_env"
sh "$(dirname "$0")/ci-init-cache.sh"
sh "$(dirname "$0")/ci-apt-install.sh" rust
cargo build --release --manifest-path server-rs/Cargo.toml

if [ "$mode" = "full" ]; then
	export npm_config_cache="${npm_config_cache:-/cache/npm}"
	. "$(dirname "$0")/ci-ensure-node22.sh"
	npm ci
	npm run build
	export CI_PUBLISH_DIST=1
else
	export CI_PUBLISH_DIST=0
fi

sh "$(dirname "$0")/ci-artifacts-publish-atomic.sh"
echo "ci-ensure-kiosk-artifacts: FALLBACK complete (mode=${mode})"
