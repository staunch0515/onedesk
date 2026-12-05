-- 0039: before stage 7 (7-0 §6, D600). Originals: the signed bytes of a letter, reply or proposal as it was received
-- (after its envelope was opened) or sent, kept unchanged as a file (`blob`, by its SHA-256, which is also `digest`).
-- `what`: letter-in, letter-out, reply-in, reply-out, proposal-in, proposal-out; `ref`: the resource it is about (the
-- letter, the proposal); `unit`: the sync unit it goes with (aux original). Not deleted with the resource, not even
-- when the trash is emptied (7-0 §6.4).
CREATE TABLE originals (
    digest TEXT NOT NULL,
    what TEXT NOT NULL,
    ref TEXT,
    at INTEGER NOT NULL,
    blob TEXT NOT NULL,
    size INTEGER NOT NULL DEFAULT 0,
    unit TEXT,
    PRIMARY KEY (digest, what)
);
CREATE INDEX originals_ref ON originals (ref);
CREATE INDEX originals_unit ON originals (unit);
