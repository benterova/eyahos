#!/usr/bin/env bash
# packaging/desktop/tablet-power with stand-ins for everything it calls. The PC does not sleep and its screen stays on.
# "sleep" does not wait: it runs the next line of the file "later", which says what happens in that minute.
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"; t=$(mktemp -d); trap 'rm -rf "$t"' EXIT; mkdir "$t/bin" "$t/run" "$t/supply"
sed "s#/sys/class/power_supply/\*/status#$t/supply/status#" "$here/packaging/desktop/tablet-power" > "$t/power"
! grep -q /sys/ "$t/power"
stub() { { echo "#!/usr/bin/env bash"; echo "t='$t'"; cat; } > "$t/bin/$1"; chmod +x "$t/bin/$1"; }
stub systemctl <<'S'
echo "systemctl $*" >> "$t/log"
[ ! -e "$t/refuse" ]
S
stub loginctl <<'S'
case $1 in show-seat) echo 1 ;; *) echo "loginctl $*" >> "$t/log" ;; esac
S
stub wlopm <<'S'
if [ $# = 0 ]; then echo "DSI-1 $(cat "$t/screen")"; else echo "wlopm $1" >> "$t/log"; echo "${1#--}" > "$t/screen"; fi
S
stub pactl <<'S'
printf '40\talsa_output\tPipeWire\ts16le 2ch 48000Hz\t%s\n' "$(cat "$t/sink")"
S
stub busctl <<'S'
case " $* " in *" get-property "*" BlockInhibited ") echo "s \"handle-power-key$(cat "$t/inhibit")\"" ;; *) exit 1 ;; esac
S
stub sleep <<'S'
echo "sleep $1" >> "$t/log"
[ "$(grep -c '^sleep 60$' "$t/log")" -lt 20 ] || { echo "never ends" >> "$t/log"; kill $PPID; }
[ "$1" = 60 ] || exit 0
now=$(head -1 "$t/later"); sed -i 1d "$t/later"; cd "$t"; eval "$now"
S
export PATH="$t/bin:$PATH" XDG_RUNTIME_DIR="$t/run"
SH=${POWER_SH:-/bin/sh}; export SH
# state <screen> <battery status> <sink state>, then what happens in each minute
state() { rm -f "$t/log" "$t/refuse" "$t/run"/*; echo "$1" > "$t/screen"; echo "$2" > "$t/supply/status"; echo "$3" > "$t/sink"; echo > "$t/inhibit"; shift 3; printf '%s\n' "$@" > "$t/later"; : > "$t/log"; }
run() { "$SH" "$t/power" "$@" || true; }
expect() { [ "$(cat "$t/log")" = "$1" ] || { echo "FAIL: $2"; cat "$t/log"; exit 1; }; }
S='systemctl --no-ask-password suspend'; M='sleep 60'; O='wlopm --off'

state off Discharging SUSPENDED; run idle-suspend; expect "$O"$'\n'"$S" "idle: sleeps at once"
state on Discharging SUSPENDED; run idle-suspend; expect "$O"$'\n'"$S" "idle with the screen on: turns it off, does not lock"
state off Discharging RUNNING : : 'echo IDLE > sink'; run idle-suspend
expect "$O"$'\n'"$M"$'\n'"$M"$'\n'"$M"$'\n'"$S" "sound: sleeps in the minute after it ends"
state off Discharging RUNNING : 'echo on > screen'; run idle-suspend
expect "$O"$'\n'"$M"$'\n'"$M" "the user turns the screen on: ends without sleeping"
state off Discharging SUSPENDED : 'echo > inhibit'; echo :sleep > "$t/inhibit"; run idle-suspend
expect "$O"$'\n'"$M"$'\n'"$M"$'\n'"$S" "an inhibitor: does not ask until it is gone"
state off Discharging SUSPENDED : 'rm refuse'; : > "$t/refuse"; run idle-suspend
expect "$O"$'\n'"$S"$'\n'"$M"$'\n'"$S"$'\n'"$M"$'\n'"$S" "logind refuses: tries again"
state off Discharging RUNNING 'echo Charging > supply/status; echo IDLE > sink' 'echo Discharging > supply/status'; run idle-suspend
expect "$O"$'\n'"$M"$'\n'"$M"$'\n'"$S" "plugged in meanwhile: stays awake until it is unplugged"
state off Charging RUNNING 'echo IDLE > sink'; run idle-suspend
expect "$O"$'\n'"$M"$'\n'"$S" "cosmic-idle asks while charging: sleeps"
# A second run starts while the first one waits
state off Discharging RUNNING '"$SH" "$t/power" idle-suspend' 'echo IDLE > sink'; run idle-suspend
expect "$O"$'\n'"$M"$'\n'"$O"$'\n'"$M"$'\n'"$S" "a second run: only that one sleeps, the first one ends"

state on Discharging SUSPENDED; run
expect $'loginctl lock-session\nsleep 0.3\n'"$O"$'\n'"$M"$'\n'"$S" "power button: locks, sleeps a minute later"
state on Charging SUSPENDED : 'echo Discharging > supply/status'; run
expect $'loginctl lock-session\nsleep 0.3\n'"$O"$'\n'"$M"$'\n'"$M"$'\n'"$S" "power button while charging: waits"
state off Discharging SUSPENDED; run idle; expect 'loginctl lock-session' "lock command: only locks"
state on Discharging SUSPENDED; run locked; expect '' "not locked: leaves the screen on"
state on Discharging SUSPENDED; : > "$t/run/cosmic-greeter-1.lock"; run locked
expect "$O"$'\n'"$M"$'\n'"$S" "locked: turns the screen off"
echo ok
