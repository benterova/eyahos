#!/usr/bin/env bash
# The parts of the eyahOS boot screen that live in the root file system. Run on the tablet, from this folder:
#   pkexec "$PWD/install.sh"            installs or updates them
#   pkexec "$PWD/install.sh" --undo     takes them out again
# The boot picture itself comes with vendor_boot.img. This adds the picture for switching off and restarting, and stops
# systemd from putting the desktop's console back to text at the hand-over. Nothing is started or restarted now.
set -euo pipefail
H="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; R="${ROOT:-}"
[ -n "$R" ] || [ "$(id -u)" = 0 ] || { echo "Run it with pkexec." >&2; exit 1; }
LIB="$R/usr/lib/eyahos"; UNIT="$R/etc/systemd/system/eyahos-stop.service"; DROP="$R/etc/systemd/system/cosmic-tablet.service.d/10-eyahos.conf"
reload() { [ -n "$R" ] || [ ! -d /run/systemd/system ] || systemctl daemon-reload; }
if [ "${1:-}" = --undo ]; then
  for t in poweroff reboot halt; do rm -f "$R/etc/systemd/system/$t.target.wants/eyahos-stop.service"; done
  rm -f "$UNIT" "$DROP" "$LIB/eyahos-splash" "$LIB/eyahos_panic.ko"
  rmdir "$LIB" "$(dirname "$DROP")" 2>/dev/null || true
  reload; echo "Removed. The picture at the start stays until the old vendor_boot.img is back."; exit 0
fi
install -Dm755 "$H/out/eyahos-splash" "$LIB/eyahos-splash"
install -Dm644 "$H/out/eyahos_panic.ko" "$LIB/eyahos_panic.ko"
install -Dm644 "$H/rootfs/eyahos-stop.service" "$UNIT"
install -Dm644 "$H/rootfs/10-eyahos.conf" "$DROP"
for t in poweroff reboot halt; do
  mkdir -p "$R/etc/systemd/system/$t.target.wants"; ln -sf ../eyahos-stop.service "$R/etc/systemd/system/$t.target.wants/eyahos-stop.service"
done
reload; echo "Installed."
