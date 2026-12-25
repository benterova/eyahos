#!/bin/bash
# Installs the eyahOS icons (run as root, $1: folder with the files of logo/final) and names them in os-release. Run name.sh first.
set -e; I=/usr/share/icons/hicolor
install -Dm644 "$1/eyahos.svg" $I/scalable/apps/eyahos.svg; install -Dm644 "$1/eyahos-symbolic.svg" $I/symbolic/apps/eyahos-symbolic.svg
for n in 16 24 32 48 64 128 256 512; do install -Dm644 "$1/eyahos-$n.png" $I/${n}x$n/apps/eyahos.png; done
install -Dm644 "$1/eyahos-logo-dark.svg" "$1/eyahos-logo-light.svg" -t /usr/share/eyahos
sed -i '/^LOGO=/d' /etc/os-release; echo LOGO=eyahos >> /etc/os-release
[ ! -f $I/icon-theme.cache ] || gtk-update-icon-cache -qf $I
