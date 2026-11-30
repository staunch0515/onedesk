-- 0026: stage 4 §8 (同-5 to 同-8). Every resource belongs to a sync unit: the outermost resource above it (or
-- itself) whose kind was a unit root when it was made (a book), else the workspace. `unit_root` is fixed when the
-- resource is made and syncs with it, so units do not depend on which plugin versions a device has; NULL = not
-- filled yet (the kernel fills the existing rows from the kind rules at its first start, meta `units_built`).
-- `unit` is derived (the unit's id), kept up to date on create and move. `visibility` (0001) was never used (核-18).

ALTER TABLE resources ADD COLUMN unit_root INTEGER;
ALTER TABLE resources ADD COLUMN unit TEXT;
CREATE INDEX resources_unit ON resources (unit);
ALTER TABLE resources DROP COLUMN visibility;
