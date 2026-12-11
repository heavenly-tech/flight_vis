#!/bin/sh
# Kiosk workflows must not apt install or rebuild Rust/npm dist (reuse ci cache artifacts).
set -eu

for file in .woodpecker/kiosk-artifacts.yml .woodpecker/kiosk-artifacts-ion.yml; do
	[ -f "$file" ] || continue
	if grep -E 'apt-get|rustup|cargo build|npm run build' "$file" >/dev/null; then
		echo "$file: must not apt-get, rustup, cargo build, or npm run build (reuse ci artifacts on /cache)" >&2
		exit 1
	fi
done
echo "kiosk workflows ok: no cold apt/rust/npm build"