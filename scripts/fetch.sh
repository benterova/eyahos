#!/usr/bin/env bash
# Download components at their pinned commits into work/src. Usage: fetch.sh <name or group>...
. "$(dirname "$0")/common.sh"
mkdir -p "$WORK/src"
TOOLKIT=4f4bd5f965d6260b148e8e9453f60c76b00334ce   # benterova/libcosmic, branch eyahos
BLOCKING=879a04b9709a5347dd528cf2d51caab6dcbfd24a  # benterova/blocking, branch eyahos: upstream 1.7.0 can leave its threads stuck
get() {
  local name=$1 url=$2 rev=$3 d="$WORK/src/$1" stamp=$3
  # Sources from pop-os are changed below, so another toolkit means another source.
  [[ $url != https://github.com/pop-os/* ]] || stamp="$rev $(echo "$TOOLKIT $BLOCKING" | cat - "$REPO/packaging/desktop/toolkit.toml" | sha256sum | cut -c1-16)"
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
    if grep -A1 '^name = "blocking"$' "$d/Cargo.lock" | grep -qx 'version = "1.7.0"'; then
      printf '\n[patch.crates-io]\nblocking = { git = "https://github.com/benterova/blocking", rev = "%s" }\n' "$BLOCKING" >> "$d/.cargo/config.toml"
      sed -i "/^name = \"blocking\"\$/,/^\$/{s|^source = .*|source = \"git+https://github.com/benterova/blocking?rev=$BLOCKING#$BLOCKING\"|;/^checksum = /d}" "$d/Cargo.lock"
    fi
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
