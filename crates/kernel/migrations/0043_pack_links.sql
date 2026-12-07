-- 0043: D825 (docs/blueprint/stages/3-package-references.md §4.3). What an imported package said its references point
-- to, kept (and synced as `aux` `links` / `linkGuess`) so that taking it on another computer, or building `refs` again,
-- connects them the same way: by id, then by name inside the same copy, then (only if the reader chose) by name anywhere.
--   pack_links:   a row's `[[text]]` → the target id the package named; `root` is the import it came with (a copy's
--                 root, a starter's new root, a letter's root).
--   pack_targets: what a target outside the package is (its name; `place` the JSON of `in` in spec §9.2).
--   pack_roots:   per import, whether the reader lets references that cannot be found be looked up by name (default no).
CREATE TABLE pack_links (
  resource_id TEXT NOT NULL,
  text        TEXT NOT NULL,
  target_id   TEXT NOT NULL,
  root        TEXT NOT NULL,
  PRIMARY KEY (resource_id, text)
);
CREATE INDEX pack_links_target ON pack_links (target_id);
CREATE INDEX pack_links_root ON pack_links (root);
CREATE TABLE pack_targets (
  id    TEXT PRIMARY KEY,
  name  TEXT NOT NULL,
  place TEXT
);
CREATE TABLE pack_roots (
  root  TEXT PRIMARY KEY,
  guess INTEGER NOT NULL DEFAULT 0
);
