#!/bin/sh
# zig as the C compiler for x86_64 Linux (stage 4 §16.4). The `cc` crate adds its own `--target=<Rust triple>`,
# which zig does not read: drop it and give zig's own.
for a in "$@"; do
  shift
  case "$a" in --target=*) ;; *) set -- "$@" "$a" ;; esac
done
exec zig cc -target x86_64-linux-gnu "$@"
