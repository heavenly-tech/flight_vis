#!/bin/sh
# Kiosk Playwright workflows must not apt/rustup/cargo build inline; ion may npm run build locally.
set -eu

for file in .woodpecker/kiosk-artifacts.yml .woodpecker/kiosk-artifacts-ion.yml; do
	[ -f "$file" ] || continue
	if grep -E 'apt-get|rustup|cargo build' "$file" >/dev/null; then
		echo "$file: must not apt-get, rustup, or cargo build in the workflow YAML" >&2
		exit 1
	fi
done

if grep -E 'npm run build' .woodpecker/kiosk-artifacts.yml >/dev/null; then
	echo ".woodpecker/kiosk-artifacts.yml: must not npm run build (reuse ci dist/ from cache)" >&2
	exit 1
fi

echo "kiosk workflows ok"