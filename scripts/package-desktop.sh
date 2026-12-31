#!/usr/bin/env bash
# Collect the built desktop, add the tablet's settings and make out/debs/eyahos-desktop_<version>_arm64.deb.
. "$(dirname "$0")/common.sh"
V="$(cat "$REPO/VERSION")"; P="$WORK/pkg"; F="$REPO/packaging/desktop"
"$REPO/scripts/fetch.sh" data >/dev/null
rm -rf "$P"; mkdir -p "$P" "$OUT/debs"
say "collecting"
box -e S="$P" -e SRC="$WORK/src" -e REPO="$REPO" -e L="$WORK/logs" -e CARGO_TARGET_DIR="$WORK/target/aarch64-unknown-linux-gnu" -- bash -euc '
bad=0
inst() { local d=$1; shift; cd "$d"; n=$(basename "$d"); just rootdir="$S" prefix=/usr "$@" > "$L/install-$n.log" 2>&1 || { echo "FAILED $n"; tail -4 "$L/install-$n.log"; bad=1; }; }
for c in cosmic-comp cosmic-session cosmic-settings-daemon cosmic-panel cosmic-applets cosmic-applibrary cosmic-osk cosmic-osd cosmic-workspaces-epoch cosmic-idle \
  xdg-desktop-portal-cosmic cosmic-screenshot cosmic-settings cosmic-files cosmic-term cosmic-edit cosmic-store cosmic-player cosmic-viewer cosmic-monitor \
  cosmic-launcher cosmic-notifications cosmic-bg cosmic-randr cosmic-icons; do inst "$SRC/$c" install; done
for c in tablet-shade tablet-call tablet-tailscale; do inst "$REPO/apps/$c" install; done
exit $bad'
T="$WORK/target/aarch64-unknown-linux-gnu/release"
# The linker flags of common.sh can get lost without any error, so look at one program
[[ $(box -- aarch64-linux-gnu-readelf -SW "$T/cosmic-comp") == *.relr.dyn* ]] || die "cosmic-comp has no packed relocations"
# Only the lock screen: the tablet logs in through cosmic-tablet.service, so the greeter daemon and its start script have no use
install -Dm755 "$T/cosmic-greeter" -t "$P/usr/bin"
# pop-launcher installs plugins with links to the PC, so this is done by hand
install -Dm755 "$T/pop-launcher-bin" "$P/usr/bin/pop-launcher"
# Left out: pop_shell and scripts have nothing to talk to or list, calc and find need programs that the image lacks,
# and pulse only answers for the volume, which has keys and the shade.
for p in cosmic_toplevel desktop_entries files recent terminal web; do
  s="$WORK/src/pop-launcher/plugins/src/$p"; [ -d "$s" ] || continue; d="$P/usr/lib/pop-launcher/plugins/$p"; mkdir -p "$d"
  cp "$s"/*.ron "$d/" 2>/dev/null || true; ln -sf ../../../../bin/pop-launcher "$d/$(echo "$p" | tr _ -)"
done
H="$REPO/apps/tablet-home/data"
install -Dm755 "$T/cosmic-ext-tablet-home" -t "$P/usr/bin"
install -Dm644 "$H/cosmic-ext-tablet-home.service" -t "$P/usr/lib/systemd/user"
install -Dm644 "$H/io.github.cosmic_ext.TabletHome.desktop" -t "$P/usr/share/applications"
install -Dm644 "$H/icons/io.github.cosmic_ext.TabletHome.svg" -t "$P/usr/share/icons/hicolor/scalable/apps"
install -Dm644 "$H"/config/* -t "$P/usr/share/cosmic/io.github.cosmic_ext.TabletHome/v1"
mkdir -p "$P/usr/lib/systemd/user/graphical-session.target.wants"
ln -sfn ../cosmic-ext-tablet-home.service "$P/usr/lib/systemd/user/graphical-session.target.wants/cosmic-ext-tablet-home.service"
install -Dm644 "$REPO/branding/wallpaper/tablet.png" "$P/usr/share/backgrounds/eyahos/tablet.png"
# Three programs start on first use, see ondemand
for n in cosmic-launcher cosmic-app-library cosmic-workspaces; do install -d "$P/usr/lib/cosmic-tablet/bin"; mv "$P/usr/bin/$n" "$P/usr/lib/cosmic-tablet/bin/$n"; install -m755 "$F/ondemand" "$P/usr/bin/$n"; done
# "Files", not "COSMIC Files": the application list is sorted by name
sed -i -E '/^Name(\[[^]]*\])?=/{s/COSMIC[ -]?//; s/[ -]*$//; s/= +/=/}' "$P"/usr/share/applications/*.desktop
# Settings are system defaults, so that changes made on the tablet win
c() { mkdir -p "$P/usr/share/cosmic/$1/v1"; printf '%s' "$3" > "$P/usr/share/cosmic/$1/v1/$2"; }
. "$F/defaults.sh"
A="$P/usr/share/cosmic/com.system76.CosmicSettings.Shortcuts/v1/system_actions"
sed -i 's#PowerOff: "cosmic-osd shutdown"#PowerOff: "/usr/lib/cosmic-tablet/power"#; s#LockScreen: "loginctl lock-session"#LockScreen: "/usr/lib/cosmic-tablet/power idle"#; s#Suspend: "systemctl suspend"#Suspend: "/usr/lib/cosmic-tablet/power idle-suspend"#' "$A"
[ "$(grep -c cosmic-tablet/power "$A")" = 3 ] || die "a system action was not replaced"
install -Dm755 "$F/tablet-power" "$P/usr/lib/cosmic-tablet/power"
install -Dm755 "$F/no-desktop-icons" "$P/usr/bin/cosmic-files-applet"
install -Dm755 "$F/cosmic-tablet-setup" "$P/usr/lib/cosmic-tablet/setup"
install -Dm755 "$F/tablet-volume" "$P/usr/lib/cosmic-tablet/volume"
install -Dm644 "$F/tablet-volume.service" "$P/usr/lib/systemd/user/tablet-volume.service"
install -Dm644 "$F/tablet-volume.conf" "$P/usr/lib/systemd/user/wireplumber.service.d/tablet-volume.conf"
mkdir -p "$P/usr/lib/systemd/user/wireplumber.service.wants"; ln -sfn ../tablet-volume.service "$P/usr/lib/systemd/user/wireplumber.service.wants/tablet-volume.service"
install -Dm644 "$F/cosmic-tablet.service" -t "$P/usr/lib/systemd/system"
install -Dm644 "$F/pam" "$P/etc/pam.d/cosmic-greeter"
rm -rf "$P/usr/share/wayland-sessions"
# Licences, and where the source of every program is
D="$P/usr/share/doc/eyahos-desktop"; mkdir -p "$D/licenses"; cp "$REPO/components.tsv" "$D/SOURCES.tsv"; cp "$REPO/CREDITS.md" "$D/"
for d in "$WORK"/src/{cosmic-*,pop-launcher,xdg-desktop-portal-cosmic} "$REPO"/apps/tablet-*; do for l in "$d"/LICENSE* "$d"/COPYING*; do [ ! -f "$l" ] || install -Dm644 "$l" "$D/licenses/$(basename "$d")/$(basename "$l")"; done; done
mkdir -p "$P/DEBIAN"
cat > "$P/DEBIAN/control" <<C
Package: eyahos-desktop
Version: $V
Architecture: arm64
Maintainer: eyahOS <https://github.com/benterova/eyahos>
Conflicts: cosmic-tablet
Replaces: cosmic-tablet
Depends: libseat1, xwayland, xdg-desktop-portal, xdg-desktop-portal-gtk, accountsservice, iso-codes, xkb-data, iio-sensor-proxy, gnome-keyring, kbd, network-manager, upower, wlopm, pulseaudio-utils, fonts-open-sans, libpipewire-0.3-0t64, pkexec, libcap2-bin, libflatpak0, libinput10, libgbm1, libegl1, libdisplay-info2, gstreamer1.0-plugins-base, gstreamer1.0-plugins-good, gstreamer1.0-plugins-bad, gstreamer1.0-libav, gstreamer1.0-x, libheif1, libheif-plugin-libde265, libheif-plugin-dav1d
Section: x11
Priority: optional
Homepage: https://github.com/benterova/eyahos
Description: COSMIC desktop, changed for a tablet
 The desktop of eyahOS for the Samsung Galaxy Tab A9+ (SM-X210): COSMIC with
 touch gestures, a home screen, a pull-down panel and an on-screen keyboard.
 This is not an official COSMIC release.
C
printf '/etc/pam.d/cosmic-greeter\n' > "$P/DEBIAN/conffiles"
# shellcheck disable=SC2016
printf '#!/bin/sh\nset -e\n[ ! -d /run/systemd/system ] || systemctl daemon-reload || true\nglib-compile-schemas /usr/share/glib-2.0/schemas 2>/dev/null || true\nupdate-desktop-database -q || true\n' > "$P/DEBIAN/postinst"; chmod 755 "$P/DEBIAN/postinst"
chmod -R u+w,go+rX,go-w "$P"
say "packing"
box -- dpkg-deb --root-owner-group -Zzstd -z6 -b "$P" "$OUT/debs/eyahos-desktop_${V}_arm64.deb"
mkdir -p "$OUT/native"; cp "$T/foregroundd" "$T/warmstart" "$T/tablet-dictate" "$OUT/native/"
# Audiobooks is a package of its own
P="$WORK/pkg-audiobooks"; rm -rf "$P"; mkdir -p "$P/DEBIAN"; S="$REPO/apps/audiobooks"; I=io.github.cosmic_ext.Audiobooks
install -Dm755 -t "$P/usr/bin" "$T/audiobooks" "$T/audiobooks-player"
install -Dm644 "$S/data/$I.desktop" -t "$P/usr/share/applications"; install -Dm644 "$S/data/$I.Player.service" -t "$P/usr/share/dbus-1/services"
sed -i 's#/usr/local/bin/#/usr/bin/#' "$P/usr/share/applications/$I.desktop" "$P/usr/share/dbus-1/services/$I.Player.service"
install -Dm644 "$S/data/icons/hicolor/scalable/apps/$I.svg" -t "$P/usr/share/icons/hicolor/scalable/apps"; install -Dm644 "$S/LICENSE" -t "$P/usr/share/doc/eyahos-audiobooks"
printf 'Package: eyahos-audiobooks\nVersion: %s\nArchitecture: arm64\nMaintainer: eyahOS <https://github.com/benterova/eyahos>\nDepends: libpipewire-0.3-0t64\nSection: sound\nPriority: optional\nDescription: Library and player for audiobooks, made for fingers\n' "$V" > "$P/DEBIAN/control"
chmod -R u+w,go+rX,go-w "$P"
box -- dpkg-deb --root-owner-group -Zzstd -b "$P" "$OUT/debs/eyahos-audiobooks_${V}_arm64.deb"
ls -l "$OUT/debs"
