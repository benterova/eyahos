#!/bin/bash
# Removes everything that install.sh did. Runs as root on the tablet.
set -euo pipefail
B=/opt/brave.com/brave/brave-browser
if dpkg-divert --list "$B" | grep -q .; then
    if [ -e "$B.distrib" ]; then mv "$B.distrib" "$B"; else rm -f "$B"; fi
    dpkg-divert --local --no-rename --divert "$B.distrib" --remove "$B"
fi
rm -rf /usr/local/lib/brave-video /etc/brave-video.off
echo "removed; close Brave completely and start it again"
