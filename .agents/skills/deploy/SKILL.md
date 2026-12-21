---
name: deploy
description: Build and deploy the flight_vis image. Use when changing the Dockerfile or docker-compose, or when shipping the app.
---

# Deploy

Do not deploy from a review task unless that task explicitly says to.

```bash
docker build .
chown -R 65534:65534 ./data
docker compose up -d --build
```

`.dockerignore` excludes `server-rs/target` so a local debug build is not copied over the release target inside the image.

**Runtime image:** `FROM scratch` — static musl `flight_vis` binary, built `dist/`, CA certs, and Alpine `ffmpeg`/`ffprobe` with their library closure. No shell, `wget`, or `curl`. Process runs as uid **65534**; `/data` must be writable by that uid (host `chown` above). `HEALTHCHECK` runs `/app/flight_vis healthcheck` (loopback `GET /api/health` on `PORT`). Use `docker exec <container> /app/flight_vis healthcheck` — not `docker exec … sh`.

Compose mounts `./data` on `/data`, attaches external `proxy_network` and `db_shared`, and expects Postgres via `DATABASE_URL` (compose does not start a DB). Stage-by-stage build details live in the `Dockerfile`.

## Android App Links (production)

Before `docker compose up`, set release cert fingerprints on the host (`.env` / compose `environment`): `FLIGHT_ANDROID_CERT_SHA256` (and optionally `FLIGHT_ANDROID_APP_PACKAGE`). Fingerprint from the **flightvis-client** release keystore (`keytool -list -v`). Or use `FLIGHT_ANDROID_CERT_SHA256_FILE`.

With at least one valid fingerprint: `GET /.well-known/assetlinks.json` is served and `/api/app/install-link` includes a launcher `intentUrl`. QR payloads use `FLIGHT_CLUB_PUBLIC_URL` when set — not `intent://`. With none configured: asset links **404**, **Abrir en la app** stays hidden; web check-in still works.
