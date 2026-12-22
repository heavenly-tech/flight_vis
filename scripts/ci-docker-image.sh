#!/bin/sh
# docker-image step always runs: builds when inputs changed, otherwise logs skip and exits 0.
set -eu
. "$(dirname "$0")/ci-docker-build-inputs.sh"

if ! docker_image_should_build; then
	echo "ci-docker-image: skipped (no docker build inputs in CI_PIPELINE_FILES)"
	exit 0
fi

echo "ci-docker-image: building (CI_PIPELINE_FILES matched docker inputs, or build-by-default rule applied)"
docker build -t flight_vis:ci .
docker run --rm flight_vis:ci /app/flight_vis check-i18n
