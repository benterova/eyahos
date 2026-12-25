#!/bin/bash
# Wi-Fi retry. Runs as root in the tablet or in the image build.
set -euo pipefail
X="$(cd "$(dirname "$0")" && pwd)"
install -Dm755 "$X/tab-wifi-retry" /usr/local/libexec/tab-wifi-retry
install -Dm644 "$X/tab-wifi-retry.service" /etc/systemd/system/tab-wifi-retry.service
systemctl enable tab-wifi-retry >/dev/null 2>&1; echo "wifi-retry $(systemctl is-enabled tab-wifi-retry)"
