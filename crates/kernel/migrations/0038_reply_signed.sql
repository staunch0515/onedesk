-- 0038: stage 6 §11.3 (共-17, D581). A reply as its sender signed it (the signed package, hex), so a routing can
-- pass it on to the next person, who checks it. NULL for replies before it.
ALTER TABLE letter_replies ADD COLUMN signed TEXT;
