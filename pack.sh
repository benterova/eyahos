#!/bin/bash
# Copies the arm64 build to out/bin/audiobooks-aarch64 and, with the data files, to linux/extra/apps/audiobooks/usr.
# `pack.sh x86_64` copies the PC build to out/bin/audiobooks-x86_64 only.
set -eu; S="$(cd "$(dirname "$0")" && pwd)"; C=$S/../..; a=${1:-aarch64}; A=io.github.cosmic_ext.Audiobooks
case $a in aarch64) t=arm64 ;; x86_64) t=amd64 ;; esac
o=$C/out/bin/audiobooks-$a; mkdir -p "$o"
for b in audiobooks audiobooks-player; do install -m755 "$C/out/target-audiobooks-$t/$a-unknown-linux-gnu/release/$b" "$o/$b"; done
echo "audiobooks $(git -C "$S" rev-parse HEAD)" > "$o/VERSION"
[ $a = aarch64 ] || exit 0
u=$C/../linux/extra/apps/audiobooks/usr/local
install -Dm755 -t "$u/bin" "$o/audiobooks" "$o/audiobooks-player"
install -Dm644 "$S/data/$A.desktop" "$u/share/applications/$A.desktop"
install -Dm644 "$S/data/$A.Player.service" "$u/share/dbus-1/services/$A.Player.service"
install -Dm644 "$S/data/icons/hicolor/scalable/apps/$A.svg" "$u/share/icons/hicolor/scalable/apps/$A.svg"
