#!/bin/sh
# Map CI_PIPELINE_EVENT to cache dir suffix (PR isolated from push/manual).
set -eu

case "${CI_PIPELINE_EVENT:-unknown}" in
pull_request) echo "pr" ;;
push | manual) echo "main" ;;
*) echo "${CI_PIPELINE_EVENT:-unknown}" ;;
esac
