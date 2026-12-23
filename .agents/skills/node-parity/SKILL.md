---
name: node-parity
description: Node server parity contract for the Rust API. Use when changing auth, slugs, flight JSON, static files, or error bodies.
---

# Node parity contract

The Rust server replaced Node. Keep behavior unless a review explicitly changes it and updates the locking tests.

Do not restate cookie formats, HMAC vectors, slug rules, body limits, or error bodies here. `scripts/check-node-parity-tests.mjs` requires the anchors in `server-rs/src/auth.rs`, `store.rs`, `flights.rs`, `video.rs`, `static_files.rs`, `main.rs`, and `club/demo_library*.rs` / `gpx_parse.rs`. Change those tests with the behavior.
