#!/bin/bash
# Small memory settings. Runs as root on the tablet, from this folder. Safe to run again.
#   install.sh          installs
#   install.sh remove   takes everything back
#   install.sh status   only shows what is in place
set -euo pipefail
X="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; D="${DESTDIR:-}"
U=etc/systemd/system/user@.service.d/60-memory-nice.conf; C="$D/etc/foreground.conf"
A='# >>> memory plan'; Z='# <<< memory plan'
case "${1:-install}" in install|remove|status) ;; *) echo "usage: install.sh [remove|status]" >&2; exit 2;; esac
if [ "${1:-}" = status ]; then
  [ -e "$D/$U" ] && echo "priority limit: installed" || echo "priority limit: not installed"
  grep -qxF "$A" "$C" 2>/dev/null && echo "hidden applications: installed" || echo "hidden applications: not installed"
  exit
fi
[ -n "$D" ] || [ "$(id -u)" = 0 ] || { echo "run as root" >&2; exit 1; }
# The settings file is only touched between the two marks. Without the end mark nothing is changed.
if [ -e "$C" ] && grep -qxF "$A" "$C"; then
  grep -qxF "$Z" "$C" || { echo "$C: the end mark is missing, please look at it" >&2; exit 1; }
fi
before="$(cat "$C" 2>/dev/null || true)"
if [ -e "$C" ]; then
  t="$(mktemp "$C.XXXXXX")"; trap 'rm -f "$t"' EXIT
  awk -v a="$A" -v z="$Z" '$0==a{s=1} !s{print} $0==z{s=0}' "$C" > "$t"
  if [ "${1:-install}" = install ]; then
    # A later line wins over an earlier one.
    printf '%s\n' "$A" 'reclaim_after = 60' 'reclaim_percent = 50' 'reclaim_below = 1200' "$Z" >> "$t"
  fi
  chmod --reference="$C" "$t"; mv -f "$t" "$C"
else
  echo "no $C: foregroundd is not installed, skipped"
fi
if [ "${1:-install}" = install ]; then install -Dm644 "$X/system/$U" "$D/$U"
else rm -f "$D/$U"; rmdir --ignore-fail-on-non-empty "$(dirname "$D/$U")" 2>/dev/null || true; fi
if [ -z "$D" ] && [ -d /run/systemd/system ]; then
  systemctl daemon-reload
  [ "$before" = "$(cat "$C" 2>/dev/null || true)" ] || systemctl try-restart foregroundd.service
fi
[ "${1:-install}" = install ] && echo "MEMORY_DONE, the priority limit counts after a restart" || echo "MEMORY_REMOVED"
