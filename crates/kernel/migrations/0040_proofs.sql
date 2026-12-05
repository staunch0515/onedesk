-- 0040: before stage 7 (7-0 §7, D620–D623). Proof records: a volume of originals, the root of its fingerprint tree and
-- the witnesses who signed that root (spec §26). `id`: the volume's id; `leaves`: JSON array of `{digest, what, ref}` in
-- tree order; `witnesses`: JSON array, added one by one later (the root does not change); `unit`: the workspace unit
-- it is synced with (aux proof). `proof_leaves` finds the volumes an original is in (derived from `leaves`).
CREATE TABLE proofs (
    id TEXT PRIMARY KEY,
    hash TEXT NOT NULL,
    root TEXT NOT NULL,
    made INTEGER NOT NULL,
    by TEXT NOT NULL,
    count INTEGER NOT NULL,
    leaves TEXT NOT NULL,
    witnesses TEXT NOT NULL DEFAULT '[]',
    unit TEXT,
    at INTEGER NOT NULL
);
CREATE INDEX proofs_made ON proofs (made);
CREATE TABLE proof_leaves (
    digest TEXT NOT NULL,
    proof TEXT NOT NULL,
    PRIMARY KEY (digest, proof)
);
