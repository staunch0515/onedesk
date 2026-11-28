#!/bin/sh
# Stage 2 (design §8.5): the identity registry on this Mac, for trying identities out. OneDesk reaches it at
# http://127.0.0.1:47830 (the default; another address: ONEDESK_REGISTRY). Its data: ~/Library/Application Support/onedesk-registry.
# Stop it with Ctrl-C.
set -e
cd "$(dirname "$0")/.."
: "${CARGO_TARGET_DIR:=$HOME/Library/Caches/onedesk-target}"
export CARGO_TARGET_DIR
cargo build -q -p onedesk-registry
exec "$CARGO_TARGET_DIR/debug/onedesk-registry" --data "$HOME/Library/Application Support/onedesk-registry" --listen 127.0.0.1:47830
