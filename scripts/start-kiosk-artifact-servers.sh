#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

unset VITE_E2E_SKIP_GLOBE
export PORT="${PORT:-8080}"
export DATABASE_URL="${DATABASE_URL:-postgres://postgres:postgres@127.0.0.1:5432/flight_vis_test}"
export FLIGHT_CLUB_SLUG="${FLIGHT_CLUB_SLUG:-demo}"
export FLIGHT_CLUB_SEED_DEMO="${FLIGHT_CLUB_SEED_DEMO:-1}"

PREVIEW_PORT="${KIOSK_ARTIFACT_PREVIEW_PORT:-5174}"

if [[ "${FV_CI_SKIP_FRONTEND_BUILD:-${FV_CI_SKIP_NPM_BUILD:-}}" != "1" ]]; then
  bun run build
  bun scripts/verify-prod-no-kiosk-globe-stub.mjs
elif [[ ! -d dist ]]; then
  echo "FV_CI_SKIP_FRONTEND_BUILD=1 but dist/ is missing" >&2
  exit 1
fi

if [[ -x server-rs/target/release/flight_vis ]]; then
  server-rs/target/release/flight_vis &
else
  cargo run --release --manifest-path server-rs/Cargo.toml &
fi
API_PID=$!
trap 'kill "$API_PID" 2>/dev/null || true' EXIT

bunx --bun wait-on "http://127.0.0.1:${PORT}/api/health" --timeout 300000

exec bun run preview -- --host 127.0.0.1 --port "$PREVIEW_PORT"
