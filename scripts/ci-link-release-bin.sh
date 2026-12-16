#!/bin/sh
# Expose CARGO_TARGET_DIR/release/flight_vis at server-rs/target/release/flight_vis for scripts that expect it.
set -eu
# Honor CI_CARGO_TARGET_SUFFIX (release-build step) so the link matches the parallel release target.
cargo_env=$(sh "$(dirname "$0")/ci-cargo-env.sh") || exit $?
eval "$cargo_env"
target="${CARGO_TARGET_DIR}"
src="${target}/release/flight_vis"
dest_dir="server-rs/target/release"
dest="${dest_dir}/flight_vis"

if [ ! -f "$src" ]; then
	echo "ci-link-release-bin: missing release binary ${src}" >&2
	exit 1
fi

mkdir -p "$dest_dir"
rm -f "$dest"
ln -sf "$(cd "$(dirname "$src")" && pwd)/$(basename "$src")" "$dest"
chmod +x "$dest"
ls -la "$dest"
