---
name: env
description: flight_vis environment variables. Use when configuring the API, Docker, or the Cesium token.
---

# Environment variables

Copy `.env.example` to `.env`. Do not commit `.env`.

| Variable | Used by | Default | Meaning |
| --- | --- | --- | --- |
| `FLIGHT_VIS_PASSWORD` | API | empty | Login password. Empty locks uploads, saves, renames, deletes, and video writes. Public slug reads still work. Trimmed. |
| `FLIGHT_DATA` | API | `data` | Directory of flight folders (`meta.json`, `track`, video files). Relative paths are from the process cwd. |
| `FLIGHT_VIS_DIST` | API | `dist` | Built frontend. Canonicalized when the directory exists. |
| `PORT` | API | `8080` | Listen port. Non-numeric values fall back to 8080. |
| `TRUSTED_PROXY_CIDRS` | API | `172.18.0.0/16,127.0.0.1/32,::1/128` | Comma-separated IPv4/IPv6 CIDRs whose socket peers may set the login client IP via `X-Real-IP` / `X-Forwarded-For`. Missing, empty, or unparseable values fall back to the default. |
| `VITE_CESIUM_ION_TOKEN` | Vite | unset | Optional Cesium ion token. Ignored for terrain unless `VITE_USE_CESIUM_ION_TERRAIN=1` (default terrain is Esri, matching prod CSP). |
| `VITE_USE_CESIUM_ION_TERRAIN` | Vite | unset | Set to `1` with a token to use Cesium ion 3D terrain instead of Esri elevation. |
| `FLIGHT_VIS_DEVICE_TOKENS` | API | empty | Live ingest: `token=name` lines or entries separated by newlines. Tokens are never logged. |
| `FLIGHT_VIS_DEVICE_TOKENS_FILE` | API | unset | Optional path to a token map file (same `token=name` format). Used when set instead of inlining in the env var. |
| `FLIGHT_ANDROID_APP_PACKAGE` | API | `cl.heavenly.flightvis` | Android package for App Links and the launcher intent on `/app.html` (not QR payloads). Override for staging builds. |
| `FLIGHT_ANDROID_CERT_SHA256` | API | unset | Comma-separated SHA-256 cert fingerprints (`32` colon-separated bytes or `64` hex chars). Invalid entries log a warning and are dropped. With at least one valid fingerprint, `/.well-known/assetlinks.json` is `200`; with none, `404`. |
| `FLIGHT_ANDROID_CERT_SHA256_FILE` | API | unset | Optional file with one fingerprint per line. Legacy: `ANDROID_PACKAGE`, `ANDROID_CERT_SHA256`, `ANDROID_CERT_SHA256_FILE`. |
| `FLIGHT_MAGIC_WEB_SECRET` | API | unset | HMAC for `/auth/web/*` magic CSRF (min 32 bytes). Required when `SMTP_HOST` is set; otherwise startup fails. If missing/short in dev, browser magic is disabled and emails use app links only. |

Docker sets `PORT`, `FLIGHT_DATA=/data`, and `FLIGHT_VIS_DIST=/app/dist`. Compose also sets `FLIGHT_VIS_PASSWORD` from the host and the proxy hostnames `VIRTUAL_HOST`, `LETSENCRYPT_HOST`, and `VIRTUAL_PORT` (those three are for the reverse proxy, not read by the binary).

Production mail (`SMTP_HOST=postal-smtp`, `SMTP_PORT=25`, `SMTP_PASS` or file `SMTP_PASS_FILE` trimmed of trailing newline, `SMTP_FROM=noreply@heavenly.cl`) and bounce webhooks (`POSTAL_WEBHOOK_PUBLIC_KEY_FILE`, header `X-Postal-Signature-256`) are documented in `.env.example`. Postgres is `DATABASE_URL` only against shared heavenly PG 18; app role `flightvis` is NOSUPERUSER with no PostGIS.

There is no `NODE_ENV`. The Rust binary does not read `CARGO_MANIFEST_DIR` for data, dist, or the login page. Those paths come only from the environment variables above, or the cwd-relative defaults. Sample seeding still looks up the compile-time sample GPX paths.
