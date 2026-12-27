#!/bin/sh
# Kiosk Playwright workflow must not apt/rustup/cargo build inline (reuse ci artifacts).
set -eu

file=.woodpecker/kiosk-artifacts.yml
if [ ! -f "$file" ]; then
	echo "missing $file" >&2
	exit 1
fi

if grep -E 'apt-get|rustup|cargo build' "$file" >/dev/null; then
	echo "$file: must not apt-get, rustup, or cargo build in the workflow YAML" >&2
	exit 1
fi

if grep -E '(npm|bun) run build' "$file" >/dev/null; then
	echo "$file: must not bun run build (reuse ci dist/ from cache)" >&2
	exit 1
fi

if [ -f .woodpecker/kiosk-artifacts-ion.yml ]; then
	echo ".woodpecker/kiosk-artifacts-ion.yml must not be active (ion workflow is disabled; see ci/disabled/)" >&2
	exit 1
fi

echo "kiosk workflows ok"
