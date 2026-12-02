#!/bin/sh
# Stage 4.5 (a7): the web host's install package, built on Linux (the machine's own architecture):
#   dist/server/onedesk-server-<version>-linux-<arch>.tar.gz
# holding onedesk-server, onedesk-worker, onedesk-registry, the shell (web/), the built-in plugins, install.sh, the
# systemd units, the reverse proxy samples and the manual (docs/manual/server.md). Needs cargo, Node 22 and pnpm
# (`pnpm install` done). The programs need the glibc of the machine they were built on or newer: build on the oldest
# system you install on (Debian 12 → Debian 12, Ubuntu 24.04 and later; Debian 11 → also Ubuntu 22.04).
#
# --cross x86_64 | aarch64: from the Mac (or any machine), with zig as the C compiler and linker, against glibc 2.31
# (Debian 11, Ubuntu 20.04 and later). Needs zig and `rustup target add <arch>-unknown-linux-gnu`. The programs are
# not run here: try them on the server (or in a Linux container of that architecture) before handing them over.
set -eu
cd "$(dirname "$0")/.."

cross=""
[ "${1:-}" = --cross ] && cross="${2:?--cross x86_64 or aarch64}"
if [ -z "$cross" ] && [ "$(uname -s)" != Linux ]; then
  echo "build-server-linux.sh: run it on Linux, or with --cross x86_64 (docs/manual/server.md, 安装包)" >&2
  exit 1
fi

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
tgt="${CARGO_TARGET_DIR:-target}"
if [ -n "$cross" ]; then
  case "$cross" in x86_64 | aarch64) ;; *) echo "build-server-linux.sh: --cross x86_64 or aarch64" >&2; exit 1 ;; esac
  arch="$cross"
  triple="$arch-unknown-linux-gnu"
  glibc=2.31
  zcc="$PWD/$tgt/zig-cc-$arch-linux-gnu.$glibc.sh"
  case "$tgt" in /*) zcc="$tgt/zig-cc-$arch-linux-gnu.$glibc.sh" ;; esac
  mkdir -p "$(dirname "$zcc")"
  # The cc crate adds its own --target=<Rust triple>, which zig does not read: drop it and give zig's own.
  printf '#!/bin/sh\nfor a in "$@"; do shift; case "$a" in --target=*) ;; *) set -- "$@" "$a" ;; esac; done\nexec zig cc -target %s-linux-gnu.%s "$@"\n' "$arch" "$glibc" > "$zcc"
  chmod +x "$zcc"
  upper="$(echo "$triple" | tr 'a-z-' 'A-Z_')"
  lower="$(echo "$triple" | tr '-' '_')"
  export "CC_$lower=$zcc" "AR_$lower=$PWD/scripts/zig-ar.sh" "CARGO_TARGET_${upper}_LINKER=$zcc"
  bin="$tgt/$triple/release"
  set -- --target "$triple"
else
  arch="$(uname -m)"
  glibc="$(ldd --version 2>/dev/null | head -1 | sed 's/.* //')"
  bin="$tgt/release"
  set --
fi
name="onedesk-server-$version-linux-$arch"
# Put together in a temporary folder on the system disk (an exFAT disk ignores file modes), packed into dist/server/.
stage="$(mktemp -d "${TMPDIR:-/tmp}/onedesk-server.XXXXXX")"
trap 'rm -rf "$stage"' EXIT
out="$stage/$name"
mkdir -p dist/server
pkg="$PWD/dist/server/$name.tar.gz"

echo "== programs (release, $arch)"
# (--bin would also filter the other packages' programs out: two calls.)
cargo build --release "$@" -p onedesk-host --bin onedesk-server
cargo build --release "$@" -p onedesk-worker -p onedesk-registry

rm -f "$pkg" "$pkg.sha256"
mkdir -p "$out/deploy"
for b in onedesk-server onedesk-worker onedesk-registry; do
  cp "$bin/$b" "$out/$b"
  [ -z "$cross" ] && strip "$out/$b" 2>/dev/null || true
done

echo "== shell (web/)"
pnpm exec vite build --outDir "$out/web" --emptyOutDir --logLevel warn

echo "== built-in plugins"
mkdir -p "$out/plugins"
for dir in plugins/*/; do
  id="$(basename "$dir")"
  case "$id" in _* | ._*) continue ;; esac
  [ -f "$dir/manifest.json" ] || continue
  (cd "$dir" && find . -type f ! -name '*.test.*' ! -name '.DS_Store' ! -name '._*') | while read -r f; do
    mkdir -p "$out/plugins/$id/$(dirname "$f")"
    cp "$dir/$f" "$out/plugins/$id/$f"
  done
done
[ -f plugins/retired.json ] && cp plugins/retired.json "$out/plugins/retired.json"

echo "== install.sh, services, proxy samples, manual"
install -m 0755 deploy/linux/install.sh "$out/install.sh"
for f in onedesk.service onedesk-registry.service Caddyfile.example nginx.conf.example; do
  cp "deploy/linux/$f" "$out/deploy/$f"
done
cp docs/manual/server.md "$out/MANUAL.md"
printf 'version=%s\narch=%s\nglibc=%s\nbuilt=%s\ncommit=%s\n' "$version" "$arch" "$glibc" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  "${ONEDESK_COMMIT:-$(git rev-parse --short HEAD 2>/dev/null || echo unknown)}" > "$out/VERSION"

# Copies from an exFAT disk come with odd modes: everything readable, only programs runnable.
find "$out" -type d -exec chmod 0755 {} +
find "$out" -type f -exec chmod 0644 {} +
chmod 0755 "$out/install.sh" "$out/onedesk-server" "$out/onedesk-worker" "$out/onedesk-registry"

# Owned by root in the package; no macOS extras (._* files, extended attributes).
if tar --version 2>/dev/null | grep -q GNU; then
  tar -C "$stage" --owner=0 --group=0 -czf "$pkg" "$name"
else
  COPYFILE_DISABLE=1 tar -C "$stage" --uid 0 --gid 0 --no-xattrs --exclude '._*' -czf "$pkg" "$name"
fi
if command -v sha256sum >/dev/null 2>&1; then
  (cd dist/server && sha256sum "$name.tar.gz" > "$name.tar.gz.sha256")
else
  (cd dist/server && shasum -a 256 "$name.tar.gz" > "$name.tar.gz.sha256")
fi
echo "== dist/server/$name.tar.gz ($(du -h "$pkg" | cut -f1))"
