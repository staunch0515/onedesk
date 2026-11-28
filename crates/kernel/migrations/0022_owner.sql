-- Stage 2 (身-8): a workspace has no key of its own any more; it has an owner (a person's root fingerprint).
CREATE TABLE IF NOT EXISTS owner (id INTEGER PRIMARY KEY CHECK (id = 1), root TEXT NOT NULL, root_key TEXT NOT NULL, since INTEGER NOT NULL);
-- Stage 2 (身-27): a stamp signed by a device keeps its signature block; the older columns stay for older stamps.
ALTER TABLE stamps ADD COLUMN seal TEXT;
