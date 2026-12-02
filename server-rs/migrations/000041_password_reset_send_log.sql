-- Bounded password-reset request log (per email and per IP). Old rows are deleted
-- when a new request is reserved; the handler also refuses inserts past the cap.

CREATE TABLE IF NOT EXISTS password_reset_send_log (
    id BIGSERIAL PRIMARY KEY,
    email TEXT NOT NULL,
    ip TEXT NOT NULL,
    ts BIGINT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_password_reset_send_email_ts
    ON password_reset_send_log (email, ts DESC);

CREATE INDEX IF NOT EXISTS idx_password_reset_send_ip_ts
    ON password_reset_send_log (ip, ts DESC);
