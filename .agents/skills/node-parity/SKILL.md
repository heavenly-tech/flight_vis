---
name: node-parity
description: Node server parity contract for the Rust API. Use when changing auth, slugs, flight JSON, static files, or error bodies.
---

# Node parity contract

The Rust server replaced the Node server. Keep the behavior below unless a review explicitly changes it. Tests in `server-rs/src` lock the contract.

## Auth

- Cookie `fv_session`; token `v1.{exp}.{hmac-sha256-hex}`.
- Key: SHA-256(`flight-vis-login-v1` || password). HMAC-SHA256 over ASCII `v1.{exp}`.
- TTL 7 days. Flags: `Path=/; HttpOnly; SameSite=Lax`, plus `Secure` when `X-Forwarded-Proto` is `https`.
- Password check: SHA-256 hex digests, constant time.
- Vector: password `secret`, `now=1700000000` → `v1.1700604800.c8dfb2b0d238c9e31dfe63622d8cd6975c0bc3be1c3052a7525f4adea25774ee`.
- `next`: single-slash path, no `\` or `://`, not `/login`; else `/`.
- JSON clients: `Accept: application/json` or `Content-Type: application/json`; others get redirects.
- Missing password: `401 {"error":"locked"}`. Bad password: `401 {"error":"unauthorized"}`.

## Slugs and flights

- Normalize NFKD, strip combining marks, lowercase, non-alnum → `-`, trim dashes, max 64 chars.
- Reject empty, leading/trailing `-`, `--`, uppercase, reserved: `api`, `assets`, `cesiumstatic`, `favicon.ico`, `health`, `login`, `logout`, `samples`, `static`.
- On disk: `{FLIGHT_DATA}/flights/{slug}/meta.json` and `track`; writes temp+rename under one process-wide mutex.
- Public JSON omits empty `videos`. Order without videos: `slug`, `name`, `fileName`, `trimStartMs`, `trimEndMs`, `tags`, `updatedAt`, `createdAt`, `track`.
- Library list: newest `updatedAt` first.
- `GET /api/flights/:slug` public; list/upload/save/rename/delete need session.
- Invalid slug: `400 {"error":"Invalid slug"}`.
- Rename without `overwrite` onto existing slug: `409 {"error":"exists"}`. Upload `conflict=error`: `409` with `slugs` array.
- Malformed JSON on `PUT`: `400 {"error":"Invalid JSON"}` (not Node’s 500).

## Static files

- Drop empty/`.` segments; refuse `..`; path must stay under dist.
- Unknown files → `index.html` (`no-cache`). Missing `index.html` → 500.
- Hashed assets: `/-[A-Za-z0-9_-]{6,}\.[a-z0-9]+$/` → `public, max-age=31536000, immutable`; else `no-cache`.

## Intentional differences

- Flight `PUT`/`POST`/`PATCH` up to **64 MB** on the flight router; other `Bytes` routes keep Axum **2 MB**.
- `POST /api/me/flights/import`: **10 MiB** after auth, `X-Flight-Uuid`, and rate limits; oversize `Content-Length` → `413 {"error":"too_large"}` without reading body; chunked bodies capped the same.
- `POST /api/flights/:slug/videos`: invalid slug `400 {"error":"Invalid slug"}`; valid slug not on disk `404 {"error":"Not found"}`.
- Video ids ≤32 chars, body `[0-9a-z-]`; new `vid-` + 10 base-36; legacy `vid_` + body still OK; else `400 {"error":"Invalid video id"}`.
- Upload store failure: log server-side, `500 {"error":"could not store video"}` (no OS error in JSON).
- Transcode queue depth 32; ffmpeg `-protocol_whitelist file` before `-i`.
- `POST /login`: 8 attempts / client IP / 60s → `429 {"error":"too many attempts"}`. IP from trusted proxy CIDRs + `X-Real-IP` / last `X-Forwarded-For`, else socket peer (`unknown` if none).
