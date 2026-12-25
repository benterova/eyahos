#!/usr/bin/env bash
# fetch.sh and build-rust.sh must redo their work when something that changes the result changes. No network, no container.
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"; t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
r="$t/repo"; mkdir -p "$r/scripts" "$r/packaging/desktop" "$r/services/warmstart" "$t/bin" "$t/up"
cp "$here"/scripts/{common,fetch,build-rust}.sh "$r/scripts/"; cp "$here/packaging/desktop/toolkit.toml" "$r/packaging/desktop/"
echo 'fn main() {}' > "$r/services/warmstart/main.rs"
printf '#!/bin/sh\necho "$*" >> "%s/runs"\n' "$t" > "$t/bin/docker"; chmod +x "$t/bin/docker"
export PATH="$t/bin:$PATH" EYAHOS_WORK="$t/work" EYAHOS_OUT="$t/out" EYAHOS_CONF=/nonexistent
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid
# A stand-in for a program from pop-os, with a lock that names the toolkit in the ways Cargo writes it.
export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0="url.file://$t/up.insteadOf" GIT_CONFIG_VALUE_0=https://github.com/pop-os/up
old=0000000000000000000000000000000000000000
for u in 'libcosmic' 'libcosmic/' 'libcosmic.git' 'libcosmic?branch=x' 'libcosmic/?branch=x'; do
  printf 'source = "git+https://github.com/pop-os/%s#%s"\n' "$u" $old
done > "$t/up/Cargo.lock"
printf '\n[[package]]\nname = "%s"\nversion = "1.7.0"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\nchecksum = "00"\n' blocking other >> "$t/up/Cargo.lock"
git -C "$t/up" init -q; git -C "$t/up" add .; git -C "$t/up" commit -qm one; git -C "$t/up" config uploadpack.allowAnySHA1InWant true
printf 'up\thttps://github.com/pop-os/up\t%s\tdesktop\t1.95\t-\t-\n' "$(git -C "$t/up" rev-parse HEAD)" > "$r/components.tsv"
fail() { echo "FAIL: $*"; exit 1; }
runs() { wc -l < "$t/runs"; }
build() { "$r/scripts/build-rust.sh" "$@" >/dev/null; }

build up; [ "$(runs)" = 1 ] || fail "not built"
toolkit=$(sed -n 's/^TOOLKIT=\([0-9a-f]*\).*/\1/p' "$r/scripts/fetch.sh")
[ "$(grep -c "#$toolkit\"" "$t/work/src/up/Cargo.lock")" = 5 ] || fail "a lock line kept the old toolkit"
blocking=$(sed -n 's/^BLOCKING=\([0-9a-f]*\).*/\1/p' "$r/scripts/fetch.sh")
[ "$(grep -A3 '^name = "blocking"' "$t/work/src/up/Cargo.lock" | tail -n +3)" = "source = \"git+https://github.com/benterova/blocking?rev=$blocking#$blocking\"" ] || fail "blocking is not the fork"
[ "$(grep -c '^checksum' "$t/work/src/up/Cargo.lock")" = 1 ] || fail "another package lost its checksum"
[ "$(grep -c "^blocking = .*$blocking" "$t/work/src/up/.cargo/config.toml")" = 1 ] || fail "the config does not name the blocking fork"
build up; [ "$(runs)" = 1 ] || fail "built again without a change"
sed -i "s/^TOOLKIT=[0-9a-f]*/TOOLKIT=$(printf '1%.0s' {1..40})/" "$r/scripts/fetch.sh"
build up; [ "$(runs)" = 2 ] || fail "not built again after a new toolkit"
[ "$(grep -c '#1111111111' "$t/work/src/up/Cargo.lock")" = 5 ] || fail "the lock kept the old toolkit"
echo '# changed' >> "$r/packaging/desktop/toolkit.toml"
build up; [ "$(runs)" = 3 ] || fail "not built again after a new toolkit.toml"
echo '# another flag' >> "$r/scripts/common.sh"
build up; [ "$(runs)" = 4 ] || fail "not built again after new flags"
sed -i 's/\t-\t-$/\t--all\t-/' "$r/components.tsv"
build up; [ "$(runs)" = 5 ] || fail "not built again after new cargo arguments"
sed -i 's/\t--all\t-/\t--package a; --package b --bin c\t-/' "$r/components.tsv"
build up; [ "$(runs)" = 7 ] || fail "a semicolon does not start another cargo command"
[ "$(tail -2 "$t/runs" | sed 's/.* cargo build /cargo build /')" = $'cargo build --release --locked --package a\ncargo build --release --locked --package b --bin c' ] || fail "wrong cargo commands"
build up; [ "$(runs)" = 7 ] || fail "two cargo commands: built again without a change"
# The second command fails: no third one, no stamp, and the next build does everything again
cp "$t/bin/docker" "$t/docker"; echo '[[ "$*" != *"--package b"* ]]' >> "$t/bin/docker"; sed -i '1s/.*/#!\/usr\/bin\/env bash/' "$t/bin/docker"
sed -i 's/--bin c/--bin d; --package e/' "$r/components.tsv"
! ( build up ) 2>/dev/null || fail "a failed command was not noticed"
[ "$(runs)" = 9 ] || fail "went on after a failed command"
mv "$t/docker" "$t/bin/docker"
build up; [ "$(runs)" = 12 ] || fail "not built again after a failure"
build warmstart; build warmstart; [ "$(runs)" = 13 ] || fail "own program: wrong number of builds"
! grep -q LTO=fat "$t/runs" || fail "fat LTO for another program than the compositor"
printf 'cosmic-comp\thttps://github.com/pop-os/up\t%s\tdesktop\t1.95\t-\t-\n' "$(git -C "$t/up" rev-parse HEAD)" > "$r/components.tsv"
build cosmic-comp; [[ $(tail -1 "$t/runs") == *LTO=thin*LTO=fat* ]] || fail "no fat LTO for the compositor"
echo ok
