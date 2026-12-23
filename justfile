set shell := ["bash", "-euo", "pipefail", "-c"]

manifest := "server-rs/Cargo.toml"

# Check formatting (fail-closed)
fmt:
    cargo fmt --manifest-path {{manifest}} -- --check

# Run linters with warnings denied (fail-closed)
lint:
    cargo clippy --manifest-path {{manifest}} --all-targets -- -D warnings
    npm run lint
    npm run lint:hygiene
    npm run lint:toolchain
    npm run lint:console
    npm run lint:e2e
    npm run lint:ci
    npm run lint:ci-docker-inputs
    npm run lint:ci-cache-max-bytes
    npm run lint:woodpecker-secrets
    npm run lint:woodpecker-triggers
    sh scripts/check-kiosk-workflow.sh
    node scripts/check-url-only-comments.mjs
    npm run lint:agent-skills
    npm run lint:dockerfile-runtime
    npm run lint:node-parity
    npm run lint:woodpecker-only-ci
    npm run lint:spec-anchors
    if ! command -v woodpecker-cli >/dev/null && [ ! -x .woodpecker-bin/woodpecker-cli ]; then node scripts/install-woodpecker-cli.mjs; fi
    export PATH="$PWD/.woodpecker-bin:$PATH"; npm run lint:woodpecker

# Run test suite (nextest when available, else cargo test) + frontend unit tests
test:
    if command -v cargo-nextest >/dev/null || cargo nextest --version >/dev/null 2>&1; then cargo nextest run --manifest-path {{manifest}}; else cargo test --manifest-path {{manifest}}; fi
    npm run test:unit

# Full local pre-flight before pushing
check: fmt lint test

# Local convenience only (never in CI)
fmt-fix:
    cargo fmt --manifest-path {{manifest}}
