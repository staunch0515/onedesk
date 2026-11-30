-- 0027: stage 4 §9, §15 (同-14). The journal: every change to synced data, one entry per (unit, resource) per
-- commit, numbered per (unit, writer) and chained by `prev` → `hash` (formats::journal). `data` is the entry's
-- canonical JSON, deflated when longer than 1 KB (`packed`). Only appended; the one exception is permanent
-- deletion, which blanks the content of that resource's entries and keeps their hashes (§13.3).
-- `journal_seen` and `journal_waiting` are for taking in other devices' entries (stage 4 step 7, stage 5);
-- `writers` says which device each writer (本库号) is on. `outbox` (0001) was never used (核-17).

CREATE TABLE journal (
  unit   TEXT NOT NULL,
  writer TEXT NOT NULL,
  seq    INTEGER NOT NULL,
  ts     TEXT NOT NULL,
  op     TEXT NOT NULL,
  rid    TEXT,
  f      INTEGER NOT NULL,
  data   BLOB NOT NULL,
  packed INTEGER NOT NULL,
  prev   TEXT NOT NULL,
  hash   TEXT NOT NULL,
  PRIMARY KEY (unit, writer, seq)
);
CREATE INDEX journal_ts ON journal (ts);
CREATE INDEX journal_rid ON journal (rid);

CREATE TABLE journal_seen (unit TEXT NOT NULL, writer TEXT NOT NULL, upto INTEGER NOT NULL, PRIMARY KEY (unit, writer));

CREATE TABLE journal_waiting (unit TEXT NOT NULL, writer TEXT NOT NULL, seq INTEGER NOT NULL, reason TEXT NOT NULL,
  data BLOB NOT NULL, packed INTEGER NOT NULL, since INTEGER NOT NULL, PRIMARY KEY (unit, writer, seq));

CREATE TABLE writers (writer TEXT PRIMARY KEY, device TEXT NOT NULL, since INTEGER NOT NULL);

DROP TABLE outbox;
