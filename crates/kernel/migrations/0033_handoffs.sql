-- 0033: stage 5 §16 (同-22). Secrets handed to another device of the same person through the sync box: the files
-- this copy sent (removed once the other took them) and the ones it received (taken, or waiting for the user because
-- a different value is here). Never the value itself: that is only in the keychain and in the encrypted file.
CREATE TABLE handoffs (
  file   TEXT PRIMARY KEY,
  dir    TEXT NOT NULL,
  secret TEXT NOT NULL,
  device TEXT NOT NULL,
  at     INTEGER NOT NULL,
  done   INTEGER
);
