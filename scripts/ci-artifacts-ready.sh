#!/bin/sh
# Exit 0 when /cache/artifacts/<sha>-<arch> has release binary and dist/.
set -eu

dest="$(sh "$(dirname "$0")/ci-artifact-dir.sh")"
if [ -f "$dest/release/flight_vis" ] && [ -x "$dest/release/flight_vis" ] && [ -d "$dest/dist" ]; then
	exit 0
fi
exit 1