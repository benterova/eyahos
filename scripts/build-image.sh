#!/usr/bin/env bash
# Make the file system of the tablet from eyahos.conf, the packages, the kernel and your firmware. Result: out/eyahos-rootfs.ext4
# Works without root rights: everything happens in a private user namespace. With --base it only prepares the plain Debian.
. "$(dirname "$0")/common.sh"
FW="${EYAHOS_FIRMWARE:-$REPO/firmware}"; T="$WORK/tree"; S="$WORK/stage"; O="$OUT/eyahos-rootfs.ext4"; V="$(cat "$REPO/VERSION")"
ns() { unshare --user --map-root-user --map-auto "$@"; }
mkdir -p "$WORK/bin"; [ -x "$WORK/bin/qemu-aarch64" ] || box -- cp /usr/bin/qemu-aarch64 "$WORK/bin/"
export EYAHOS_QEMU="$WORK/bin/qemu-aarch64"

if [ "${1:-}" != --base ]; then
: "${TABLET_USER:=tablet}" "${TABLET_NAME:=eyahos}" "${TIMEZONE:=Etc/UTC}" "${LOCALE:=en_US.UTF-8}" "${EXTRAS=brave}"
[ -f "$CONF" ] || die "copy eyahos.conf.example to eyahos.conf and fill it in first"
[[ $TABLET_USER =~ ^[a-z][a-z0-9-]{0,30}$ && $TABLET_USER != root ]] || die "TABLET_USER must be a simple lower-case name"
[[ $TABLET_NAME =~ ^[a-z0-9][a-z0-9-]{0,62}$ ]] || die "TABLET_NAME must be a simple lower-case name"
[[ ${TABLET_PIN:-} =~ ^[0-9]{4,}$ ]] || die "TABLET_PIN must have at least 4 digits, better 6, and digits only"
[ -z "${SSH_KEY:-}" ] || { SSH_KEY="${SSH_KEY/#\~/$HOME}"; grep -qE '^(ssh|ecdsa|sk)-' "$SSH_KEY" 2>/dev/null || die "SSH_KEY is not a public key file"; }
[ -s "$FW/firmware/qcom/sm6375/samsung/gta9pwifi/modem.mdt" ] || die "no firmware yet: run ./eyahos firmware <stock.zip>"
for f in "$OUT/kernel/Image" "$OUT/debs/eyahos-desktop_${V}_arm64.deb" "$OUT/debs/eyahos-audiobooks_${V}_arm64.deb" "$OUT/native/tab-cover"; do [ -e "$f" ] || die "$f is missing: run ./eyahos build or ./eyahos download"; done
fi

read -r -d "" -a PKGS < "$REPO/image/packages.txt" || true
BASE="$WORK/base"; stamp="$(cat "$REPO/image/packages.txt" "$REPO/image/dpkg-fonts.cfg" | sha256sum | cut -c1-16)"
if [ "$(cat "$WORK/base.stamp" 2>/dev/null)" != "$stamp" ]; then
  say "Debian 13 for arm64, log in $WORK/logs/base.log"
  [ ! -e "$BASE" ] || ns rm -rf "$BASE"
  docker pull -q --platform linux/arm64 arm64v8/debian:trixie-slim >/dev/null; id=$(docker create --platform linux/arm64 arm64v8/debian:trixie-slim)
  # shellcheck disable=SC2016
  docker export "$id" | ns sh -c 'mkdir -p "$1"; tar -x --numeric-owner -C "$1"' _ "$BASE"; docker rm "$id" >/dev/null
  # shellcheck disable=SC2016
  "$REPO/image/ns.sh" "$BASE" sh -euc '
    printf "%s\n" "$1" > /etc/dpkg/dpkg.cfg.d/tablet-fonts; shift   # before the packages, so that dpkg never writes these files
    printf "Types: deb\nURIs: http://deb.debian.org/debian\nSuites: trixie trixie-updates\nComponents: main non-free-firmware\nSigned-By: /usr/share/keyrings/debian-archive-keyring.gpg\n\nTypes: deb\nURIs: http://deb.debian.org/debian-security\nSuites: trixie-security\nComponents: main non-free-firmware\nSigned-By: /usr/share/keyrings/debian-archive-keyring.gpg\n" > /etc/apt/sources.list.d/debian.sources
    printf "#!/bin/sh\nexit 101\n" > /usr/sbin/policy-rc.d; chmod +x /usr/sbin/policy-rc.d; rm -f /etc/dpkg/dpkg.cfg.d/docker* /etc/apt/apt.conf.d/docker*
    A="apt-get -y -q -o Dpkg::Options::=--force-confold"; $A update; $A full-upgrade; $A install --no-install-recommends "$@"; apt-get clean' _ "$(cat "$REPO/image/dpkg-fonts.cfg")" "${PKGS[@]}" \
    > "$WORK/logs/base.log" 2>&1 || { tail -20 "$WORK/logs/base.log"; die "Debian could not be installed"; }
  echo "$stamp" > "$WORK/base.stamp"
fi
[ "${1:-}" != --base ] || exit 0

say "eyahOS, log in $WORK/logs/configure.log"
[ ! -e "$T" ] || ns rm -rf "$T"
rm -rf "$S"; mkdir -p "$S/bin" "$S/debs"; chmod 700 "$S"
P="$WORK/src/gta9pwifi-linux"; [ -d "$P/desktop" ] || "$REPO/scripts/fetch.sh" gta9pwifi-linux
mkdir "$S/port"; cp -r "$P"/{desktop,scripts,boot} "$S/port/"; cp -r "$REPO/system" "$REPO/image" "$S/"
mkdir "$S/drivers"; cp -r "$REPO/drivers/vaapi" "$S/drivers/"; cp -r "$REPO/branding/logo" "$S/logo"; cp -r "$REPO/services/foregroundd" "$S/foreground"; rm -rf "$S/foreground/target"; cp -r "$REPO/services/tablet-dictate/system" "$S/voice-typing"
cp -r "$REPO/branding/boot" "$S/boot"; mkdir -p "$S/boot/out"; cp "$OUT"/native/eyahos-splash "$OUT"/native/eyahos_panic.ko "$S/boot/out/"
cp -r --reflink=auto "$OUT/kernel/modules/lib/modules" "$S/modules"; cp -r "$FW/firmware" "$FW/sensors" "$S/"
cp "$OUT"/debs/*.deb "$S/debs/"; rm -f "$S"/debs/eyahos-*; cp "$OUT"/debs/eyahos-{desktop,audiobooks}_"$V"_arm64.deb "$S/debs/"
cp "$OUT"/native/{tab-cover,venus_drv_video.so,foregroundd,warmstart,tablet-dictate} "$S/bin/"
printf 'TABLET_USER=%q\nTABLET_NAME=%q\nTIMEZONE=%q\nLOCALE=%q\nEXTRAS=%q\n' "$TABLET_USER" "$TABLET_NAME" "$TIMEZONE" "$LOCALE" "$EXTRAS" > "$S/settings"
printf %s "$TABLET_PIN" > "$S/pin"; if [ -n "${SSH_KEY:-}" ]; then cp "$SSH_KEY" "$S/key.pub"; else : > "$S/key.pub"; fi
# shellcheck disable=SC2016
ns sh -euc 'cp -a --reflink=auto "$1" "$2"; cp -r "$3" "$2/root/stage"; chown -R 0:0 "$2/root/stage"; chmod -R u+rwX "$2/root/stage"' _ "$BASE" "$T" "$S"; rm -rf "$S"
"$REPO/image/ns.sh" "$T" bash -c 'apt-get -qq update && bash /root/stage/image/configure.sh' > "$WORK/logs/configure.log" 2>&1 || { tail -25 "$WORK/logs/configure.log"; die "the system could not be set up"; }
grep -q CONFIGURE_DONE "$WORK/logs/configure.log" || die "the setup did not finish"

say "file system image"
rm -f "$O"
# shellcheck disable=SC2016
ns bash -euc 'export PATH=$PATH:/usr/sbin:/sbin; mb=$(( $(du -sm --apparent-size "$1" | cut -f1) * 115 / 100 + 600 )); truncate -s "${mb}M" "$2"
mke2fs -O ^orphan_file -q -t ext4 -L DEBIAN_ROOT -m 1 -E lazy_itable_init=0,lazy_journal_init=0,resize=33000000 -d "$1" "$2"; e2fsck -fn "$2"' _ "$T" "$O"
chmod 600 "$O"; (cd "$OUT" && sha256sum eyahos-rootfs.ext4 > eyahos-rootfs.ext4.sha256); ls -lh "$O"
echo "This file contains your passcode (hashed) and Samsung's firmware. Do not give it to anybody."
