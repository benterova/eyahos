#!/bin/bash
# Hardware video decoding for Brave. Runs as root on the tablet, from this folder. Takes effect when Brave starts next.
set -euo pipefail
cd "$(dirname "$0")"
B=/opt/brave.com/brave/brave-browser D=/usr/local/lib/brave-video
[ -e "$B" ] || { echo "Brave is not installed"; exit 1; }
install -d "$D/no-av1"
install -m644 venus_drv_video.so "$D/venus_drv_video.so.new"
mv "$D/venus_drv_video.so.new" "$D/venus_drv_video.so" # a running Brave keeps the old file
install -m644 no-av1/manifest.json no-av1/no-av1.js "$D/no-av1/"
if ! dpkg-divert --list "$B" | grep -q .; then
    dpkg-divert --local --no-rename --divert "$B.distrib" --add "$B"
    cp -p "$B" "$B.distrib"
fi
install -m755 brave-browser "$B.new"
mv "$B.new" "$B"
echo "installed; close Brave completely and start it again"
