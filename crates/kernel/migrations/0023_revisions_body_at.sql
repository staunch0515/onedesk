-- 0023 (stage 4 §17.3): a revision that did not change the body stores its snapshot without it; `body_at` is the
-- revision whose snapshot holds the body (always one that stores it). Existing rows keep their full snapshots.
-- Every reader goes through `history::snapshot_at` / `history::with_body`.
ALTER TABLE revisions ADD COLUMN body_at INTEGER;
