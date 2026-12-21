---
name: env
description: flight_vis environment variables. Use when configuring the API, Docker, or the Cesium token.
---

# Environment variables

Copy `.env.example` to `.env`. Do not commit `.env`. Postgres, club, SMTP, Postal webhooks, and DEM paths are documented there — not duplicated below.

| Variable | Used by | Default | Meaning |
| --- | --- | --- | --- |
| `FLIGHT_VIS_PASSWORD` | API | empty | Login password. Empty locks uploads, saves, renames, deletes, and video writes; public slug reads still work. |
| `FLIGHT_DATA` | API | `data` | Flight folders (`meta.json`, `track`, videos). Relative to process cwd. |
| `FLIGHT_VIS_DIST` | API | `dist` | Built frontend (canonicalized when present). |
| `PORT` | API | `8080` | Listen port. Invalid values fall back to 8080. |
| `TRUSTED_PROXY_CIDRS` | API | `172.18.0.0/16,127.0.0.1/32,::1/128` | Peers in these CIDRs may set login client IP via `X-Real-IP` / `X-Forwarded-For`. |
| `VITE_CESIUM_ION_TOKEN` | Vite | unset | Optional ion token (terrain only if `VITE_USE_CESIUM_ION_TERRAIN=1`; default terrain is Esri). |
| `VITE_USE_CESIUM_ION_TERRAIN` | Vite | unset | Set `1` with a token for ion 3D terrain. |
| `FLIGHT_VIS_DEVICE_TOKENS` | API | empty | Live ingest: `token=name` lines (tokens never logged). |
| `FLIGHT_VIS_DEVICE_TOKENS_FILE` | API | unset | Token map file; takes precedence over the env var when set. |
| `FLIGHT_ANDROID_APP_PACKAGE` | API | `cl.heavenly.flightvis` | Android package for App Links / launcher intent (not QR payloads). |
| `FLIGHT_ANDROID_CERT_SHA256` | API | unset | Comma-separated SHA-256 fingerprints; invalid entries dropped. Enables `/.well-known/assetlinks.json` when non-empty. |
| `FLIGHT_ANDROID_CERT_SHA256_FILE` | API | unset | One fingerprint per line. Legacy: `ANDROID_*` aliases still read. |
| `FLIGHT_MAGIC_WEB_SECRET` | API | unset | HMAC for `/auth/web/*` magic CSRF (≥32 bytes). Required when `SMTP_HOST` is set; short/missing in dev disables browser magic. |

Docker sets `PORT`, `FLIGHT_DATA=/data`, `FLIGHT_VIS_DIST=/app/dist`. Compose passes `FLIGHT_VIS_PASSWORD` and reverse-proxy labels (`VIRTUAL_HOST`, `LETSENCRYPT_HOST`, `VIRTUAL_PORT`) — those three are for the proxy, not the binary.

There is no `NODE_ENV`. Data, dist, and login page paths come from the variables above (or cwd-relative defaults), not from `CARGO_MANIFEST_DIR`.
