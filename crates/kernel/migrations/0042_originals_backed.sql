-- 0042: D832 (7-0 §6.2). An original kept later than the thing it is of: a stamp's base written for a stamp put on
-- before originals were kept (补底). Its `at` is the day it was kept, never the stamp's own time; `backed` says so,
-- so a page shows its proof as "there by that day (backed)", not as proven when signed. The bytes are the same as a
-- base kept at the time would have been.
ALTER TABLE originals ADD COLUMN backed INTEGER NOT NULL DEFAULT 0;
