-- Per-club kiosk globe draw distance (km), 5–80 in steps of 5; default 20 when NULL.
ALTER TABLE clubs ADD COLUMN IF NOT EXISTS kiosk_draw_distance_km INTEGER;

COMMENT ON COLUMN clubs.kiosk_draw_distance_km IS
  'Cesium kiosk imagery/terrain fetch radius in km (5–80, multiple of 5). NULL means 20.';