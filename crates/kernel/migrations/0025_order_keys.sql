-- 0025: stage 4 §11 (同-17). Siblings are ordered by an order key instead of a number: moving a page changes only
-- its own key, never its siblings' (which two devices would both rewrite). The key of the old number n is
-- c + n in three base-62 digits (`order_key::nth`, c000 … czzz), so the order is exactly what it was — equal
-- numbers (a restored page and the one that took its place) stay equal and sort by id, as before: the new index is
-- (…, ord, id). The positions in package files map onto the same keys.

ALTER TABLE resources ADD COLUMN ord TEXT NOT NULL DEFAULT 'a0';

UPDATE resources SET ord = 'c'
  || substr('0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz', min(max(pos, 0), 238327) / 3844 + 1, 1)
  || substr('0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz', (min(max(pos, 0), 238327) / 62) % 62 + 1, 1)
  || substr('0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz', min(max(pos, 0), 238327) % 62 + 1, 1);

DROP INDEX resources_tree_parent;
CREATE INDEX resources_tree_parent_ord ON resources (tree, parent_id, ord, id);
ALTER TABLE resources DROP COLUMN pos;
