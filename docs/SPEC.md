# flight_vis specification notes

## Account demo library (`Vuelo demo`)

Each Postgres-backed account receives one synthetic demo flight in Biblioteca on signup and on startup backfill when `accounts.demo_seeded_at` is null.

- The GPX payload is **`include_bytes!` at compile time** from `public/samples/vuelo5.gpx` in the repo (path relative to `server-rs/`). The runtime container does not read `public/` or `server-rs/` from disk for seeding; only the bytes baked into the `flight_vis` binary are used.
- `accounts.demo_seeded_at` is set only after a successful GPX import under client uuid `vuelo-demo-library-v1`. Failed seeds leave the marker null so the next process start retries backfill.
- Deleting the user’s demo row from Biblioteca does not clear `demo_seeded_at`; the demo is not auto-reinserted.