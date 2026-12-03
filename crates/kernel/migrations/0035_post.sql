-- 0035: stage 6 §6.7 (共-14a, D572). Mailboxes. Both tables are this device's own (never in the journal):
-- post_sent: the letters written here to go through a mailbox — the sealed bytes until a round has written them into
-- the recipient's slot, then when the recipient took them (the file is removed then) and whether the sender was told
-- that one was not taken for a week. post_seen: the files of this person's slot handled here, and how.
CREATE TABLE post_sent (
  mailbox        TEXT NOT NULL,
  name           TEXT NOT NULL,
  recipient      TEXT NOT NULL,
  recipient_name TEXT NOT NULL,
  letter         TEXT NOT NULL,
  bytes          BLOB,
  at             INTEGER NOT NULL,
  written        INTEGER,
  taken          INTEGER,
  warned         INTEGER,
  PRIMARY KEY (mailbox, name)
);
CREATE TABLE post_seen (
  mailbox TEXT NOT NULL,
  name    TEXT NOT NULL,
  at      INTEGER NOT NULL,
  outcome TEXT NOT NULL,
  PRIMARY KEY (mailbox, name)
);
