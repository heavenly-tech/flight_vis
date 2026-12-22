#!/bin/sh
set -eu
PGPASSWORD=postgres psql -h postgres -U postgres -v ON_ERROR_STOP=1 -d flight_vis_test <<'SQL'
DROP SCHEMA public CASCADE;
CREATE SCHEMA public;
GRANT ALL ON SCHEMA public TO postgres;
GRANT ALL ON SCHEMA public TO public;
SQL
