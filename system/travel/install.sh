#!/bin/sh
# Run as root on the tablet or in the image build.
set -e; cd "$(dirname "$0")"
L=/usr/local/lib/travel; install -d $L
install -m644 firewall.nft $L/; install -m755 close-rescue clock $L/
# The check needs the kernel of the tablet.
[ ! -d /run/systemd/system ] || nft -c -f $L/firewall.nft
install -m644 tab-*.service tab-*.timer /etc/systemd/system/
install -Dm644 desktop-restart.conf /etc/systemd/system/cosmic-tablet.service.d/travel.conf
install -m644 90-tab-travel.conf /etc/sysctl.d/; install -Dm644 90-connectivity.conf /etc/NetworkManager/conf.d/90-connectivity.conf
install -m644 91-wifi-address.conf /etc/NetworkManager/conf.d/
[ ! -d /run/systemd/system ] || systemctl daemon-reload
systemctl enable -q tab-firewall.service tab-close-rescue.service tab-clock.service tab-clock-save.timer
install -m755 airport/tab-dns /usr/local/sbin/tab-dns; install -m755 airport/50-tab-dns /etc/NetworkManager/dispatcher.d/50-tab-dns
