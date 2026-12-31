#!/usr/bin/env bash
# Build Rust programs for the tablet. Usage: build-rust.sh <name or group>...   Groups: desktop, own, apps
# A program that is already built from the same source in the same way is skipped. Results stay in work/target.
. "$(dirname "$0")/common.sh"
build() {
  local name=$1 dir=$2 rust=$3 args=$4 stamp=$5 mark="$WORK/built/$1" t=$SECONDS lto=() runs run
  # The compositor runs on every frame, so it gets fat LTO as its Cargo.toml asks. This needs several GB of memory;
  # programs are built one after another, so nothing else links at the same time.
  [ "$name" != cosmic-comp ] || lto=(-e CARGO_PROFILE_RELEASE_LTO=fat)
  [ "$args" != - ] || args=
  # The source alone is not enough: other flags or cargo arguments give another program. The flags are in these two files.
  stamp="$stamp $rust $(printf '%s\n' "$args" | cat - "$REPO/scripts/common.sh" "$REPO/scripts/build-rust.sh" | sha256sum | cut -c1-16)"
  if [ "$(cat "$mark" 2>/dev/null)" = "$stamp" ]; then echo "$name: already built"; return; fi
  mkdir -p "$WORK/built" "$WORK/target" "$WORK/cargo"; echo "$name: building, log in $WORK/logs/$name.log"
  # One cargo command for each part between semicolons. Packages in the same command share their features, see cosmic-files.
  IFS=';' read -ra runs <<< "$args;"; : > "$WORK/logs/$name.log"
  for run in "${runs[@]}"; do
    # shellcheck disable=SC2086
    BOXDIR="$dir" box "${RUST_ENV[@]}" "${lto[@]}" -e RUSTUP_TOOLCHAIN="$rust" -e CARGO_TARGET_DIR="$WORK/target" -- cargo build --release --locked $run \
      >> "$WORK/logs/$name.log" 2>&1 || { grep -E '^error' -A8 "$WORK/logs/$name.log" | head -40; tail -5 "$WORK/logs/$name.log"; die "$name did not build"; }
  done
  echo "$stamp" > "$mark"; echo "$name: done in $((SECONDS - t)) s"
}
own() { build "$1" "$REPO/$2" 1.95 "${3:--}" "$(cd "$REPO/$2" && find . -name target -prune -o -type f -print0 | sort -z | xargs -0 sha256sum | sha256sum | cut -c1-40)"; }
[ $# -gt 0 ] || die "usage: build-rust.sh <name or group>..."
for want; do
  case $want in
    own) for p in tablet-home tablet-shade tablet-call tablet-tailscale audiobooks foregroundd warmstart tablet-dictate; do "$0" $p; done; continue ;;
    tablet-dictate) own tablet-dictate services/tablet-dictate; continue ;;
    tablet-*|audiobooks) own "$want" "apps/$want"; continue ;;
    foregroundd) own foregroundd services/foregroundd "--bin foregroundd"; continue ;;
    warmstart) own warmstart services/warmstart; continue ;;
  esac
  "$REPO/scripts/fetch.sh" "$want"
  while IFS=$'\t' read -r name _ _ group rust args _; do
    [ "$rust" != - ] || continue
    [ "$want" = "$name" ] || [ "$want" = "$group" ] || continue
    build "$name" "$WORK/src/$name" "$rust" "$args" "$(cat "$WORK/src/$name/.eyahos-rev")" </dev/null
  done < <(rows)
done
