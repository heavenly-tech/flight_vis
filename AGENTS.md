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
npm run build      # tsc --noEmit && vite build
npm start          # cargo run --release
cargo clippy --manifest-path server-rs/Cargo.toml --all-targets -- -D warnings
docker build .
chown -R 65534:65534 ./data   # required: prod data mount writable by container uid 65534
docker compose up -d --build
```

Run Cargo and npm from the repo root so the default `data` and `dist` paths resolve. The compose host mount `./data` must be writable by uid `65534`, so run `chown -R 65534:65534 ./data` before `docker compose up -d`.

Woodpecker CI (`.woodpecker/ci.yml`) uses a per-runner named volume `flight_vis-ci-cache:/cache` with `CARGO_HOME=/cache/cargo`, `CARGO_TARGET_DIR=/cache/target-$(uname -m)`, shared `npm_config_cache`, and apt caches under `/cache/apt`. The `ci` workflow publishes `dist/` and the release binary under `/cache/artifacts/<sha>-<arch>/`; `kiosk-artifacts*.yml` workflows (`depends_on: [ci]`, `main`/`manual` only) restore them and run Playwright in `flight_vis-ci-playwright:1.65.1-noble` (build once per agent: `docker build -f docker/ci/playwright-e2e.Dockerfile -t flight_vis-ci-playwright:1.65.1-noble .`).

The runtime image is `FROM scratch`: the static musl binary, the built frontend, CA certs, and `ffmpeg`/`ffprobe` with their Alpine library closure. There is no shell, `wget`, or `curl`; the healthcheck is `/app/flight_vis healthcheck` (`GET /api/health` on `PORT`).
