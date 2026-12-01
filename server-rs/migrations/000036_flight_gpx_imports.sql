-- Idempotent GPX imports keyed by (account, client-generated UUID).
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