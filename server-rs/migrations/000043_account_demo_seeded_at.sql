-- Per-account marker: demo library flight was seeded once (deletion does not clear this).
ALTER TABLE accounts ADD COLUMN IF NOT EXISTS demo_seeded_at BIGINT;

-- Idempotent backfill for rows that already have the demo import (safe to re-run).
UPDATE accounts AS a
SET demo_seeded_at = COALESCE(a.demo_seeded_at, a.created_at)
WHERE a.demo_seeded_at IS NULL
  AND EXISTS (
    SELECT 1
    FROM flight_gpx_imports AS g
    WHERE g.account_id = a.id
      AND g.client_uuid = 'vuelo-demo-library-v1'
      AND g.flight_id IS NOT NULL
  );