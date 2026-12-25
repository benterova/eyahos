#!/usr/bin/env bash
# Take the device firmware out of the stock firmware that you downloaded. Usage: firmware.sh <stock.zip or folder>
. "$(dirname "$0")/common.sh"
[ -e "${1:-}" ] || die "give the stock firmware for the SM-X210 as a zip file, or a folder with its AP_ and BL_ files"
F="$(realpath "$1")"; D="$(dirname "$F")"; [ ! -d "$F" ] || D=$F
[ "$(df --output=avail -k "$WORK" | tail -1)" -gt 16000000 ] || die "this needs 16 GB of free space in $WORK"
mkdir -p "$REPO/firmware"
box -v "$D:$D:ro" -v "$REPO/firmware:$REPO/firmware" -- python3 -I "$REPO/scripts/extract-firmware.py" "$F" "${EYAHOS_FIRMWARE:-$REPO/firmware}" "$WORK/stock"
find "${EYAHOS_FIRMWARE:-$REPO/firmware}" -type f | wc -l
