#!/usr/bin/env bash
# Build the kernel, its modules, the boot picture and the four boot images. Result: out/kernel and out/boot.
. "$(dirname "$0")/common.sh"
"$REPO/scripts/fetch.sh" gta9pwifi-linux
P="$WORK/src/gta9pwifi-linux"; K="$OUT/kernel"; B="$OUT/boot"; W="$WORK/boot"; mkdir -p "$K" "$B" "$W/splash" "$WORK/kernel" "$WORK/ccache"
if [ "${1:-}" != --images-only ]; then
  # The charger driver is partly Rust and compiles the core library for itself. The container's compiler comes without that source.
  R=rust-src-1.95.0; RC="$WORK/$R/rust-src/lib/rustlib/src/rust/library/core/src/lib.rs"
  if [ ! -f "$RC" ]; then
    curl -fsSL --retry 4 -o "$WORK/$R.tar.xz" "https://static.rust-lang.org/dist/$R.tar.xz"
    echo "67b09138c8db96afc4bbfc69ea771ac9a091fd777698acb43f6dfd9fb7dea363  $WORK/$R.tar.xz" | sha256sum -c --quiet || die "$R.tar.xz is not the expected file"
    tar xJf "$WORK/$R.tar.xz" -C "$WORK"; rm "$WORK/$R.tar.xz"
  fi
  say "kernel, log in $WORK/logs/kernel.log"
  box -e SCCACHE_DIR="$WORK/sccache" -e SCCACHE_CACHE_SIZE=10G -e SCCACHE_SERVER_UDS=/tmp/sccache.sock -e KBUILD_BUILD_USER=eyahos -e KBUILD_BUILD_HOST=eyahos -e RUSTUP_TOOLCHAIN=1.95 -e FC_CORE="$RC" \
    -- "$P/scripts/build-kernel.sh" --lto --work "$WORK/kernel" --out "$K" -j "$JOBS" > "$WORK/logs/kernel.log" 2>&1 || { tail -30 "$WORK/logs/kernel.log"; die "the kernel did not build"; }
fi
say "boot picture"
rm -rf "$W/panic"; cp -r "$REPO/branding/boot/splash/panic" "$W/panic"
box -- bash -euc 'make -s -C "$1/kernel/build-kernel" M="$1/boot/panic" ARCH=arm64 LLVM=1 modules; llvm-strip --strip-debug -o "$1/boot/splash/eyahos_panic.ko" "$1/boot/panic/eyahos_panic.ko"' _ "$WORK"
BOXDIR="$REPO/branding/boot/splash" box "${RUST_ENV[@]}" -e RUSTUP_TOOLCHAIN=1.95 -e CARGO_TARGET_DIR="$WORK/target-splash" -e CARGO_PROFILE_RELEASE_LTO=true \
  -e "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS=-Ctarget-cpu=cortex-a55 -Ctarget-feature=+crt-static -Crelocation-model=static" \
  -- cargo build -q --release --locked --bin eyahos-splash
install -m755 "$WORK/target-splash/aarch64-unknown-linux-gnu/release/eyahos-splash" "$W/splash/eyahos-splash"
mkdir -p "$OUT/native"; cp "$W/splash/eyahos-splash" "$W/splash/eyahos_panic.ko" "$OUT/native/"
say "boot images"
# A static arm64 busybox runs the first steps and the rescue shell.
box -- bash -euc 'cd "$1/boot"; [ -x busybox ] || { mkdir -p a/lists/partial a/arch/partial; printf "Types: deb\nURIs: http://deb.debian.org/debian\nSuites: trixie\nComponents: main\nSigned-By: /usr/share/keyrings/debian-archive-keyring.gpg\n" > a/d.sources
 O=(-o Dir::State::Lists="$PWD/a/lists" -o Dir::Cache="$PWD/a" -o Dir::Etc::SourceList=/dev/null -o Dir::Etc::SourceParts="$PWD/a/parts" -o APT::Architecture=arm64 -o Debug::NoLocking=1); mkdir -p a/parts; mv a/d.sources a/parts/
 apt-get "${O[@]}" -qq update; apt-get "${O[@]}" -qq download busybox-static:arm64; dpkg-deb -x busybox-static_*_arm64.deb bb; install -m755 bb/usr/bin/busybox busybox; }' _ "$WORK"
rm -rf "$W/port"; mkdir "$W/port"; cp -r "$P/boot" "$P/scripts" "$P/dts" "$W/port/"
A=(--kernel-out "$K" --header-version 3 --busybox "$W/busybox" --extra-cmdline swiotlb=2048)
[ -f "$W/avb.pem" ] || box -- openssl genrsa -out "$W/avb.pem" 4096 2>/dev/null
box -- "$W/port/scripts/build-boot-images.sh" "${A[@]}" --avb-key "$W/avb.pem" --out "$W/plain" > "$WORK/logs/boot-plain.log" 2>&1 || { tail -20 "$WORK/logs/boot-plain.log"; die "boot.img did not build"; }
for p in "$REPO"/branding/boot/patches/*.patch; do patch -s -p1 -d "$W/port" < "$p"; done
box -- "$W/port/scripts/build-boot-images.sh" "${A[@]}" --avb-key "$W/avb.pem" --out "$B" --splash "$W/splash" > "$WORK/logs/boot.log" 2>&1 || { tail -20 "$WORK/logs/boot.log"; die "the boot images did not build"; }
cp "$W/plain/boot.img" "$B/boot.img"
(cd "$B" && sha256sum ./*.img > SHA256SUMS && cat SHA256SUMS)
