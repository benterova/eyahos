#!/usr/bin/env bash
# Write the four boot images to the tablet in Download mode. Usage: flash.sh [--detect]
. "$(dirname "$0")/common.sh"
need heimdall "Install Heimdall 2.x, see docs/INSTALL.md"
B="$OUT/boot"
(cd "$B" && sha256sum -c --quiet SHA256SUMS) || die "the boot images are missing or damaged: run ./eyahos build or ./eyahos download"
heimdall detect >/dev/null 2>&1 || die "no tablet in Download mode. Switch it off, hold both volume buttons, plug in the cable, and press Volume Up at the warning"
echo "a tablet is in Download mode"; [ "${1:-}" != --detect ] || exit 0
confirm FLASH "This replaces the boot, vendor_boot, dtbo and vbmeta partitions of the tablet. Android will not start any more.
Go on only if all of this is true:
  - Settings > About tablet says SM-X210, and nothing else
  - the bootloader is unlocked
  - the installed Android is One UI 7 or older
  - the battery has at least 50 %"
heimdall flash --BOOT "$B/boot.img" --VENDOR_BOOT "$B/vendor_boot.img" --DTBO "$B/dtbo-empty.img" --VBMETA "$B/vbmeta-disabled.img"
echo; echo "Written. The tablet restarts and, without a system, shows a text screen with its partitions. That is the rescue shell."
echo "Next: ./eyahos backup"
