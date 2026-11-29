-- 0024 (stage 4 §17.2): an ordinary save no longer scrubs the old search entry from the FTS5 segments; it is only
-- marked deleted. Scrubbing made saving a long page take a third of a second (baseline §7), and the old text is in
-- the history anyway. Permanent deletion still merges the whole index ('optimize'), which drops every deleted
-- entry, and freed pages are zeroed (secure_delete), so D283 holds: nothing of a purged resource stays in the file.
INSERT INTO search (search, rank) VALUES ('secure-delete', 0);
