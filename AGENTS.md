# flight_vis agent guide

Rust (Axum) serves the API, session cookie, and built frontend. Vite + TypeScript is the globe UI. Tracks live on disk under `FLIGHT_DATA`.

Read the skill that matches the task before changing code:

- `.agents/skills/run/SKILL.md` — local API and UI
- `.agents/skills/test/SKILL.md` — tests and lint
- `.agents/skills/deploy/SKILL.md` — Docker image and compose
- `.agents/skills/env/SKILL.md` — environment variables
- `.agents/skills/node-parity/SKILL.md` — response contract from the Node server

Do not push to `main` or `cursor/rust-rewrite-video-sync` from a review branch. Do not force-push, merge, or deploy unless the task says to.

From the repo root, prefer **`just check`** (`fmt`, `lint`, `test`). Rust toolchain **1.100.1** (`rust-toolchain.toml`); Node **22.23.5** (`.node-version`). CI is Woodpecker (`.woodpecker/`, `docs/CI.md`) — not GitHub Actions.

Run commands from the repo root so default `data/` and `dist/` paths resolve. Integration tests need a throwaway Postgres `DATABASE_URL` (no secrets). The compose host mount `./data` must be writable by uid `65534` (`chown -R 65534:65534 ./data`).
