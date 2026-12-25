#!/usr/bin/env bash
# image/dpkg-fonts.cfg must leave out what it says, and nothing that is the only face of a living script.
set -euo pipefail
cfg="$(dirname "$0")/../image/dpkg-fonts.cfg"
left_out() {
  local line pattern
  while read -r line; do
    pattern=${line#path-exclude=}; [ "$pattern" != "$line" ] || continue
    # shellcheck disable=SC2053
    [[ /usr/share/fonts/truetype/noto/$1.ttf != $pattern ]] || return 0
  done < "$cfg"
  return 1
}
fail() { echo "FAIL: $*"; exit 1; }
for f in NotoSans-Regular NotoSansMono-Regular NotoSerifTibetan-Regular NotoSerifNyiakengPuachueHmong-Regular NotoSerifDogra-Regular NotoSerifYezidi-Regular \
  NotoSerifAhom-Regular NotoSerifTangut-Regular NotoSansTifinagh-Regular NotoSansSymbols-Regular NotoSansSymbols2-Regular NotoSansMath-Regular NotoSansThai-Bold \
  NotoNaskhArabic-Regular NotoSansLinearBee-Regular; do ! left_out $f || fail "$f is left out"; done
for f in NotoSerif-Regular NotoSerifDisplay-Bold NotoSerifThai-Regular NotoSerifTamilSlanted-Bold NotoSansDisplay-Italic NotoSansTifinaghSIL-Regular \
  NotoSansCuneiform-Regular NotoSansLinearB-Regular; do left_out $f || fail "$f is kept"; done
echo ok
