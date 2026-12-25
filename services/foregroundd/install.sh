#!/usr/bin/env bash
# Installs foregroundd: speed and priority for what is on the screen.
#   install.sh               from the PC: copies everything to the tablet and installs it there
#   install.sh --uninstall   from the PC: removes it again and puts all values back
#   install.sh --here [--uninstall]   on the tablet itself, or inside its image
# Safe to run again. No packages are installed. Nothing in the boot partitions is touched.
set -euo pipefail
X="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
if [ "${1:-}" != --here ]; then
  R="$(cd "$X/../../.." && pwd)"; D=/run/foreground-install; case "${1:-}" in ''|--uninstall) ;; *) echo "unknown option $1" >&2; exit 2;; esac
  [ -x "$X/out/bin/foregroundd" ] || "$X/build.sh"
  { echo "rm -rf $D; mkdir -p $D; cd $D; base64 -d <<'B' | tar xz"
    tar cz -C "$X" install.sh foreground.conf foregroundd.service system -C "$X/out/bin" foregroundd | base64; echo B
    echo "bash $D/install.sh --here ${1:-} </dev/null; r=\$?; rm -rf $D; exit \$r"; } | "$R/work/tr"
  exit
fi
[ "$(id -u)" = 0 ] || { echo "run as root" >&2; exit 1; }
live(){ [ -d /run/systemd/system ]; }
reload(){ live || return 0; systemctl daemon-reload; for u in $(loginctl list-users --no-legend | awk '$2=="ben"{print $2}'); do systemctl --user -M "$u@" daemon-reload || true; done; }
if [ "${2:-}" = --uninstall ]; then
  live && systemctl disable --now foregroundd.service 2>/dev/null || true
  rm -f /etc/systemd/system/graphical.target.wants/foregroundd.service /etc/systemd/system/foregroundd.service /usr/local/libexec/foregroundd /etc/foreground.conf /usr/local/bin/foregroundctl /usr/local/libexec/foregroundd.before
  rm -rf /var/lib/foregroundd
  (cd "$X/system" && find . -type f) | while read -r f; do rm -f "/$f"; rmdir --ignore-fail-on-non-empty "$(dirname "/$f")" 2>/dev/null || true; done
  reload; echo "FOREGROUND_REMOVED"; exit 0
fi
install -d /usr/local/libexec
# The program from before stays next to it, for going back: see README.md.
[ ! -e /usr/local/libexec/foregroundd ] || cp -p /usr/local/libexec/foregroundd /usr/local/libexec/foregroundd.before
# A running program cannot be overwritten, but it can be replaced.
install -m755 "$X/foregroundd" /usr/local/libexec/foregroundd.new && mv -f /usr/local/libexec/foregroundd.new /usr/local/libexec/foregroundd
install -d /usr/local/bin; printf '#!/bin/sh\nexec /usr/local/libexec/foregroundd ctl "$@"\n' > /usr/local/bin/foregroundctl; chmod 755 /usr/local/bin/foregroundctl
[ -e /etc/foreground.conf ] || install -m644 "$X/foreground.conf" /etc/foreground.conf
install -m644 "$X/foregroundd.service" /etc/systemd/system/foregroundd.service
cp -r --no-preserve=mode,ownership "$X/system/." /
reload
if live; then
  systemctl enable foregroundd.service 2>/dev/null; systemctl restart foregroundd.service; sleep 1; systemctl is-active foregroundd.service
else
  systemctl enable foregroundd.service 2>/dev/null
fi
echo FOREGROUND_DONE
