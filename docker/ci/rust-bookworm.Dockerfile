# Pre-baked Rust CI image (ffmpeg, libssl, PostgreSQL client, jq).
# Host-local tag only — no registry push or secrets required.
#
# On each Woodpecker agent (omarchibald amd64 and Mac mini arm64):
#   docker build -t flight_vis-ci-rust:1.100.1-bookworm -f docker/ci/rust-bookworm.Dockerfile .
#
# .woodpecker/ci.yml and kiosk ensure-artifacts use this tag with pull: false.
FROM rust:1.100.1-bookworm
RUN apt-get update \
	&& DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
		ffmpeg libssl-dev pkg-config postgresql-client jq \
	&& rm -rf /var/lib/apt/lists/*
