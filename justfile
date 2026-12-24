set shell := ["bash", "-euo", "pipefail", "-c"]

manifest := "server-rs/Cargo.toml"

# Check formatting (fail-closed)
fmt:
    cargo fmt --manifest-path {{manifest}} -- --check

# Run linters with warnings denied (fail-closed)
lint:
    cargo clippy --manifest-path {{manifest}} --all-targets -- -D warnings
    bun run lint
    bun run lint:hygiene
    bun run lint:toolchain
    bun run lint:console
    bun run lint:e2e
    bun run lint:ci
    bun run lint:ci-docker-inputs
    bun run lint:ci-cache-max-bytes
    bun run lint:woodpecker-secrets
    bun run lint:woodpecker-triggers
    sh scripts/check-kiosk-workflow.sh
    bun scripts/check-url-only-comments.mjs
    bun run lint:agent-skills
    bun run lint:dockerfile-runtime
    bun run lint:node-parity
    bun run lint:woodpecker-only-ci
    bun run lint:spec-anchors
    if ! command -v woodpecker-cli >/dev/null && [ ! -x .woodpecker-bin/woodpecker-cli ]; then bun scripts/install-woodpecker-cli.mjs; fi
    export PATH="$PWD/.woodpecker-bin:$PATH"; bun run lint:woodpecker

# Run test suite (nextest when available, else cargo test) + frontend unit tests
test:
    if command -v cargo-nextest >/dev/null || cargo nextest --version >/dev/null 2>&1; then cargo nextest run --manifest-path {{manifest}}; else cargo test --manifest-path {{manifest}}; fi
    bun run test:unit

# Full local pre-flight before pushing
check: fmt lint test

# Local convenience only (never in CI)
fmt-fix:
    cargo fmt --manifest-path {{manifest}}
