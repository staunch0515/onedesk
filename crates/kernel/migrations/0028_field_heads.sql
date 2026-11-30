-- 0028: stage 4 §10, §13, §15 (同-15, 同-19). The heads of each register (格) of a resource: the writes on it no
-- later write has replaced. Usually one, whose value is on the `resources` row (`value` NULL); when two devices
-- changed one register without seeing each other, the losing values are kept here. No row: the head is the
-- opening balance, timestamp "0" (what was there before the journal, and what a resource was made with).
-- The deletion register (`deleted`) keeps its value here always: whether this very resource was put in the trash
-- (`{"at":…,"batch":…}`) or taken out (`null`); `deleted_at` / `delete_batch` are worked out from it (§13.1).
-- `field_replaced`: a write already replaced before it arrived (step 7). `purged`: tombstones of permanently
-- deleted resources. `pending_loosen`: §12.10 (step 7). Stamps are told apart by their timestamp (§2 item 11):
-- two devices each stamping a page both make "the first stamp"; existing stamps get one from their time and number,
-- in the same order.

CREATE TABLE field_heads (resource_id TEXT NOT NULL, field TEXT NOT NULL, ts TEXT NOT NULL, value TEXT,
  PRIMARY KEY (resource_id, field, ts));
CREATE TABLE field_replaced (resource_id TEXT NOT NULL, field TEXT NOT NULL, ts TEXT NOT NULL,
  PRIMARY KEY (resource_id, field, ts));
CREATE TABLE purged (id TEXT PRIMARY KEY, ts TEXT NOT NULL, unit TEXT NOT NULL);
CREATE TABLE pending_loosen (resource_id TEXT NOT NULL, field TEXT NOT NULL, ts TEXT NOT NULL, strict TEXT NOT NULL,
  PRIMARY KEY (resource_id, field));

-- The roots of the trash's batches as they are: the rows deleted on their own, not because their parent was.
INSERT INTO field_heads (resource_id, field, ts, value)
SELECT r.id, 'deleted', '0', json_object('at', r.deleted_at, 'batch', r.delete_batch)
FROM resources r
WHERE r.deleted_at IS NOT NULL
  AND (r.parent_id IS NULL
       OR NOT EXISTS (SELECT 1 FROM resources p WHERE p.id = r.parent_id AND p.delete_batch IS r.delete_batch AND p.deleted_at IS NOT NULL));

CREATE TABLE stamps_by_ts (resource_id TEXT NOT NULL, ts TEXT NOT NULL, seq INTEGER NOT NULL, label TEXT NOT NULL,
  signer TEXT NOT NULL, at INTEGER NOT NULL, actor TEXT NOT NULL, signer_key TEXT, signer_name TEXT, content_hash TEXT,
  signature TEXT, seal TEXT, PRIMARY KEY (resource_id, ts));
INSERT INTO stamps_by_ts (resource_id, ts, seq, label, signer, at, actor, signer_key, signer_name, content_hash, signature, seal)
SELECT resource_id, printf('%012x%04x-0', at, seq), seq, label, signer, at, actor, signer_key, signer_name, content_hash, signature, seal
FROM stamps;
DROP TABLE stamps;
ALTER TABLE stamps_by_ts RENAME TO stamps;

ALTER TABLE stamp_log ADD COLUMN ts TEXT;
UPDATE stamp_log SET ts = printf('%012x%04x-0', at, id);
