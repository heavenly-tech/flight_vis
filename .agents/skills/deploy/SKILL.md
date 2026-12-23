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

Runtime image, uid, healthcheck, and compose mounts are enforced by `scripts/check-dockerfile-runtime.mjs`. Use `docker exec <container> /app/flight_vis healthcheck` — not a shell.

## Android App Links (production)

Before `docker compose up`, set `FLIGHT_ANDROID_CERT_SHA256` (optional `FLIGHT_ANDROID_APP_PACKAGE`) from the flightvis-client release keystore, or `FLIGHT_ANDROID_CERT_SHA256_FILE`. With fingerprints: `GET /.well-known/assetlinks.json` and launcher `intentUrl` on `/api/app/install-link`. Without: asset links 404; web check-in still works. QR payloads use `FLIGHT_CLUB_PUBLIC_URL` when set.
