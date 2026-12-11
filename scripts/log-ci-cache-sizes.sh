#!/bin/sh
# Log shared CI cache sizes. No pruning.
set -eu

event="${CI_PIPELINE_EVENT:-unknown}"
tools="${CI_TOOLS_ROOT:-/cache/tools-${event}}"
arch="$(uname -m)"
target="${CARGO_TARGET_DIR:-/cache/target-${arch}}"

echo "ci-cache-sizes (du -sh; du -sb is apparent on-disk bytes):"

log_one() {
	label="$1"
	path="$2"
	if [ ! -e "$path" ]; then
		echo "  ${label}: (missing) ${path}"
		return 0
	fi
	human=$(du -sh "$path" 2>/dev/null | awk '{print $1}')
	echo "  ${label}: ${human}  ${path}"
}

log_one target "$target"
if [ -n "${CARGO_HOME:-}" ]; then
	log_one registry "${CARGO_HOME}/registry"
	log_one git "${CARGO_HOME}/git"
else
	log_one registry /cache/cargo/registry
	log_one git /cache/cargo/git
fi
log_one npm /cache/npm
log_one tools "$tools"
if [ -d /cache ]; then
	log_one total /cache
fi