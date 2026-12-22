#!/bin/sh
# Prints "build" or "skip" for docker_image_should_build (used by tests).
set -eu
. "$(dirname "$0")/ci-docker-build-inputs.sh"
if docker_image_should_build; then
	echo build
else
	echo skip
fi
