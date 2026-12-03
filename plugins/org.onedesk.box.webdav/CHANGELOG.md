# Changelog

## 0.2.0

- Stage 6 §6.3 (D572): a second kind, the mailbox — the same place kept the same way, shared with the people
  one writes to (each has a slot; the kernel's mail module decides what goes where). Its own page. The sync box is
  unchanged.

## 0.1.0

- First version (stage 5 §7.4): a sync box at a WebDAV address. Implements `onedesk.store/1`; contents move with `host.transfer`, new files are put with `If-None-Match: *`.
