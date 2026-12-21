---
name: test
description: Test flight_vis. Use when running tests, clippy, or the frontend build.
---

# Test

From the repo root, prefer the justfile:

```bash
just test    # Rust + frontend unit tests
just lint    # clippy, frontend lint, policy lints
just check   # fmt + lint + test
```

Set `DATABASE_URL` to a throwaway Postgres database for Rust integration tests. CI runs on Woodpecker (`.woodpecker/ci.yml`, `docs/CI.md`) — not `.github/workflows`.

**ffmpeg:** Video round-trip tests spawn ffmpeg. If ffmpeg is missing they print `skipping video integration` and return. Slug, video-id, and body-limit tests do not need ffmpeg.

**Body limits:** Flight route tests send bodies over 2 MB via `PUT /api/flights/{slug}` — that must stay **200** (flight router raises Axum’s default 2 MB cap to **64 MB**). `POST /api/me/flights/import` uses a **10 MiB** `DefaultBodyLimit` only after account session, `X-Flight-Uuid`, and import rate limits.

**Pitfall:** `static_files::tests::join_resolves_subpaths` builds its own temp directory — do not point it at a built `dist/`.
