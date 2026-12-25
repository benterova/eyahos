#!/bin/bash
# Magnetic cover. Runs as root in the tablet or in the image build. tab-cover is built by build.sh on the PC.
set -euo pipefail
X="$(cd "$(dirname "$0")" && pwd)"
install -Dm755 "$X/tab-cover" /usr/local/libexec/tab-cover
install -Dm755 "$X/action" /usr/local/libexec/tab-cover-action
install -Dm644 "$X/tab-cover.service" /etc/systemd/system/tab-cover.service
systemctl enable tab-cover >/dev/null 2>&1; echo "cover $(systemctl is-enabled tab-cover)"
