-- 0036: stage 6 §7 (共-7, 共-11, D573). What a letter says beside its pages and tasks, as JSON: the pages to keep with
-- their facts and readable text (`kept`), whether the sender asked to be told it arrived (`receipt`), and the stamps
-- of its pages as the issuer has them (`stamps`). NULL for letters before it.
ALTER TABLE letters ADD COLUMN extra_json TEXT;
