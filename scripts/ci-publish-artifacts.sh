#!/bin/sh
# Stage release binary and dist/ for kiosk workflows on the shared cache volume.
set -eu

dest="$(sh "$(dirname "$0")/ci-artifact-dir.sh")"
mkdir -p "$dest/release" "$dest/dist"

bin="server-rs/target/release/flight_vis"
if [ ! -f "$bin" ]; then
	sh "$(dirname "$0")/ci-link-release-bin.sh"
	bin="server-rs/target/release/flight_vis"
fi
if [ ! -f "$bin" ]; then
	echo "ci-publish-artifacts: missing release binary" >&2
	exit 1
fi
if [ ! -d dist ]; then
	echo "ci-publish-artifacts: missing dist/ (frontend step must run first)" >&2
	exit 1
fi

cp -f "$bin" "$dest/release/flight_vis"
chmod +x "$dest/release/flight_vis"
rm -rf "$dest/dist"
cp -a dist "$dest/dist"
echo "ci-publish-artifacts: wrote ${dest} ($(du -sh "$dest" 2>/dev/null | awk '{print $1}'))"