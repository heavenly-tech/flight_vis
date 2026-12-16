#!/bin/sh
# Ensure host-local CI images exist on this Woodpecker agent (no registry login).
# Builds only on miss so cold agents pay once; warm agents no-op.
set -eu
cd "$(dirname "$0")/.."

ensure() {
	tag="$1"
	dockerfile="$2"
	if docker image inspect "$tag" >/dev/null 2>&1; then
		echo "ci-ensure-host-images: hit ${tag}"
		return 0
	fi
	echo "ci-ensure-host-images: building ${tag} from ${dockerfile}"
	docker build -t "$tag" -f "$dockerfile" .
}

ensure flight_vis-ci-rust:1.100.1-bookworm docker/ci/rust-bookworm.Dockerfile
ensure flight_vis-ci-playwright:1.65.1-noble docker/ci/playwright-e2e.Dockerfile
echo "ci-ensure-host-images: done"
