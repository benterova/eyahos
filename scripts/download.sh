#!/usr/bin/env bash
# Get the finished packages and boot images of this version from GitHub, instead of building them.
. "$(dirname "$0")/common.sh"
V="$(cat "$REPO/VERSION")"; U="https://github.com/benterova/eyahos/releases/download/v$V"; A="eyahos-$V-prebuilt.tar.zst"
T=$(mktemp -d "$WORK/download.XXXX"); trap 'rm -rf "$T"' EXIT
curl -fL --retry 4 -o "$T/$A" "$U/$A" || die "there is no finished download for version $V. Build it yourself: ./eyahos build"
curl -fsSL --retry 4 -o "$T/SHA256SUMS" "$U/SHA256SUMS"; want=$(awk -v f="$A" '$2==f{print $1}' "$T/SHA256SUMS"); [ -n "$want" ] || die "the release has no checksum for $A"
[ "$(sha256sum "$T/$A" | cut -d' ' -f1)" = "$want" ] || die "the download is damaged or was changed"
tar --zstd -xf "$T/$A" -C "$OUT" --no-same-owner; "$REPO/scripts/container.sh"; echo "Next: ./eyahos image"
