-- Idempotent GPX imports keyed by (account, client-generated UUID).
--
-- FK creation to accounts/flights takes a brief SHARE ROW EXCLUSIVE lock on those
-- parent tables; both are small metadata catalogs and this table starts empty, so
-- migration impact is expected to be short. The partial index below is on the new
-- empty table (not CREATE INDEX CONCURRENTLY — not needed here).
CREATE TABLE IF NOT EXISTS flight_gpx_imports (
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    client_uuid TEXT NOT NULL,
    content_hash TEXT NOT NULL,
    flight_id TEXT REFERENCES flights(id) ON DELETE SET NULL,
    created_at BIGINT NOT NULL,
    PRIMARY KEY (account_id, client_uuid)
);

CREATE INDEX IF NOT EXISTS idx_flight_gpx_imports_flight_id
    ON flight_gpx_imports (flight_id)
    WHERE flight_id IS NOT NULL;