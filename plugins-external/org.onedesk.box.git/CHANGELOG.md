# Changelog

## 0.3.1

- The mirror now really clears what it wrote last time: it read its list of files wrongly (the host answers a file
  with its text inside, not the bare text), so a page taken out of the book stayed in the folder.

## 0.3.0

- Stage 6 §12.4 (同-2, D583): a third kind, the readable mirror. Pick a book and a folder; “Write out” clears what it
  wrote there last time (listed in `.onedesk-mirror.json`), writes the book as Markdown with its pictures (the book's
  own export, handed over), each resource's raw data as `data/<id>.json` (keys in order, indented: a changed field is a
  changed line), a program book's source files under `source/`; then, as the page says, only that, or a commit
  (““Maths” edition 2 · written out 2026-12-20 14:00”), or a commit and a push. A folder that is not a git repository
  yet: it asks first. Hidden answers, values marked not to keep and other people's copies are never written; the
  result says how many were left out. New permissions: files in a granted folder, reading the book you pick
  (`requires.snapshot`), what pages show (`contents`); it uses the book interface and depends on the book plugin.

## 0.2.0

- Stage 6 §6.3 (D572): a second kind, the mailbox — the same place kept the same way, shared with the people
  one writes to (each has a slot; the kernel's mail module decides what goes where). Its own page. The sync box is
  unchanged.

## 0.1.0

- First version (stage 5 §7.4, 同-1): a sync box in a git repository. A clone in the plugin's own folder; a new file is added, committed and pushed (pulled and pushed again when another computer pushed first).
