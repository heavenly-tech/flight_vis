---
name: run
description: Run flight_vis locally. Use when starting the Rust API, the Vite UI, or the release binary.
---

# Run

From the repo root:

```bash
cp .env.example .env   # set FLIGHT_VIS_PASSWORD (see env skill)
npm install
npm run dev:api        # API (cargo run)
npm run dev            # Vite UI; proxies /api, /login, /logout
```

Release: `npm start`. After login, open `http://localhost:5173/home.html`.

Video upload/transcode needs `ffmpeg` and `ffprobe` on `PATH`. Without them, track routes still run; video integration tests skip (test skill).
