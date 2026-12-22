#!/bin/sh
# Restore release binary and optionally dist/ from /cache/artifacts/<sha>-<arch>/.
set -eu

restore_dist="${FV_CI_RESTORE_DIST:-1}"
src="$(sh "$(dirname "$0")/ci-artifact-dir.sh")"

if [ ! -f "$src/release/flight_vis" ]; then
	echo "ci-restore-artifacts: missing ${src}/release/flight_vis" >&2
	exit 1
fi
if [ "$restore_dist" = "1" ] && [ ! -d "$src/dist" ]; then
	echo "ci-restore-artifacts: missing ${src}/dist" >&2
	exit 1
fi

if [ -f "$src/SHA256SUMS" ]; then
	sh "$(dirname "$0")/ci-artifacts-checksums.sh" verify "$src"
fi

mkdir -p server-rs/target/release
cp -f "$src/release/flight_vis" server-rs/target/release/flight_vis
chmod +x server-rs/target/release/flight_vis

if [ "$restore_dist" = "1" ]; then
	rm -rf dist
	cp -a "$src/dist" dist
fi

echo "ci-restore-artifacts: restored from ${src} (dist=${restore_dist})"
