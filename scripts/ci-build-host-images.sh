#!/bin/sh
# Build host-local CI images on a Woodpecker agent (no registry login/secrets).
# Run once per agent after pulling this repo, and again when Dockerfile pins change.
set -eu
cd "$(dirname "$0")/.."

echo "ci-build-host-images: building flight_vis-ci-rust:1.100.1-bookworm"
docker build -t flight_vis-ci-rust:1.100.1-bookworm -f docker/ci/rust-bookworm.Dockerfile .

echo "ci-build-host-images: building flight_vis-ci-playwright:1.65.1-noble"
docker build -t flight_vis-ci-playwright:1.65.1-noble -f docker/ci/playwright-e2e.Dockerfile .

echo "ci-build-host-images: done"
