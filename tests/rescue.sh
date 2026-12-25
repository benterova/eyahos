#!/usr/bin/env bash
# Tests scripts/tablet.py against a make-believe tablet: busybox with telnetd in its own network, and files instead of partitions.
# Needs no tablet and cannot reach one. Usage: tests/rescue.sh <static busybox for this PC>
set -euo pipefail
R="$(cd "$(dirname "$0")/.." && pwd)"; B="$(realpath "${1:?busybox}")"
if [ -z "${INSIDE:-}" ]; then T=$(mktemp -d); trap 'rm -rf "$T"' EXIT; INSIDE=1 T=$T unshare -rnm --pid --fork --kill-child "$0" "$B"; exit; fi
F=$T/root; mkdir -p "$F"/{bin,dev/pts,proc/device-tree,proc/sys/vm,sys/class/block,tmp}; cp "$B" "$F/bin/busybox"; chroot "$F" /bin/busybox --install -s /bin
mount -t devpts devpts "$F/dev/pts" -o newinstance,ptmxmode=0666; ln -s pts/ptmx "$F/dev/ptmx"; for n in null zero; do touch "$F/dev/$n"; mount --bind /dev/$n "$F/dev/$n"; done
part() { mkdir "$F/sys/class/block/$1"; printf 'DEVNAME=%s\nPARTNAME=%s\n' "$1" "$2" > "$F/sys/class/block/$1/uevent"; echo "$3" > "$F/sys/class/block/$1/size"; }
n=1; for p in efs persist modemst1 boot; do head -c $((n * 700000 / 512 * 512)) /dev/urandom > "$F/dev/sda$n"; part sda$n $p $((n * 700000 / 512)); n=$((n + 1)); done
truncate -s 20G "$F/dev/sda35"; part sda35 userdata $((20 * 2097152)); mkdir "$F/sys/class/block/sda"; : > "$F/sys/class/block/sda/uevent"
printf 'samsung,gta9pwifi\0qcom,sm6375\0' > "$F/proc/device-tree/compatible"; printf 'Samsung Galaxy Tab A9+\0' > "$F/proc/device-tree/model"; echo "tmpfs /run tmpfs rw 0 0" > "$F/proc/mounts"
ip link set lo up; ip addr add 172.16.42.1/24 dev lo
PATH=/bin:/sbin:/usr/bin:/usr/sbin chroot "$F" /bin/telnetd -F -b 172.16.42.1 -l /bin/sh & sleep 1
t() { python3 "$R/scripts/tablet.py" "$@"; }
no() { if t "$@" > "$T/out" 2>&1; then echo "FAIL: should have refused: $*"; exit 1; else echo "refused: $(tail -1 "$T/out")"; fi; }
I=$T/image; truncate -s 200M "$I"; "$(command -v mke2fs || echo /usr/sbin/mke2fs)" -q -t ext4 "$I"; dd if=/dev/urandom of="$I" bs=1M seek=100 count=60 conv=notrunc status=none
t wait 5; t check; t backup "$T/backup"; for i in 1 2 3 4; do cmp "$F/dev/sda$i" "$T/backup/$(sed -n 's/^PARTNAME=//p' "$F/sys/class/block/sda$i/uevent").img"; done
no backup "$T/backup"
truncate -s 3M "$T/bad"; no install "$T/bad"
echo "/dev/sda35 /newroot ext4 rw 0 0" >> "$F/proc/mounts"; no install "$I"; sed -i '$d' "$F/proc/mounts"
printf 'samsung,other\0' > "$F/proc/device-tree/compatible"; no install "$I"; no backup "$T/b2"; printf 'samsung,gta9pwifi\0' > "$F/proc/device-tree/compatible"
[ "$(head -c 4096 "$F/dev/sda35" | tr -d '\0' | wc -c)" = 0 ] || { echo "FAIL: something was written"; exit 1; }
t install "$I"; cmp -n "$(stat -c %s "$I")" "$I" "$F/dev/sda35"; echo ALL_PASSED
