---
name: run
description: Run flight_vis locally. Use when starting the Rust API, the Vite UI, or the release binary.
---

# Run

```bash
cp .env.example .env
npm install
npm run dev:api
npm run dev
```

Release: `npm start`. After login: `http://localhost:5173/home.html`. Video upload needs `ffmpeg`/`ffprobe` on `PATH`; without them, track routes still run and video integration tests skip.
