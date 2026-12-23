#!/usr/bin/env bash
# Build both programs for the tablet in the container made by cosmic/docker. Result: out/bin/.
set -euo pipefail
H="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; C="$(cd "$H/../../../cosmic/tools" && pwd)"; mkdir -p "$H/out/cargo" "$H/out/bin"
docker run --rm --network host --cpus "${JOBS:-6}" --user "$(id -u):$(id -g)" -v "$H:$H" -v "$C/rustup:$C/rustup:ro" -v "$C/cargo/bin:$C/cargo/bin:ro" -w "$H" \
 -e HOME=/tmp -e RUSTUP_HOME="$C/rustup" -e CARGO_HOME="$H/out/cargo" -e RUSTUP_TOOLCHAIN=1.95 -e PATH="$C/cargo/bin:/usr/bin:/bin" \
 -e CARGO_TARGET_DIR="$H/out/target" -e CARGO_NET_GIT_FETCH_WITH_CLI=true \
 -e CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc -e "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS=-Ctarget-cpu=cortex-a55" \
 -e PKG_CONFIG_ALLOW_CROSS=1 -e PKG_CONFIG=aarch64-linux-gnu-pkg-config -e CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc \
 -e "BINDGEN_EXTRA_CLANG_ARGS_aarch64_unknown_linux_gnu=--target=aarch64-linux-gnu -I/usr/include/aarch64-linux-gnu" \
 cosmic-tab-cross cargo "${CMD:-build}" --release --target aarch64-unknown-linux-gnu "$@"
[ "${CMD:-build}" != build ] || cp "$H"/out/target/aarch64-unknown-linux-gnu/release/{foregroundd,fgbench} "$H/out/bin/"
