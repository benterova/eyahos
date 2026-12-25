#!/bin/bash
# Brave from its own repository, with touch layout, hardware video and its extras switched off. Called by configure.sh.
set -euo pipefail
K=/usr/share/keyrings/brave-browser-archive-keyring.gpg
curl -fsSLo "$K" https://brave-browser-apt-release.s3.brave.com/brave-browser-archive-keyring.gpg
printf 'Types: deb\nURIs: https://brave-browser-apt-release.s3.brave.com\nSuites: stable\nComponents: main\nArchitectures: arm64\nSigned-By: %s\n' "$K" > /etc/apt/sources.list.d/brave-browser.sources
apt-get -qq update; apt-get -y -qq --no-install-recommends install brave-browser
install -d /etc/brave/policies/managed /etc/brave/policies/recommended
echo '{ "BraveRewardsDisabled": true, "BraveWalletDisabled": true, "BraveVPNDisabled": true, "BraveTalkDisabled": true, "BraveNewsDisabled": true, "DefaultBrowserSettingEnabled": false }' > /etc/brave/policies/managed/tablet.json
echo '{ "HighEfficiencyModeEnabled": true, "MemorySaverModeSavings": 2 }' > /etc/brave/policies/recommended/tablet.json
f=/usr/local/share/applications/brave-browser.desktop; install -Dm644 /usr/share/applications/brave-browser.desktop "$f"
# A finger that moves a little during a long press on a link started a drag, and no menu opened.
sed -i -E 's#^(Exec=/usr/bin/brave-browser-stable)#\1 --top-chrome-touch-ui=enabled --disable-features=TouchDragAndDrop#; 0,/^Name=.*/s//Name=Brave/; /^Name\[/d' "$f"
cp bin/venus_drv_video.so drivers/vaapi/; bash drivers/vaapi/install.sh
