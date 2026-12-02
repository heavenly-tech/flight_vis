# flight_vis CI base (fv-ci). Build on infra and tag e.g. fv-ci:rust-1.98-bookworm.
# Matches production Dockerfile Rust (1.98.0). Pre-pull on omarchibald (linux/amd64).
FROM rust:1.98.0-bookworm

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ffmpeg \
        libssl-dev \
        pkg-config \
    && rm -rf /var/lib/apt/lists/* \
    && rustup component add rustfmt clippy