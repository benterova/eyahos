#!/usr/bin/env bash
# Build a test kernel with BORE and sched_ext. Usage: build.sh <variant name> [extra config fragment ...]
# Everything is written below out/. Nothing here touches the tablet or the kernel builds in linux/build2 and linux/out*.
set -euo pipefail
H="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; O="$H/../out"; L="$H/../../.."; V=$1; shift
mkdir -p "$O/kbuild" "$O/ccache"; O="$(cd "$O" && pwd)"; L="$(cd "$L" && pwd)"
rm -rf "$O/kport-$V"; cp -a --reflink=auto "$L/port" "$O/kport-$V"
cat "$H/foreground.config" "$@" >> "$O/kport-$V/kernel/config/gta9pwifi.config"
W="$O/kbuild-$V"; mkdir -p "$W"
if [ ! -d "$W/linux-7.3.8" ]; then
  cp -a --reflink=auto "$L/build2/linux-7.3.8" "$W/"
  patch -d "$W/linux-7.3.8" -p1 < "$H/bore-7.0.6-linux7.3.8.patch"
fi
printf '[cache.disk]\ndir = "%s"\nsize = 10737418240\n' "$O/ccache" > "$O/sccache.toml"
export SCCACHE_CONF="$O/sccache.toml" SCCACHE_DIR="$O/ccache" SCCACHE_SERVER_PORT=4477 PATH="$L/hosttools/pkg/usr/bin:$PATH"
# The type information stays in the kernel image; the modules do not need theirs.
nice -n 15 "$O/kport-$V/scripts/build-kernel.sh" --work "$W" --out "$O/kernel-$V" -j "${JOBS:-12}"
find "$O/kernel-$V/modules" -name "*.ko" -print0 | xargs -0 -P8 -n50 llvm-strip -g
C="$W/build-kernel/.config"
for c in $(grep -hoE '^CONFIG_[A-Z0-9_]+=[^n]' "$H/foreground.config" "$@" | cut -d= -f1 | sort -u); do grep -qE "^$c=" "$C" || echo "NOT APPLIED $c"; done
echo FG_KERNEL_DONE
