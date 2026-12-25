#!/usr/bin/env bash
# Download components at their pinned commits into work/src. Usage: fetch.sh <name or group>...
. "$(dirname "$0")/common.sh"
mkdir -p "$WORK/src"
TOOLKIT=d2689d4c8faa26abd1f8429d99696ba4725c9117   # benterova/libcosmic, branch eyahos-shell
get() {
  local name=$1 url=$2 rev=$3 d="$WORK/src/$1" stamp=$3
  # Sources from pop-os are changed below, so another toolkit means another source.
  [[ $url != https://github.com/pop-os/* ]] || stamp="$rev $(echo "$TOOLKIT" | cat - "$REPO/packaging/desktop/toolkit.toml" | sha256sum | cut -c1-16)"
  if [ "$(cat "$d/.eyahos-rev" 2>/dev/null)" = "$stamp" ]; then return; fi
  [ -d "$d/.git" ] || git init -q "$d"
  for try in 1 2 3; do git -C "$d" fetch -q --depth 1 "$url" "$rev" && break; [ $try -lt 3 ] || die "could not fetch $name"; sleep $((try * 5)); done
  git -C "$d" checkout -q -f FETCH_HEAD; git -C "$d" submodule update -q --init --recursive --depth 1
  [ "$(git -C "$d" rev-parse HEAD)" = "$rev" ] || die "$name: unexpected commit"
  # Four COSMIC programs are unchanged. They only get the toolkit of the tablet, like the changed ones.
  if grep -q 'pop-os/libcosmic' "$d/Cargo.lock" 2>/dev/null && [[ $url = https://github.com/pop-os/* ]]; then
    mkdir -p "$d/.cargo"; cp "$REPO/packaging/desktop/toolkit.toml" "$d/.cargo/config.toml"
    # Some locks have a slash after the name, as the launcher does.
    sed -i -E "s|(pop-os/libcosmic(\.git)?/?(\?[a-z]+=[^#\"]*)?#)[0-9a-f]{40}|\1$TOOLKIT|" "$d/Cargo.lock"
    [ -z "$(grep 'pop-os/libcosmic[^"]*#' "$d/Cargo.lock" | grep -v "#$TOOLKIT")" ] || die "$name: its Cargo.lock still names another toolkit"
  fi
  echo "$stamp" > "$d/.eyahos-rev"; echo "fetched $name ${rev:0:10}"
}
[ $# -gt 0 ] || die "usage: fetch.sh <name or group>..."
for want; do
  found=
  while IFS=$'\t' read -r name url rev group _; do
    [ "$want" = "$name" ] || [ "$want" = "$group" ] || continue
    found=1; get "$name" "$url" "$rev"
  done < <(rows)
  [ -n "$found" ] || die "no component or group is called $want"
done
