---
name: env
description: flight_vis environment variables. Use when configuring the API, Docker, or the Cesium token.
---

# Environment variables

Copy `.env.example` to `.env`. Do not commit `.env`. Variable meanings and defaults live only in `.env.example` (and Docker `ENV` lines checked by `scripts/check-dockerfile-runtime.mjs`). There is no `NODE_ENV`; paths come from those variables or cwd-relative defaults, not `CARGO_MANIFEST_DIR`.
