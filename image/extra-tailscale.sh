#!/bin/bash
# Tailscale from its own repository. Called by configure.sh. Sign in on the tablet with: pkexec tailscale up
set -euo pipefail
K=/usr/share/keyrings/tailscale-archive-keyring.gpg
curl -fsSLo "$K" https://pkgs.tailscale.com/stable/debian/trixie.noarmor.gpg
echo "deb [signed-by=$K] https://pkgs.tailscale.com/stable/debian trixie main" > /etc/apt/sources.list.d/tailscale.list
apt-get -qq update; apt-get -y -qq --no-install-recommends install tailscale iptables; systemctl enable tailscaled
