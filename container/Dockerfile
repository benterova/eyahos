# The build container: Debian 13 with the arm64 libraries next to it, Rust, and the kernel, image and firmware tools.
# Everything eyahOS builds is built in here, so the PC itself only needs Docker.
FROM debian:trixie
RUN dpkg --add-architecture arm64 && apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates curl git rsync build-essential crossbuild-essential-arm64 pkgconf clang lld llvm libclang-dev cmake meson ninja-build nasm \
    mold sccache python3 file gettext desktop-file-utils intltool xz-utils zstd lz4 unzip patch protobuf-compiler libglib2.0-dev-bin \
    bc bison flex libelf-dev libssl-dev cpio kmod device-tree-compiler mkbootimg android-sdk-libsparse-utils \
    e2fsprogs erofs-utils mtools qemu-user python3-numpy python3-pil dpkg-dev devscripts openssl shellcheck \
 && apt-get install -y --no-install-recommends $(for p in libdisplay-info-dev libegl-dev libgbm-dev libfontconfig-dev libfreetype-dev \
    libglib2.0-dev libinput-dev libpam0g-dev libpipewire-0.3-dev libspa-0.2-dev libpixman-1-dev libseat-dev libssl-dev libsystemd-dev \
    libudev-dev libwayland-dev libxcb1-dev libxkbcommon-dev libdav1d-dev libdbus-1-dev libflatpak-dev libpulse-dev libexpat1-dev libgl-dev \
    libdrm-dev liblzma-dev libzstd-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev libheif-dev libasound2-dev libmpv-dev libva-dev \
    libwebkit2gtk-4.1-dev libgtk-3-dev libxdo-dev libunwind-dev libqrtr-glib-dev; do echo $p:arm64; done) \
 && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/opt/rustup PATH=/opt/cargo/bin:/usr/sbin:/usr/bin:/sbin:/bin
RUN curl -fsSL https://sh.rustup.rs | CARGO_HOME=/opt/cargo sh -s -- -y --no-modify-path --profile minimal --default-toolchain 1.95 \
 && for t in 1.95 1.98; do CARGO_HOME=/opt/cargo rustup toolchain install $t --profile minimal --target aarch64-unknown-linux-gnu; done \
 && chmod -R a+rX /opt/rustup /opt/cargo
# Two tools that Debian 13 lacks: avbtool, and a "just" that knows modules
RUN cd /tmp && curl -fsSL --retry 4 "https://android.googlesource.com/platform/external/avb/+/refs/tags/android-16.0.0_r4/avbtool.py?format=TEXT" | base64 -d > avbtool \
 && curl -fsSLO --retry 4 https://github.com/casey/just/releases/download/1.60.0/just-1.60.0-x86_64-unknown-linux-musl.tar.gz \
 && printf '%s\n' "14dc8d6ec533f551ec05ffd9a986ced0fd1290a201f62c91dad329dd51dfe3ed  avbtool" "c8f0c3c43a4ad4061857a491dce23427f2828f24cff2ebb6dd8d8024ba79a131  just-1.60.0-x86_64-unknown-linux-musl.tar.gz" | sha256sum -c \
 && install -m755 avbtool /opt/cargo/bin/avbtool && tar -xzf just-*.tar.gz -C /opt/cargo/bin just && rm avbtool just-*.tar.gz
