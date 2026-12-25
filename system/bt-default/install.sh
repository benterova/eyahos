#!/bin/sh
# Bluetooth speakers get the sound when they connect. Takes effect when WirePlumber starts next.
cd "$(dirname "$0")" && install -Dm644 bluetooth-default.lua "$DESTDIR/usr/local/share/wireplumber/scripts/bluetooth-default.lua" && install -Dm644 53-bluetooth-default.conf "$DESTDIR/etc/wireplumber/wireplumber.conf.d/53-bluetooth-default.conf"
