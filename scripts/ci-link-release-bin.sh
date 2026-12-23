#!/bin/sh
set -eu
cargo_env=$(sh "$(dirname "$0")/ci-cargo-env.sh") || exit $?
eval "$cargo_env"
target="${CARGO_TARGET_DIR}"
src="${target}/release/flight_vis"
dest_dir="server-rs/target/release"
dest="${dest_dir}/flight_vis"

mkdir -p "$dest_dir"

if [ -f "$src" ]; then
	rm -f "$dest"
	cp "$src" "$dest"
	chmod +x "$dest"
	ls -la "$dest"
	exit 0
fi

if [ -f "$dest" ] && [ ! -L "$dest" ] && [ -x "$dest" ]; then
	echo "ci-link-release-bin: using workspace copy ${dest} (cache binary missing at ${src})"
	ls -la "$dest"
	exit 0
fi

echo "ci-link-release-bin: missing release binary ${src}" >&2
exit 1
