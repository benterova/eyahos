#!/usr/bin/env bash
# Build sched_ext schedulers for the tablet from out/scx (a checkout of github.com/sched-ext/scx). Result: out/scx-bin/.
# They only work with a kernel that has CONFIG_SCHED_CLASS_EXT, such as the one from build.sh.
set -euo pipefail
H="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"; C="$(cd "$H/../../../cosmic/tools" && pwd)"; mkdir -p "$H/out/scx-bin"
docker build --network host -q -t foreground-scx-cross -f "$H/kernel/Dockerfile.scx" "$H/kernel" >/dev/null
P=(); for s in "${@:-scx_lavd}"; do P+=(-p "$s"); done
docker run --rm --network host --cpus "${JOBS:-10}" --memory 24g --user "$(id -u):$(id -g)" -v "$H/out:$H/out" -v "$C/rustup:$C/rustup:ro" -v "$C/cargo/bin:$C/cargo/bin:ro" -w "$H/out/scx" \
 -e HOME=/tmp -e RUSTUP_HOME="$C/rustup" -e CARGO_HOME="$H/out/cargo" -e RUSTUP_TOOLCHAIN=1.95 -e PATH="$C/cargo/bin:/usr/bin:/bin" -e CARGO_TARGET_DIR="$H/out/target-scx" \
 -e PKG_CONFIG_ALLOW_CROSS=1 -e PKG_CONFIG=aarch64-linux-gnu-pkg-config -e CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc \
 -e CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc -e "BINDGEN_EXTRA_CLANG_ARGS_aarch64_unknown_linux_gnu=--target=bpf -I/usr/include/aarch64-linux-gnu" \
 foreground-scx-cross nice -n 15 cargo build --profile release-tiny --target aarch64-unknown-linux-gnu "${P[@]}"
for s in "${@:-scx_lavd}"; do cp "$H/out/target-scx/aarch64-unknown-linux-gnu/release-tiny/$s" "$H/out/scx-bin/"; done
