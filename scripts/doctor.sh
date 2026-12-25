#!/usr/bin/env bash
# Check that this PC can do the work. Changes nothing.
. "$(dirname "$0")/common.sh"
bad=0; ok() { echo "  ok       $*"; }; no() { echo "  MISSING  $*"; bad=1; }; hm() { echo "  note     $*"; }
echo "Needed for everything"
[ "$(uname -sm)" = "Linux x86_64" ] && ok "Linux on x86_64" || no "a PC with 64-bit Linux (this is $(uname -sm))"
for t in "python3:python3" "git:git" "curl:curl" "sha256sum:coreutils" "unshare:util-linux"; do command -v "${t%%:*}" >/dev/null && ok "${t%%:*}" || no "${t%%:*}, from the package ${t##*:}"; done
python3 -c 'import sys; sys.exit(sys.version_info < (3, 10))' 2>/dev/null && ok "Python 3.10 or newer" || no "Python 3.10 or newer"
docker info >/dev/null 2>&1 && ok "Docker, usable without root" || no "Docker that your user may use (docker info fails)"
echo "Needed for the image"
k=$(uname -r | cut -d. -f1,2); [ "$(printf '6.7\n%s\n' "$k" | sort -V | head -1)" = 6.7 ] && ok "kernel $k" || no "Linux 6.7 or newer (this is $k)"
grep -q "^$(id -un):" /etc/subuid && grep -q "^$(id -un):" /etc/subgid && command -v newuidmap >/dev/null && ok "user id ranges" || no "ranges for your user in /etc/subuid and /etc/subgid, and newuidmap (package uidmap)"
unshare --user --map-root-user --map-auto --mount true 2>/dev/null && ok "user namespaces" || no "user namespaces (on Ubuntu: sysctl kernel.apparmor_restrict_unprivileged_userns=0)"
g=$(df --output=avail -k "$WORK" | tail -1); g=$((g / 1000000)); [ "$g" -ge 40 ] && ok "$g GB free" || no "40 GB of free space (there are $g). 120 GB if you build everything"
echo "Needed for the tablet"
command -v heimdall >/dev/null && ok "heimdall $(heimdall version 2>/dev/null)" || no "heimdall 2.x, see docs/INSTALL.md"
echo "Only to build everything yourself"
m=$(awk '/MemTotal/{print int($2/1000000)}' /proc/meminfo); [ "$m" -ge 16 ] && ok "$m GB memory" || hm "$m GB memory; 16 GB or more is advised"
echo; [ $bad = 0 ] && echo "This PC is ready." || { echo "Something is missing."; exit 1; }
