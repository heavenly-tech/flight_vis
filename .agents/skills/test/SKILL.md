---
name: test
description: Test flight_vis. Use when running tests, clippy, or the frontend build.
---

# Test

```bash
just test
just lint
just check
```

Set `DATABASE_URL` to a throwaway Postgres database for Rust integration tests. CI is Woodpecker under `.woodpecker/` (see `docs/CI.md`). Body limits, auth, slugs, and demo seeding are locked by `scripts/check-node-parity-tests.mjs` and the named Rust tests it anchors — not by this skill.
