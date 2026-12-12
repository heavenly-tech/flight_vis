#!/bin/sh
# Log shared CI cache sizes. No pruning.
set -eu

event="${CI_PIPELINE_EVENT:-unknown}"
tools="${CI_TOOLS_ROOT:-/cache/tools-${event}}"
cargo_env=$(sh "$(dirname "$0")/ci-cargo-env.sh") || exit $?
eval "$cargo_env"
target="$CARGO_TARGET_DIR"
cargo_home="$CARGO_HOME"

echo "ci-cache-sizes (du -sh; cap checks use du -s --block-size=1 on /cache):"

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
log_one registry "${cargo_home}/registry"
log_one git "${cargo_home}/git"
log_one npm /cache/npm
log_one tools "$tools"
if [ -d /cache ]; then
	log_one total /cache
fi
