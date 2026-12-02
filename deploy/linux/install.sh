#!/bin/sh
# Installs (or upgrades) the OneDesk web host from this package, on Linux, as root. See MANUAL.md, "第一次架设".
#
#   sudo ./install.sh --address desk.example.com --name "某某单位的 OneDesk" --admin "信息部 张三" \
#        [--registry https://… | --registry here] [--listen 127.0.0.1:8470] [--prefix /opt/onedesk] [--data /srv/onedesk]
#        [--no-systemd] [--no-start]
#   sudo ./install.sh                       # upgrade: new programs, the settings and everyone's data stay
#
# What it does:
#   1. the system account `onedesk` (no login, no home of its own);
#   2. the programs, plugins and shell in --prefix (root's, read only for everyone else); the ones before stay in
#      <prefix>.previous until the next upgrade;
#   3. the data folder --data (0700, only `onedesk`) and, the first time, its server.json (https://<address>);
#   4. with --registry here: the identity registry on this machine too (127.0.0.1:47830, data in <data>-registry),
#      reached by the computers at https://<address>/registry;
#   5. the systemd service(s), started (not where there is no systemd: it says how to start it by hand);
#   6. the reverse proxy samples with the address filled in, in <prefix>/examples/.
set -eu

here="$(cd "$(dirname "$0")" && pwd)"
address=""
name=""
admin=""
registry=""
listen="127.0.0.1:8470"
prefix="/opt/onedesk"
data="/srv/onedesk"
systemd=auto
start=yes

die() {
  echo "install.sh: $*" >&2
  exit 1
}

while [ $# -gt 0 ]; do
  case "$1" in
    --address) address="${2:-}"; shift 2 ;;
    --name) name="${2:-}"; shift 2 ;;
    --admin) admin="${2:-}"; shift 2 ;;
    --registry) registry="${2:-}"; shift 2 ;;
    --listen) listen="${2:-}"; shift 2 ;;
    --prefix) prefix="${2:-}"; shift 2 ;;
    --data) data="${2:-}"; shift 2 ;;
    --no-systemd) systemd=no; shift ;;
    --no-start) start=no; shift ;;
    -h | --help) sed -n '2,20p' "$0"; exit 0 ;;
    *) die "unknown argument $1 (--help)" ;;
  esac
done

[ "$(uname -s)" = Linux ] || die "this package is for Linux"
[ "$(id -u)" = 0 ] || die "run it as root (sudo ./install.sh …)"
command -v runuser >/dev/null 2>&1 || die "runuser is missing (util-linux)"
[ -x "$here/onedesk-server" ] && [ -x "$here/onedesk-worker" ] && [ -d "$here/web" ] && [ -d "$here/plugins" ] || die "run it from the unpacked package"
arch="$(sed -n 's/^arch=//p' "$here/VERSION")"
[ "$arch" = "$(uname -m)" ] || die "this package is for $arch, this machine is $(uname -m)"
case "$prefix$data" in *" "*) die "--prefix and --data must not contain spaces" ;; esac
case "$prefix" in /*) ;; *) die "--prefix must be a full path" ;; esac
case "$data" in /*) ;; *) die "--data must be a full path" ;; esac
address="${address#https://}"
address="${address%%/*}"
if [ ! -f "$data/server.json" ]; then
  [ -n "$address" ] || die "the first time: --address desk.<main domain> (the address people open)"
  [ -n "$admin" ] || die "the first time: --admin \"who manages this host\" (shown on the sign-in page)"
fi
if [ "$systemd" = auto ]; then
  if [ -d /run/systemd/system ]; then systemd=yes; else systemd=no; fi
fi

version="$(sed -n 's/^version=//p' "$here/VERSION")"
echo "== OneDesk web host $version ($arch)"

# 1. The account.
if ! id onedesk >/dev/null 2>&1; then
  useradd --system --user-group --home-dir "$data" --no-create-home --shell /usr/sbin/nologin onedesk
  echo "   account onedesk created"
fi

# 2. The programs. Stopped while they are swapped.
running=no
reg_running=no
if [ "$systemd" = yes ] && systemctl is-active --quiet onedesk 2>/dev/null; then
  running=yes
  systemctl stop onedesk
fi
if [ "$systemd" = yes ] && systemctl is-active --quiet onedesk-registry 2>/dev/null; then
  reg_running=yes
  systemctl stop onedesk-registry
fi
rm -rf "$prefix.new"
mkdir -p "$prefix.new"
for f in onedesk-server onedesk-worker onedesk-registry; do
  [ -f "$here/$f" ] && install -m 0755 "$here/$f" "$prefix.new/$f"
done
cp -R "$here/web" "$here/plugins" "$prefix.new/"
mkdir -p "$prefix.new/examples"
cp "$here/VERSION" "$here/MANUAL.md" "$prefix.new/" 2>/dev/null || true
chown -R root:root "$prefix.new"
chmod -R u=rwX,go=rX "$prefix.new"
if [ -d "$prefix" ]; then
  rm -rf "$prefix.previous"
  mv "$prefix" "$prefix.previous"
fi
mv "$prefix.new" "$prefix"
echo "   programs in $prefix"

# 3. The data folder and its settings (only the first time; an upgrade keeps them).
install -d -o onedesk -g onedesk -m 0700 "$data"
as_onedesk() { runuser -u onedesk -- "$@"; }
regurl="$registry"
[ "$registry" = here ] && regurl="http://127.0.0.1:47830"
if [ ! -f "$data/server.json" ]; then
  set -- init --data "$data" --origin "https://$address" --admin "$admin" --listen "$listen"
  [ -n "$name" ] && set -- "$@" --name "$name"
  [ -n "$regurl" ] && set -- "$@" --registry "$regurl"
  (umask 077 && as_onedesk "$prefix/onedesk-server" "$@") >/dev/null
  echo "   settings in $data/server.json (https://$address)"
else
  echo "   settings kept: $data/server.json (--address, --name, --admin, --registry, --listen not used: edit it)"
  [ -n "$address" ] || address="$(sed -n 's/.*"origin": *"https:\/\/\([^"/]*\).*/\1/p' "$data/server.json")"
fi

# 4. The identity registry on this machine (asked for now, or installed so before: its data folder is there).
reg_here=no
if [ "$registry" = here ] || [ -d "$data-registry" ]; then
  reg_here=yes
  [ -x "$prefix/onedesk-registry" ] || die "this package has no onedesk-registry"
  install -d -o onedesk -g onedesk -m 0700 "$data-registry"
fi

# 6. The proxy samples (before 5: they are needed whatever happens to the service).
for f in Caddyfile.example nginx.conf.example; do
  out="$prefix/examples/$(echo "$f" | sed 's/\.example$//; s/^nginx\.conf$/nginx-onedesk.conf/')"
  sed "s/@DOMAIN@/$address/g" "$here/deploy/$f" > "$out"
  chmod 0644 "$out"
done

# 5. The services.
if [ "$systemd" = yes ]; then
  fill() { sed "s#@PREFIX@#$prefix#g; s#@DATA@#$data#g; s#@REGDATA@#$data-registry#g; s#@DOMAIN@#$address#g" "$1"; }
  fill "$here/deploy/onedesk.service" > /etc/systemd/system/onedesk.service
  if [ "$reg_here" = yes ]; then
    fill "$here/deploy/onedesk-registry.service" > /etc/systemd/system/onedesk-registry.service
  fi
  systemctl daemon-reload
  if [ "$start" = yes ]; then
    if [ -f /etc/systemd/system/onedesk-registry.service ]; then
      systemctl enable onedesk-registry
      systemctl restart onedesk-registry
    fi
    systemctl enable onedesk
    systemctl restart onedesk
    i=0
    until as_onedesk "$prefix/onedesk-server" admin health --data "$data" >/dev/null 2>&1; do
      i=$((i + 1))
      if [ $i -ge 20 ]; then
        echo "   the service did not come up; see: journalctl -u onedesk -n 50" >&2
        exit 1
      fi
      sleep 1
    done
    echo "   service onedesk running"
  elif [ "$running" = yes ] || [ "$reg_running" = yes ]; then
    echo "   services stopped (--no-start): systemctl start onedesk-registry onedesk"
  fi
else
  echo "   no systemd here: start it by hand, after stopping the one running (and again after every restart of the machine):"
  [ "$reg_here" = yes ] && echo "     runuser -u onedesk -- sh -c 'umask 077; exec $prefix/onedesk-registry --data $data-registry --listen 127.0.0.1:47830' &"
  echo "     runuser -u onedesk -- sh -c 'umask 077; exec $prefix/onedesk-server serve --data $data' &"
fi

cat <<EOF

Done. Next:
  - the reverse proxy: $prefix/examples/Caddyfile or $prefix/examples/nginx-onedesk.conf (https://$address)
  - let someone in:    runuser -u onedesk -- $prefix/onedesk-server admin add <identity number> <name> --data $data
  - check:             curl -s https://$address/healthz   → {"ok":true}
EOF
if [ "$reg_here" = yes ]; then
  echo "  - the computers use the registry https://$address/registry"
fi
