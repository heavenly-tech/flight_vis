#!/bin/sh
# docker-image step always runs: builds when inputs changed, otherwise logs skip and exits 0.
set -eu
. "$(dirname "$0")/ci-docker-build-inputs.sh"

should_build() {
	event="${CI_PIPELINE_EVENT:-}"

	if [ "$event" = "manual" ]; then
		return 0
	fi
	if [ "$event" = "push" ] && [ "${CI_COMMIT_BRANCH:-}" = "main" ]; then
		return 0
	fi

	files="${CI_PIPELINE_FILES:-}"
	if [ -z "$files" ]; then
		echo "ci-docker-image: CI_PIPELINE_FILES empty or unset; building to be safe" >&2
		return 0
	fi

	if docker_inputs_changed "$files"; then
		return 0
	fi
	return 1
}

if ! should_build; then
	echo "ci-docker-image: skipped (no docker build inputs in CI_PIPELINE_FILES)"
	exit 0
fi

docker build -t flight_vis:ci .
docker run --rm flight_vis:ci /app/flight_vis check-i18n