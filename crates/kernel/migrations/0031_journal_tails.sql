-- 0031: stage 5 §8, §10 (同-26). The journal can now be cleaned, so what was read from its rows is kept apart:
-- `journal_seen` holds every chain this copy has (its own too) with the hash of its last entry (`tail`), so the next
-- entry is checked against it even when the rows before it are gone; `aux_log` holds the side records of each unit
-- as they came (the unit digest and the snapshots read them, not the journal). Filled from the journal at the first
-- opening (`meta` `aux_log_built`, it needs the entries' JSON).

ALTER TABLE journal_seen ADD COLUMN tail TEXT;

INSERT INTO journal_seen (unit, writer, upto, tail)
  SELECT j.unit, j.writer, j.seq, j.hash FROM journal j
  WHERE j.seq = (SELECT MAX(k.seq) FROM journal k WHERE k.unit = j.unit AND k.writer = j.writer)
  ON CONFLICT(unit, writer) DO UPDATE SET upto = excluded.upto, tail = excluded.tail;

CREATE TABLE aux_log (
  unit   TEXT NOT NULL,
  ts     TEXT NOT NULL,
  what   TEXT NOT NULL,
  rid    TEXT,
  data   TEXT NOT NULL,
  PRIMARY KEY (unit, ts)
);
CREATE INDEX aux_log_rid ON aux_log (rid);
