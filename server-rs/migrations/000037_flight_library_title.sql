-- Human-readable title for globe library (GPX track name), separate from aircraft tail.
ALTER TABLE flights
    ADD COLUMN IF NOT EXISTS library_title TEXT NULL;