-- Pilot distress alerts (backup to 121.5 / ATC / ELT / local emergency numbers; not a replacement).
ALTER TABLE clubs
    ADD COLUMN IF NOT EXISTS ops_contact_emails JSONB NOT NULL DEFAULT '[]'::jsonb;

ALTER TABLE clubs
    ADD COLUMN IF NOT EXISTS emergency_numbers JSONB NOT NULL DEFAULT
        '[{"number":"133","label":"Carabineros"},{"number":"131","label":"ambulancia"}]'::jsonb;

CREATE TABLE distress_alerts (
    id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT NOT NULL REFERENCES accounts(id),
    club_id TEXT REFERENCES clubs(id),
    alert_uuid TEXT NOT NULL,
    status TEXT NOT NULL CONSTRAINT distress_alerts_status_check
        CHECK (status IN ('active', 'cancelled', 'resolved')),
    flight_id TEXT,
    aircraft_registration TEXT,
    aircraft_type TEXT,
    last_t_ms BIGINT NOT NULL,
    last_lat DOUBLE PRECISION NOT NULL,
    last_lon DOUBLE PRECISION NOT NULL,
    last_alt_m DOUBLE PRECISION,
    last_speed_kt DOUBLE PRECISION,
    last_course_deg DOUBLE PRECISION,
    battery_pct SMALLINT,
    app_version TEXT NOT NULL DEFAULT '',
    message TEXT,
    acknowledged_by_pilot_id TEXT REFERENCES pilots(id),
    acknowledged_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    CONSTRAINT distress_alerts_uuid_per_account UNIQUE (account_id, alert_uuid)
);

CREATE INDEX distress_alerts_club_status_idx ON distress_alerts (club_id, status)
    WHERE club_id IS NOT NULL;

CREATE TABLE distress_alert_events (
    id BIGSERIAL PRIMARY KEY,
    alert_id TEXT NOT NULL REFERENCES distress_alerts(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    at_ms BIGINT NOT NULL,
    actor_account_id TEXT REFERENCES accounts(id),
    actor_pilot_id TEXT REFERENCES pilots(id),
    fix_count INTEGER,
    note TEXT
);

CREATE INDEX distress_alert_events_alert_idx ON distress_alert_events (alert_id, at_ms);

-- Track points (bounded retention in application code: last ~2 hours per alert).
-- No FK lock comment: alert_id references distress_alerts; hot ingest path uses alert_id only.
CREATE TABLE distress_alert_track_points (
    alert_id TEXT NOT NULL REFERENCES distress_alerts(id) ON DELETE CASCADE,
    t_ms BIGINT NOT NULL,
    lat DOUBLE PRECISION NOT NULL,
    lon DOUBLE PRECISION NOT NULL,
    alt_m DOUBLE PRECISION,
    PRIMARY KEY (alert_id, t_ms)
);

CREATE INDEX distress_alert_track_points_alert_t_idx
    ON distress_alert_track_points (alert_id, t_ms DESC);