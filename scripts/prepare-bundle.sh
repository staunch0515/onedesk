#!/bin/sh
# Prepares what the Tauri bundle needs beside the interface (macOS):
#   - onedesk-mcp as a sidecar too (round 19): src-tauri/binaries/onedesk-mcp-<target triple>
#   - the worker as a sidecar: src-tauri/binaries/onedesk-worker-<target triple>  (externalBin)
#   - the built-in plugins as resources: target/bundle-inputs/plugins/<id>/…       (no tests, no _testing)
# Usage: scripts/prepare-bundle.sh [release|debug]   (default release). Run from anywhere.
# ONEDESK_BUNDLE_TARGET=universal-apple-darwin (set by `scripts/build-app.sh --universal`): the sidecars are built for
# Apple silicon and Intel and joined with lipo, so one app runs on both.
set -eu
cd "$(dirname "$0")/.."
profile="${1:-release}"
# CARGO_TARGET_DIR (a shared target folder) wins over ./target; everything below is relative to it.
tgt="${CARGO_TARGET_DIR:-target}"
triple="$(rustc -vV | sed -n 's/^host: //p')"
flag=""
[ "$profile" = release ] && flag="--release"
mkdir -p src-tauri/binaries
if [ "${ONEDESK_BUNDLE_TARGET:-}" = universal-apple-darwin ]; then
  triple=universal-apple-darwin
  for t in aarch64-apple-darwin x86_64-apple-darwin; do
    cargo build $flag --target "$t" -p onedesk-worker -p onedesk-mcp
  done
  for b in onedesk-worker onedesk-mcp; do
    lipo -create -output "src-tauri/binaries/$b-$triple" "$tgt/aarch64-apple-darwin/$profile/$b" "$tgt/x86_64-apple-darwin/$profile/$b"
  done
else
  cargo build $flag -p onedesk-worker -p onedesk-mcp
  cp "$tgt/$profile/onedesk-worker" "src-tauri/binaries/onedesk-worker-$triple"
  cp "$tgt/$profile/onedesk-mcp" "src-tauri/binaries/onedesk-mcp-$triple"
fi
rm -rf "$tgt/bundle-inputs/plugins"
mkdir -p "$tgt/bundle-inputs/plugins"
for dir in plugins/*/; do
  name="$(basename "$dir")"
  case "$name" in _*) continue ;; esac
  [ -f "$dir/manifest.json" ] || continue
  mkdir -p "$tgt/bundle-inputs/plugins/$name"
  out="$tgt/bundle-inputs/plugins/$name"
  case "$out" in /*) ;; *) out="$PWD/$out" ;; esac
  (cd "$dir" && find . -type f ! -name '*.test.*' ! -name '.DS_Store' | while read -r f; do
    mkdir -p "$out/$(dirname "$f")"
    cp "$f" "$out/$f"
  done)
done
# Stage 3: the versions that no longer come with OneDesk (the main process takes them out of the plugins folder).
[ -f plugins/retired.json ] && cp plugins/retired.json "$tgt/bundle-inputs/plugins/retired.json"
echo "bundle inputs ready ($profile, $triple)"
