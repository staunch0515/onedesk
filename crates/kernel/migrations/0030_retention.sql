-- 0030: stage 4 §18 (step 10). Keeping the database from growing without bound, and what another copy's change
-- overrode.
--
-- The audit stays append-only, except that the yearly archive (§18.1) moves the years before last out into
-- `archive/audit-<year>.jsonl`: it sets `meta.audit.archiving` to '1' in its own transaction and clears it before
-- committing, and only then may rows be deleted. Updates are still refused.
DROP TRIGGER audit_no_delete;
CREATE TRIGGER audit_no_delete BEFORE DELETE ON audit
WHEN coalesce((SELECT value FROM meta WHERE key = 'audit.archiving'), '') <> '1'
BEGIN SELECT RAISE(ABORT, 'audit is append-only'); END;

-- A value of a field that is not text which lost to another copy's later write (§12.6): it never was the resource's
-- value, so it is not a revision; the history lists it and can put it back. This device's own (local).
CREATE TABLE overridden (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  resource_id TEXT NOT NULL,
  field       TEXT NOT NULL,
  value       TEXT NOT NULL,
  shown       TEXT NOT NULL,
  at          INTEGER NOT NULL,
  actor       TEXT NOT NULL,
  ts          TEXT NOT NULL
);
CREATE INDEX overridden_resource ON overridden (resource_id);
