#!/bin/sh
# Stage 4 §16.4 (核-5): the kernel builds with only its core, for Linux and for iOS.
#  - core only: compile and run its tests;
#  - Linux: `server` with `network` (rustls, D538, D820; its tests too), plus the worker and the main process (the web version's host
#    runs them there), with zig as the C compiler; skipped with a note when zig or the Rust target is missing;
#  - iOS: `phone`; needs Xcode, skipped with a note without it.
set -e
cd "$(dirname "$0")/.."

echo "== 只有核心：编译"
cargo check -p onedesk-kernel --no-default-features --all-targets
echo "== 只有核心：测试"
cargo test -p onedesk-kernel --no-default-features

LINUX=x86_64-unknown-linux-gnu
if ! command -v zig >/dev/null 2>&1; then
  echo "== Linux：没检查：缺 zig"
elif ! rustup target list --installed 2>/dev/null | grep -qx "$LINUX"; then
  echo "== Linux：没检查：缺 Rust 编译目标（rustup target add $LINUX）"
else
  echo "== Linux（server，带 network）"
  export CC_x86_64_unknown_linux_gnu="$PWD/scripts/zig-cc-linux.sh" AR_x86_64_unknown_linux_gnu="$PWD/scripts/zig-ar.sh"
  cargo check -p onedesk-kernel --target "$LINUX" --no-default-features --features server,collate --all-targets
  echo "== Linux：工作进程和主进程（网页版的主机）"
  cargo check -p onedesk-worker -p onedesk-host --target "$LINUX" --all-targets
fi

IOS=aarch64-apple-ios
# Xcode may be installed while the system still points at the Command Line Tools (no iOS SDK there): use it directly.
if ! xcrun --sdk iphoneos --show-sdk-path >/dev/null 2>&1 && [ -d /Applications/Xcode.app/Contents/Developer ]; then
  export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
fi
if ! xcrun --sdk iphoneos --show-sdk-path >/dev/null 2>&1; then
  echo "== iOS：没检查：缺 Xcode"
elif ! rustup target list --installed 2>/dev/null | grep -qx "$IOS"; then
  echo "== iOS：没检查：缺 Rust 编译目标（rustup target add $IOS）"
else
  echo "== iOS（phone）"
  # rquickjs generates its C bindings for iOS with bindgen, which needs Xcode's libclang (D540).
  LIBCLANG_PATH="$(dirname "$(xcrun -f clang)")/../lib" \
    cargo check -p onedesk-kernel --target "$IOS" --no-default-features --features phone
fi
