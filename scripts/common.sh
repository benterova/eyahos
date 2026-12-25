# shellcheck shell=bash disable=SC2034
# Shared by all scripts. Sets REPO, WORK, OUT and the settings from eyahos.conf.
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CONF="${EYAHOS_CONF:-$REPO/eyahos.conf}"
# shellcheck source=/dev/null
[ ! -f "$CONF" ] || . "$CONF"
WORK="${EYAHOS_WORK:-$REPO/work}"; OUT="${EYAHOS_OUT:-$REPO/out}"; IMAGE="${EYAHOS_IMAGE:-eyahos-build}"
mkdir -p "$WORK/logs" "$OUT"; WORK="$(cd "$WORK" && pwd)"; OUT="$(cd "$OUT" && pwd)"
JOBS="${JOBS:-$(n=$(nproc); m=$(awk '/MemAvailable/{print int($2/2500000)}' /proc/meminfo); n=$((n > m ? m : n)); echo $((n > 0 ? n : 1)))}"
say() { printf '\n== %s\n' "$*"; }
die() { printf 'ERROR: %s\n' "$*" >&2; exit 1; }
need() { command -v "$1" >/dev/null || die "$1 is missing. $2"; }
# Ask a person before something that cannot be undone. EYAHOS_CONFIRM holds the word for a run without a keyboard.
confirm() {
  local word=$1 answer; shift; printf '\n%s\n' "$*"
  if [ -n "${EYAHOS_CONFIRM:-}" ]; then answer=$EYAHOS_CONFIRM; else read -r -p "Type $word to go on: " answer </dev/tty; fi
  [ "$answer" = "$word" ] || die "stopped, nothing was written"
}
# Run a command in the build container as the calling user: box [docker options] -- command...   BOXDIR is the folder to start in.
box() {
  local o=(); while [ "$1" != -- ]; do o+=("$1"); shift; done; shift
  docker run --rm --init --network host --cpus "$JOBS" --user "$(id -u):$(id -g)" -v "$REPO:$REPO" -v "$WORK:$WORK" -v "$OUT:$OUT" -w "${BOXDIR:-$REPO}" \
    -e HOME=/tmp -e CARGO_HOME="$WORK/cargo" "${o[@]}" "$IMAGE" "$@"
}
RUST_ENV=(
  -e CARGO_BUILD_TARGET=aarch64-unknown-linux-gnu -e CARGO_BUILD_JOBS="$JOBS" -e CARGO_INCREMENTAL=0
  -e CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 -e CARGO_PROFILE_RELEASE_LTO=thin -e CARGO_PROFILE_RELEASE_STRIP=symbols -e CARGO_NET_GIT_FETCH_WITH_CLI=true
  -e CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
  # cortex-a55 is the slow core of the Snapdragon 695. The fast cores run the same instructions.
  # pack-relative-relocs: the table that the loader reads at each start takes 1 to 3 MB less. Needs glibc 2.36.
  -e "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS=-Ctarget-cpu=cortex-a55 -Clink-arg=-fuse-ld=mold -Clink-arg=-Wl,-z,pack-relative-relocs"
  -e PKG_CONFIG_ALLOW_CROSS=1 -e PKG_CONFIG=aarch64-linux-gnu-pkg-config
  -e CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc -e CXX_aarch64_unknown_linux_gnu=aarch64-linux-gnu-g++
  -e "BINDGEN_EXTRA_CLANG_ARGS_aarch64_unknown_linux_gnu=--target=aarch64-linux-gnu -I/usr/include/aarch64-linux-gnu"
  -e POLKIT_AGENT_HELPER_1=/usr/lib/polkit-1/polkit-agent-helper-1 -e ORCA=/usr/bin/orca
  -e RUSTC_WRAPPER=sccache -e SCCACHE_DIR="$WORK/sccache" -e SCCACHE_CACHE_SIZE=10G -e SCCACHE_SERVER_UDS=/tmp/sccache.sock
)
rows() { grep -v '^#' "$REPO/components.tsv"; }
