-- 0041: 7-0 §8.4 (D631). Whom this person takes as a witness besides themself and the contacts they checked: a
-- registry (`postmark`, by its public key) or a time-stamp service (`rfc3161`, by the SHA-256 of its certificate);
-- and, with `trusted = 0`, someone taken off the list (a checked contact no longer taken as a witness). Synced (aux
-- trust): the person's list, on every computer.
CREATE TABLE witness_trust (
    key TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    name TEXT NOT NULL DEFAULT '',
    trusted INTEGER NOT NULL,
    at INTEGER NOT NULL
);
