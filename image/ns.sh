#!/usr/bin/env bash
# Run a command as root inside the arm64 system tree, in a private user namespace. Usage: ns.sh <root folder> <command...>
# The ARM emulator is registered only inside that namespace, so the PC is not changed and no root rights are needed.
set -euo pipefail
[ -x "${EYAHOS_QEMU:?}" ] || { echo "no ARM emulator at $EYAHOS_QEMU" >&2; exit 1; }
NS_ROOT="$(realpath "$1")"; export NS_ROOT EYAHOS_QEMU; shift
# shellcheck disable=SC2016
exec unshare --user --map-root-user --map-auto --mount --pid --fork --kill-child --uts --ipc bash -c '
set -e
mount -t binfmt_misc none /proc/sys/fs/binfmt_misc
printf "%s" ":arm64ns:M::\x7fELF\x02\x01\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x02\x00\xb7\x00:\xff\xff\xff\xff\xff\xff\xff\x00\xff\xff\xff\xff\xff\xff\xff\xff\xfe\xff\xff\xff:$EYAHOS_QEMU:F" > /proc/sys/fs/binfmt_misc/register
mount --bind "$NS_ROOT" "$NS_ROOT"; cd "$NS_ROOT"; mkdir -p proc sys dev tmp run
mount -t proc proc proc
mount -t tmpfs -o mode=0755 tmpfs dev; mkdir -p dev/pts dev/shm; chmod 1777 dev/shm; mount -t devpts devpts dev/pts -o newinstance,ptmxmode=0666; ln -s pts/ptmx dev/ptmx
for n in null zero full random urandom tty; do touch dev/$n; mount --bind /dev/$n dev/$n; done
ln -s /proc/self/fd dev/fd; for n in 0:stdin 1:stdout 2:stderr; do ln -s "/proc/self/fd/${n%:*}" "dev/${n#*:}"; done
mount -t tmpfs -o mode=0755 tmpfs run
mkdir -p run/resolv; cp -L /etc/resolv.conf run/resolv/r
[ -e etc/resolv.conf ] || touch etc/resolv.conf
mount --bind run/resolv/r "$(realpath -m etc/resolv.conf)" 2>/dev/null || cp -L /etc/resolv.conf etc/resolv.conf
exec chroot . /usr/bin/env -i HOME=/root PATH=/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C.UTF-8 DEBIAN_FRONTEND=noninteractive "$@"
' _ "$@"
