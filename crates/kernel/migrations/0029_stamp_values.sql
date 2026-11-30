-- 0029: stage 4 §12.9 (step 7). What a stamp fixed: each register's value at the first stamp, so a change another
-- copy made without having seen the stamp does not change the stamped content on any copy (it waits as a proposal);
-- the values go when the last stamp is taken off. Synced (it comes with the stamp's side record).

CREATE TABLE stamp_values (resource_id TEXT NOT NULL, field TEXT NOT NULL, value TEXT NOT NULL, PRIMARY KEY (resource_id, field));

-- The stamps already there fixed what the resources hold now.
INSERT INTO stamp_values (resource_id, field, value)
SELECT DISTINCT s.resource_id, 'name', json_quote(r.name) FROM stamps s JOIN resources r ON r.id = s.resource_id;
INSERT INTO stamp_values (resource_id, field, value)
SELECT DISTINCT s.resource_id, 'description', json_quote(r.description) FROM stamps s JOIN resources r ON r.id = s.resource_id;
INSERT INTO stamp_values (resource_id, field, value)
SELECT DISTINCT s.resource_id, 'tags', r.tags FROM stamps s JOIN resources r ON r.id = s.resource_id;
INSERT INTO stamp_values (resource_id, field, value)
SELECT DISTINCT s.resource_id, 'body.' || b.key, CASE b.type WHEN 'object' THEN b.value WHEN 'array' THEN b.value WHEN 'true' THEN 'true' WHEN 'false' THEN 'false' WHEN 'null' THEN 'null' ELSE json_quote(b.value) END
FROM stamps s JOIN resources r ON r.id = s.resource_id, json_each(r.body) b
WHERE b.key <> 'params';
