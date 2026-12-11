#!/bin/sh
# Restore release binary and dist/ from /cache/artifacts/<sha>-<arch> (after ci workflow).
set -eu

src="$(sh "$(dirname "$0")/ci-artifact-dir.sh")"
if [ ! -f "$src/release/flight_vis" ] || [ ! -d "$src/dist" ]; then
	echo "ci-restore-artifacts: missing ${src} (ci workflow must publish first)" >&2
	exit 1
fi

mkdir -p server-rs/target/release
cp -f "$src/release/flight_vis" server-rs/target/release/flight_vis
chmod +x server-rs/target/release/flight_vis
rm -rf dist
cp -a "$src/dist" dist
export FV_CI_SKIP_NPM_BUILD=1
echo "ci-restore-artifacts: restored from ${src}"