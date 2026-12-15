#!/bin/sh
# Exit 0 when release binary exists and (optionally) dist/ is present with valid checksums.
set -eu

require_dist="${CI_ARTIFACTS_REQUIRE_DIST:-1}"
dest="$(sh "$(dirname "$0")/ci-artifact-dir.sh")"

if [ ! -f "$dest/release/flight_vis" ] || [ ! -x "$dest/release/flight_vis" ]; then
	exit 1
fi
if [ "$require_dist" = "1" ] && [ ! -d "$dest/dist" ]; then
	exit 1
fi
if [ -f "$dest/SHA256SUMS" ]; then
	sh "$(dirname "$0")/ci-artifacts-checksums.sh" verify "$dest"
fi
exit 0
