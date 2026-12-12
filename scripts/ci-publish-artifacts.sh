#!/bin/sh
# Stage release binary and dist/ for kiosk workflows on the shared cache volume.
set -eu
exec sh "$(dirname "$0")/ci-artifacts-publish-atomic.sh"
