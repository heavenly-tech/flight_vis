# flight_vis agent guide

Rust (Axum) API + Vite/TypeScript globe UI. Tracks under `FLIGHT_DATA`. Prefer `just check` from the repo root.

Load the skill that matches the task:

- `.agents/skills/run/SKILL.md`
- `.agents/skills/test/SKILL.md`
- `.agents/skills/deploy/SKILL.md`
- `.agents/skills/env/SKILL.md`
- `.agents/skills/node-parity/SKILL.md`

Do not push to `main` or `cursor/rust-rewrite-video-sync` from a review branch. Do not force-push, merge, or deploy unless the task says to.

Integration tests need a throwaway Postgres `DATABASE_URL`. Host `./data` for compose must be writable by uid `65534`. Enforcement map: `docs/ARCHITECTURE.md`.
