#!/bin/sh
# Atomically publish release binary and optionally dist/ into /cache/artifacts/<sha>-<arch>/.
# Writers are serialized by Woodpecker concurrency.group; publish uses staging dir + rename.
set -eu

publish_dist="${CI_PUBLISH_DIST:-1}"
dest="$(sh "$(dirname "$0")/ci-artifact-dir.sh")"

bin="server-rs/target/release/flight_vis"
if [ ! -f "$bin" ]; then
	sh "$(dirname "$0")/ci-link-release-bin.sh"
	bin="server-rs/target/release/flight_vis"
fi
if [ ! -f "$bin" ]; then
	echo "ci-artifacts-publish-atomic: missing release binary" >&2
	exit 1
fi
if [ "$publish_dist" = "1" ] && [ ! -d dist ]; then
	echo "ci-artifacts-publish-atomic: missing dist/" >&2
	exit 1
fi

export CI_ARTIFACTS_REQUIRE_DIST="$publish_dist"
if sh "$(dirname "$0")/ci-artifacts-ready.sh"; then
	echo "ci-artifacts-publish-atomic: ${dest} already populated; skip publish"
	exit 0
fi

staging="${dest}.staging.$$"
rm -rf "$staging"
mkdir -p "$staging/release"
cp -f "$bin" "$staging/release/flight_vis"
chmod +x "$staging/release/flight_vis"
if [ "$publish_dist" = "1" ]; then
	mkdir -p "$staging/dist"
	cp -a dist/. "$staging/dist/"
fi

sh "$(dirname "$0")/ci-artifacts-checksums.sh" write "$staging"

rm -rf "$dest"
mv "$staging" "$dest"
echo "ci-artifacts-publish-atomic: published ${dest} (dist=${publish_dist}; $(du -sh "$dest" 2>/dev/null | awk '{print $1}'))"
