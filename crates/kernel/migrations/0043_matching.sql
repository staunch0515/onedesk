-- 0043: stage 6.5 (docs/blueprint/stages/6-5-matching.md §15.1, D708–D711). Matching and push.
-- letters_pending: a letter a stranger (no one in the contacts) put into this person's mailbox slot, waiting for the
-- user to take it, decline it or block its sender (§8.2, D699). Only its outside is read: who, the subject, how many
-- tasks; the file is kept as it came. This device's own (letters through a mailbox are taken on one device).
CREATE TABLE letters_pending (
  id        TEXT PRIMARY KEY,
  mailbox   TEXT NOT NULL,
  from_root TEXT NOT NULL,
  from_key  TEXT NOT NULL,
  from_name TEXT NOT NULL,
  card      TEXT,
  subject   TEXT NOT NULL,
  tasks     INTEGER NOT NULL,
  at        INTEGER NOT NULL,
  bytes     BLOB NOT NULL
);
-- ballots_issued: whom a call's sender gave a blank ballot (one each, §9.3, D703); ballots_used: the ballots a reply
-- came with (by mark), so a second reply with the same one is refused. Both go to this person's other computers.
CREATE TABLE ballots_issued (
  letter TEXT NOT NULL,
  person TEXT NOT NULL,
  at     INTEGER NOT NULL,
  PRIMARY KEY (letter, person)
);
CREATE TABLE ballots_used (
  letter TEXT NOT NULL,
  mark   TEXT NOT NULL,
  at     INTEGER NOT NULL,
  PRIMARY KEY (letter, mark)
);
-- ballot_mine: on the answering side, a call's ballot this device asked for (`asked`), got (`ready`, `sig` the
-- finished stamp), was refused (`refused`, why) or used (`used`); `pending` the answer waiting for it (§9.3). The
-- one-time key and the blinding are in the keychain, on this device only.
CREATE TABLE ballot_mine (
  letter  TEXT PRIMARY KEY,
  state   TEXT NOT NULL,
  at      INTEGER NOT NULL,
  sig     TEXT,
  refused TEXT,
  pending TEXT
);
-- An anonymous reply waits here until its time (§9.5, "晚一点投"): written into the mailbox not before `send_at`.
ALTER TABLE post_sent ADD COLUMN send_at INTEGER;
