-- 0045: stage 7 (docs/blueprint/stages/7-shared-books.md §15.1, D722–D733, D744–D748). Shared books.
-- unit_members: every members version of a shared unit, worked out from its `op: "unit"` entries (attachment A §2).
-- A unit with none is one person's: nothing of stage 7 applies to it.
CREATE TABLE unit_members (
  unit      TEXT NOT NULL,
  v         INTEGER NOT NULL,
  hash      TEXT NOT NULL,
  data      TEXT NOT NULL,
  keeper    TEXT NOT NULL,
  writer    TEXT,
  custodian TEXT NOT NULL,
  ts        TEXT NOT NULL,
  PRIMARY KEY (unit, v)
);
-- unit_cutoffs: the cutoffs those versions record, by writer: under a version older than `v`, `writer` counts up to
-- `upto` (attachment A §4 step 3).
CREATE TABLE unit_cutoffs (
  unit   TEXT NOT NULL,
  writer TEXT NOT NULL,
  upto   INTEGER NOT NULL,
  v      INTEGER NOT NULL,
  PRIMARY KEY (unit, writer, v)
);
-- unit_share: how this computer reaches a shared unit's box (the store resource standing for it), where the book
-- stands on this person's shelf, and the snapshot the copy was built from (`base`, rebuilt from when something
-- taken turns out not to count, D744). This computer's own.
CREATE TABLE unit_share (
  unit      TEXT PRIMARY KEY,
  store     TEXT,
  label     TEXT NOT NULL DEFAULT '',
  parent    TEXT,
  base      BLOB,
  custodian TEXT NOT NULL DEFAULT '',
  sent      INTEGER NOT NULL DEFAULT 0,
  joined_at INTEGER NOT NULL,
  left_at   INTEGER
);
-- share_signers: who signed a writer's files in a shared box (attachment A §8): the person, the device and, signed in
-- an organisation's name, the organisation and the membership's title. This computer's own.
CREATE TABLE share_signers (
  unit   TEXT NOT NULL,
  writer TEXT NOT NULL,
  person TEXT NOT NULL,
  device TEXT NOT NULL,
  org    TEXT,
  title  TEXT,
  PRIMARY KEY (unit, writer)
);
-- An entry of a shared unit names the members version it was written under (`mv`, its number here), and one that
-- does not count is kept for the chain but marked (attachment A §4: `refused` with the code).
ALTER TABLE journal ADD COLUMN mv INTEGER;
ALTER TABLE journal ADD COLUMN refused TEXT;
-- submits: what this device handed the host of a master copy (attachment B §3): the proposal it belongs to, the item,
-- and what became of it (`draft`, `submitted`, `posted`, `returned`, with the receipt).
CREATE TABLE submits (
  unit     TEXT NOT NULL,
  writer   TEXT NOT NULL,
  seq      INTEGER NOT NULL,
  proposal TEXT NOT NULL,
  op       TEXT NOT NULL,
  chain    INTEGER,
  status   TEXT NOT NULL,
  back     TEXT,
  at       INTEGER NOT NULL,
  PRIMARY KEY (unit, writer, seq)
);
-- posted: on the host, every item done (attachment B §4.1): once only, written in the same transaction as its entries.
CREATE TABLE posted (
  unit    TEXT NOT NULL,
  writer  TEXT NOT NULL,
  seq     INTEGER NOT NULL,
  result  TEXT NOT NULL,
  item    TEXT NOT NULL,
  receipt INTEGER,
  at      INTEGER NOT NULL,
  PRIMARY KEY (unit, writer, seq)
);
