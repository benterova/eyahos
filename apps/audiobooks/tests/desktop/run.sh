#!/bin/bash
# Runs a test in a container without network. Usage: run.sh player | run.sh <script> [WxH]    BIN: folder of the programs
# The scripts with a window use the nested compositor of cosmic/test. Output and screenshots go to cosmic/out/test/audiobooks-<name>.
Q="$(cd "$(dirname "$0")" && pwd)"; H="$(cd "$Q/../../../.." && pwd)"; n=$1; O=$H/out/test/audiobooks-$n${TAG:-}; rm -rf "$O"; mkdir -p "$O/home"
B=${BIN:-$H/out/target-audiobooks-amd64/x86_64-unknown-linux-gnu/release}
D=(docker run --rm --init --network none --cpus "${JOBS:-4}" --shm-size 512m --user 1000:1000 -v "$H:$H" -e "T=$O" -e SPEECH -e LOG -e SOFT -e "COMP=${COMP:-$H/out/bin/comp-x86_64/cosmic-comp}" -e TOUCH="$H/test/touch.py" ${EXTRA:-})
if [ "$n" = player ]; then
  "${D[@]}" -e "HOME=$O/home" -e "PATH=$B:$B/examples:/usr/bin:/bin" cosmic-tab-test-call bash -c 'mkdir -m700 /tmp/r; export XDG_RUNTIME_DIR=/tmp/r; exec dbus-run-session -- bash "$0"' "$Q/player.sh"
else
  "${D[@]}" -e "HOME=$O/home" cosmic-tab-test-call "$H/test/run-nested.sh" "$B:$B/examples" "${2:-1280x800}" "$Q/$n.sh"
fi
