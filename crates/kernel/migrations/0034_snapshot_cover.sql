-- 0034: stage 5 §25.12. A snapshot's rows already hold what the entries of other units did to them, as far as the
-- copy that wrote it had those units. Those entries still come later (they are past this copy's progress in their
-- own unit) and must not be put on the rows again. `snapshot_rows`: the rows taken from a unit's snapshot;
-- `snapshot_cover`: how far that snapshot had each writer of each other unit. A row goes once this copy has every
-- one of those entries. A row whose registers came from two snapshots (a new copy joining, §25.12) has both: an
-- entry is left out only when every one of them had it.
CREATE TABLE snapshot_rows (
  resource_id TEXT NOT NULL,
  unit        TEXT NOT NULL,
  PRIMARY KEY (resource_id, unit)
);
CREATE TABLE snapshot_cover (
  unit   TEXT NOT NULL,
  other  TEXT NOT NULL,
  writer TEXT NOT NULL,
  upto   INTEGER NOT NULL,
  PRIMARY KEY (unit, other, writer)
);
