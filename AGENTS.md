# flight_vis agent guide

Rust (Axum) serves the API, session cookie, and built frontend. Vite + TypeScript is the globe UI. Tracks live on disk under `FLIGHT_DATA`.

Read the skill that matches the task before changing code:

- `.agents/skills/run/SKILL.md` — local API and UI
- `.agents/skills/test/SKILL.md` — Rust tests, clippy, frontend build
- `.agents/skills/deploy/SKILL.md` — Docker image and compose
- `.agents/skills/env/SKILL.md` — environment variables
- `.agents/skills/node-parity/SKILL.md` — response contract carried over from the Node server

Do not push to `main` or `cursor/rust-rewrite-video-sync` from a review branch. Do not force-push, merge, or deploy unless the task says to.

## Layout

- `server-rs/` — API binary `flight_vis`
- `src/` — viewer, library, track parsers
- `public/samples/vuelo5.gpx` — synthetic GPX embedded at compile time; each Postgres account gets one **Vuelo demo** library row seeded on signup/backfill (not a global disk slug)
- `dist/` — `npm run build` output, served as the SPA
- `data/` — default flight store (gitignored)

## Commands

```bash
npm install
npm run dev:api    # cargo run, port 8080
npm run dev        # Vite on 5173, proxies /api /login /logout
npm test           # cargo test
npm run build      # tsc --noEmit && vitest run && vite build && node scripts/precompress-dist.mjs
npm start          # cargo run --release
cargo clippy --manifest-path server-rs/Cargo.toml --all-targets -- -D warnings
docker build .
chown -R 65534:65534 ./data   # required: prod data mount writable by container uid 65534
docker compose up -d --build
```

Run Cargo and npm from the repo root so the default `data` and `dist` paths resolve. The compose host mount `./data` must be writable by uid `65534`, so run `chown -R 65534:65534 ./data` before `docker compose up -d`.

Woodpecker CI (`.woodpecker/ci.yml`) runs on either agent (omarchibald amd64 or Mac mini arm64) using named volume `flight_vis-ci-cache:/cache` with shared per-slug `CARGO_HOME`, **per-pipeline** `CARGO_TARGET_DIR` (`target-<arch>-<slug>-p<pipeline>/…`), shared `npm_config_cache`, and host-local images `flight_vis-ci-rust:1.100.1-bookworm` / `flight_vis-ci-playwright:1.65.1-noble` (see `docker/ci/`; `ci-images` builds on miss via `scripts/ci-ensure-host-images.sh`). Triggers are `pull_request`, `push` to `main`, and `manual` only (`concurrency.limit: 1` group `flight_vis-ci`). Cache-trim targets **3.5 GiB** (shared volume hard cap **4 GiB** on the runner). The `ci` workflow publishes `dist/` and the release binary under `/cache/artifacts/<sha>-<arch>/`; `.woodpecker/kiosk-artifacts.yml` (`depends_on: [ci]`, `main`/`manual` only, concurrency group `flight_vis-kiosk`, host omarchibald) restores them or rebuilds on cache miss. **Ion-terrain kiosk** (`ci/disabled/kiosk-artifacts-ion.yml`) is **disabled** until Woodpecker has secret `vite_cesium_ion_token` — see `docs/CI.md`.

The runtime image is `FROM scratch`: the static musl binary, the built frontend, CA certs, and `ffmpeg`/`ffprobe` with their Alpine library closure. There is no shell, `wget`, or `curl`; the healthcheck is `/app/flight_vis healthcheck` (`GET /api/health` on `PORT`).
