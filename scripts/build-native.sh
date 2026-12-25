#!/usr/bin/env bash
# Build the parts written in C and C++: motion sensor services, the cover watcher and the video driver. Result: out/debs, out/native.
. "$(dirname "$0")/common.sh"
D="$OUT/debs"; N="$OUT/native"; mkdir -p "$D" "$N" "$WORK/native"
# Debian 13 has no support for this tablet's sensor chip. These packages come from Debian unstable, from one fixed day.
DAY=20261220T000000Z
if [ ! -e "$D/.sensors-$DAY" ]; then
  say "sensor packages, log in $WORK/logs/sensors.log"
  # Built as on an ARM computer, with the emulator: the cross compiler cannot be installed beside the libraries that these need.
  export EYAHOS_QEMU="$WORK/bin/qemu-aarch64"; mkdir -p "$WORK/bin"; [ -x "$EYAHOS_QEMU" ] || box -- cp /usr/bin/qemu-aarch64 "$WORK/bin/"
  ns() { unshare --user --map-root-user --map-auto "$@"; }; T="$WORK/sid"; [ ! -e "$T" ] || ns rm -rf "$T"
  docker pull -q --platform linux/arm64 arm64v8/debian:sid-slim >/dev/null; id=$(docker create --platform linux/arm64 arm64v8/debian:sid-slim)
  # shellcheck disable=SC2016
  docker export "$id" | ns sh -c 'mkdir -p "$1"; tar -x --numeric-owner -C "$1"; mkdir "$1/patches" "$1/out"; cp "$2"/*.patch "$1/patches/"' _ "$T" "$REPO/system/sensors"; docker rm "$id" >/dev/null
  # shellcheck disable=SC2016
  "$REPO/image/ns.sh" "$T" bash -euc '
    export DEBIAN_FRONTEND=noninteractive DEB_BUILD_OPTIONS="nocheck parallel=$2" DEB_BUILD_PROFILES="nocheck nodoc" U=http://snapshot.debian.org/archive/debian/$1
    rm -f /etc/apt/sources.list.d/*; printf "deb [check-valid-until=no] $U sid main\ndeb-src [check-valid-until=no] $U sid main\n" > /etc/apt/sources.list
    A="apt-get -y -qq --allow-downgrades -o Acquire::Retries=5"; $A update; $A dist-upgrade
    $A install --no-install-recommends build-essential dpkg-dev devscripts
    mkdir /b; cd /b; $A download libssc2 libssc-bin
    build() { $A source "$1"; cd "$1"-*/; patch -p1 < "/patches/$2"; DEBEMAIL=eyahos@localhost DEBFULLNAME=eyahOS dch --local +eyahos "$3"
      $A build-dep --no-install-recommends -P nocheck,nodoc ./; dpkg-buildpackage -b -us -uc -Pnocheck,nodoc; cd /b; }
    build hexagonrpc hexagonrpcd-version-file.patch "Offer sns_reg_version to the sensor chip."
    build iio-sensor-proxy iio-sensor-proxy-orientation.patch "Turn only after 67 degrees, and never while the device is flat or shaken."
    rm -f ./*dbgsym* ./*-dev_* ./*-doc_* ./*tests*; cp ./*_arm64.deb /out/; chmod 644 /out/*' _ "$DAY" "$JOBS" > "$WORK/logs/sensors.log" 2>&1 \
    || { tail -30 "$WORK/logs/sensors.log"; die "the sensor packages did not build"; }
  cp "$T"/out/*.deb "$D/"; ns rm -rf "$T"
  touch "$D/.sensors-$DAY"
fi
say "cover watcher and video driver"
box -- bash -euc '
R=$1 N=$2 W=$3 D=$4; G=/usr/lib/aarch64-linux-gnu; cd "$W"; rm -rf ssc va; dpkg-deb -x "$D"/libssc2_*_arm64.deb ssc
aarch64-linux-gnu-gcc -O2 -Wall $(aarch64-linux-gnu-pkg-config --cflags gio-2.0) "$R/system/cover/tab-cover.c" -o "$N/tab-cover" "$(find ssc -name "libssc.so.2*" -type f | head -1)" \
  $(aarch64-linux-gnu-pkg-config --libs gio-2.0) -Wl,--allow-shlib-undefined
aarch64-linux-gnu-strip "$N/tab-cover"
mkdir va; cd "$R/drivers/vaapi/src"
F="-O2 -mcpu=cortex-a55 -fPIC -fvisibility=hidden -Wall -Wextra -Werror -D_FORTIFY_SOURCE=3 -D_GLIBCXX_ASSERTIONS -fstack-protector-strong -fstack-clash-protection -mbranch-protection=standard -I/usr/include/libdrm"
aarch64-linux-gnu-gcc -std=gnu11 $F -c msm.c -o "$W/va/msm.o"
for f in backend decoder memory h264 hevc vp9; do aarch64-linux-gnu-g++ -std=c++17 $F -c $f.cpp -o "$W/va/$f.o" & p+=" $!"; done; for x in $p; do wait $x; done
aarch64-linux-gnu-g++ -shared -static-libstdc++ -static-libgcc -Wl,--exclude-libs,ALL -Wl,-z,relro,-z,now,-z,noexecstack,-z,defs "$W"/va/*.o -ldrm -o "$N/venus_drv_video.so"
aarch64-linux-gnu-strip --strip-debug "$N/venus_drv_video.so"; file "$N"/*' _ "$REPO" "$N" "$WORK/native" "$D"
ls "$D"
