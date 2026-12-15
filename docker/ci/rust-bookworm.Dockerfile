# Optional pre-baked Rust CI image (ffmpeg, libssl, PostgreSQL client, jq).
# Agents may tag locally; Woodpecker uses rust:1.100.1-bookworm plus scripts/ci-apt-install.sh with /cache/apt.
FROM rust:1.100.1-bookworm
RUN apt-get update \
	&& DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
		ffmpeg libssl-dev pkg-config postgresql-client jq \
	&& rm -rf /var/lib/apt/lists/*
