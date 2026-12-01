-- 0032: stage 5 §7, §10, §12 (同-23 to 同-27, 同-43). What this copy keeps about the sync box. All of it is this
-- copy's own (stage 5 §20.1): the book keys come from the box and are kept sealed with this workspace's keyring key,
-- which is in the keychain (原-24); the rest is how far the box and the other copies are.

-- A unit's book key of one epoch, as one device issued it (two devices may issue the same epoch, stage 5 §10.2).
CREATE TABLE unit_keys (
  unit   TEXT NOT NULL,
  epoch  INTEGER NOT NULL,
  issuer TEXT NOT NULL,
  sealed BLOB NOT NULL,
  since  INTEGER NOT NULL,
  PRIMARY KEY (unit, epoch, issuer)
);

-- Another copy (writer) seen in the box: its device, when it last wrote its tips, whether it is away (同-26), and
-- the last number of its chains this copy takes once its device is revoked (`cutoff`, JSON unit → number).
CREATE TABLE peers (
  writer    TEXT PRIMARY KEY,
  device    TEXT NOT NULL,
  last_tips INTEGER,
  away      INTEGER NOT NULL DEFAULT 0,
  cutoff    TEXT
);

-- How far every other copy has taken each writer of each unit (their `seen` files).
CREATE TABLE peer_seen (
  writer     TEXT NOT NULL,
  unit       TEXT NOT NULL,
  of_writer  TEXT NOT NULL,
  upto       INTEGER NOT NULL,
  PRIMARY KEY (writer, unit, of_writer)
);

-- Each unit's state here: how far this copy's own entries are in the box, when it last took part in a round, the
-- newest snapshot in the box, and the self-check (the vector and digest written, a mismatch found).
CREATE TABLE unit_sync (
  unit      TEXT PRIMARY KEY,
  sent_to   INTEGER NOT NULL DEFAULT 0,
  synced_at INTEGER,
  snapshot  TEXT,
  vector    TEXT,
  digest    TEXT,
  mismatch  TEXT
);
