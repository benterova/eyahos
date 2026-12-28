#!/usr/bin/env bash
# packaging/desktop/tablet-power with stand-ins for everything it calls. The PC does not sleep and its screen stays on.
# "sleep" does not wait: it runs the next line of the file "later", which says what happens in that minute.
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"; t=$(mktemp -d); trap 'rm -rf "$t"' EXIT; mkdir "$t/bin" "$t/run" "$t/supply" "$t/stats"
sed "s#/sys/class/power_supply/\*/status#$t/supply/status#; s#/sys/power/suspend_stats/#$t/stats/#g" "$here/packaging/desktop/tablet-power" > "$t/power"
! grep -q /sys/ "$t/power"
stub() { { echo "#!/usr/bin/env bash"; echo "t='$t'"; cat; } > "$t/bin/$1"; chmod +x "$t/bin/$1"; }
stub systemctl <<'S'
echo "systemctl $*" >> "$t/log"
[ ! -e "$t/refuse" ] || exit 1
[ ! -e "$t/asleep" ] || { echo "asked during a sleep" >> "$t/log"; exit 1; }
S
stub loginctl <<'S'
case $1 in show-seat) echo 1 ;; *) echo "loginctl $*" >> "$t/log" ;; esac
S
stub wlopm <<'S'
if [ $# = 0 ]; then
  [ ! -e "$t/look" ] || { echo >> "$t/looks"; [ "$(wc -l < "$t/looks")" -lt "$(cat "$t/look")" ] || echo on > "$t/screen"; }
  echo "DSI-1 $(cat "$t/screen")"
else echo "wlopm $1" >> "$t/log"; echo "${1#--}" > "$t/screen"; fi
S
stub pactl <<'S'
printf '40\talsa_output\tPipeWire\ts16le 2ch 48000Hz\t%s\n' "$(cat "$t/sink")"
S
stub busctl <<'S'
case " $* " in *" get-property "*" BlockInhibited ") echo "s \"handle-power-key$(cat "$t/inhibit")\"" ;;
  *" get-property "*" PreparingForSleep ") [ ! -e "$t/no-logind" ] || exit 1; [ -e "$t/asleep" ] && echo "b true" || echo "b false" ;; *) exit 1 ;; esac
S
stub sleep <<'S'
# The short waits of the 20 silent seconds: one line of the file "soon" for each
if [ "$1" = 2 ]; then echo >> "$t/short"; now=$(head -1 "$t/soon"); sed -i 1d "$t/soon"; cd "$t"; eval "$now"; exit 0; fi
echo "sleep $1" >> "$t/log"
[ "$(grep -c '^sleep 60$' "$t/log")" -lt 20 ] || { echo "never ends" >> "$t/log"; kill $PPID; }
[ "$1" = 60 ] || exit 0
now=$(head -1 "$t/later"); sed -i 1d "$t/later"; cd "$t"; eval "$now"
S
export PATH="$t/bin:$PATH" XDG_RUNTIME_DIR="$t/run"
SH=${POWER_SH:-/bin/sh}; export SH
# state <screen> <battery status> <sink state>, then what happens in each minute
# slept: a sleep began and ended in this minute. broken: the kernel broke one off. The kernel counts both.
state() { rm -f "$t/short" "$t/log" "$t/refuse" "$t/asleep" "$t/look" "$t/looks" "$t/no-logind" "$t/run"/*; echo 3 > "$t/stats/success"; echo 1 > "$t/stats/fail"; echo "$1" > "$t/screen"; echo "$2" > "$t/supply/status"; echo "$3" > "$t/sink"; echo > "$t/inhibit"; : > "$t/soon"; shift 3; printf '%s\n' "$@" > "$t/later"; : > "$t/log"; }
slept='echo $(($(cat stats/success) + 1)) > stats/success'; broken='echo $(($(cat stats/fail) + 1)) > stats/fail'
on='echo on > screen'; end="$slept; $on"   # the power button ended the sleep, and the screen came on
run() { "$SH" "$t/power" "$@" || true; }
# expect <what the log must say, one letter for each line> <name of the case>
expect() {
  local want='' c i; for ((i = 0; i < ${#1}; i++)); do
    case ${1:i:1} in O) c='wlopm --off' ;; M) c='sleep 60' ;; S) c='systemctl --no-ask-password suspend' ;; L) c=$'loginctl lock-session\nsleep 0.3' ;; esac
    want+="$c"$'\n'
  done
  [ "$(cat "$t/log")" = "${want%$'\n'}" ] || { echo "FAIL: $2"; cat "$t/log"; exit 1; }
}

state off Discharging SUSPENDED "$end"; run idle-suspend; expect OSM "idle: sleeps at once"
state on Discharging SUSPENDED "$end"; run idle-suspend; expect OSM "idle with the screen on: turns it off, does not lock"
state off Discharging RUNNING : : 'echo IDLE > sink' "$end"; run idle-suspend; expect OMMMSM "sound: sleeps in the minute after it ends"
state off Discharging RUNNING : "$on"; run idle-suspend; expect OMM "the user turns the screen on: ends without sleeping"
state off Discharging SUSPENDED : 'echo > inhibit' "$end"; echo :sleep > "$t/inhibit"; run idle-suspend
expect OMMSM "an inhibitor: does not ask until it is gone"
state off Discharging SUSPENDED : 'rm refuse' "$end"; : > "$t/refuse"; run idle-suspend; expect OSMSMSM "logind refuses: tries again"
state off Discharging RUNNING 'echo Charging > supply/status; echo IDLE > sink' 'echo Discharging > supply/status' "$end"; run idle-suspend
expect OMMSM "plugged in meanwhile: stays awake until it is unplugged"
state off Charging RUNNING 'echo IDLE > sink' "$end"; run idle-suspend; expect OMSM "cosmic-idle asks while charging: sleeps"
# A second run starts while the first one waits
state off Discharging RUNNING '"$SH" "$t/power" idle-suspend' 'echo IDLE > sink' "$end"; run idle-suspend
expect OMOMSM "a second run: only that one sleeps, the first one ends"

# After a sleep. "slept" alone leaves the screen off.
state off Discharging SUSPENDED "$slept" : "$slept" : "$end"; run idle-suspend; expect OSMMSMMSM "wakes by itself: sleeps again after a whole minute awake"
state off Discharging SUSPENDED "$broken" : "$end"; run idle-suspend; expect OSMMSM "the kernel breaks the sleep off: tries again after a whole minute"
state off Discharging SUSPENDED "$slept" "$on"; run idle-suspend; expect OSMM "power button, screen not on yet at the next check: does not sleep"
state off Discharging SUSPENDED "$broken" "$on"; run idle-suspend; expect OSMM "power button while falling asleep: does not sleep"
state off Discharging SUSPENDED ': > asleep' "rm asleep; $slept" "$on"; run idle-suspend; expect OSMMM "the sleep is not over for logind: does not ask"
state off Discharging SUSPENDED "$slept; echo Charging > supply/status" : 'echo Discharging > supply/status' "$end"; run idle-suspend
expect OSMMMSM "woken by the charger: stays awake until it is unplugged"
state off Discharging SUSPENDED "$slept; $on; \"\$SH\" \"\$t/power\"" : "$end"; run idle-suspend
expect OSMLOMSM "power button wakes and is pressed again: only the new run goes on"
state off Discharging SUSPENDED "$on"; echo 2 > "$t/look"; run idle-suspend; expect OM "the screen comes on during the questions: does not sleep"
state off Discharging RUNNING 'echo IDLE > sink' : "$on"; : > "$t/no-logind"; run idle-suspend; expect OMMM "logind does not answer: does not sleep"

state off Discharging IDLE : "$end"; printf '%s\n' : : 'echo RUNNING > sink' > "$t/soon"; echo 'echo IDLE > sink' > "$t/later"; echo "$end" >> "$t/later"
run idle-suspend; expect OMSM "the gap between two songs: does not sleep in it"
state off Discharging IDLE "$end"; run idle-suspend; expect OSM "silence"; [ "$(wc -l < "$t/short")" = 10 ] || { echo "FAIL: 20 seconds of silence"; exit 1; }
state off Discharging IDLE; printf '%s\n' : 'echo other > run/tablet-power-token' > "$t/soon"; run idle-suspend; expect OM "a newer run took over during the silence: does not sleep"
state off Discharging IDLE "$on"; printf '%s\n' : 'echo Charging > supply/status' > "$t/soon"; run idle-suspend; expect OM "plugged in during the silence: does not sleep"

state on Discharging SUSPENDED : "$end"; run; expect LOMSM "power button: locks, sleeps a minute later"
state on Discharging SUSPENDED "$slept" "$on"; run; expect LOMM "power button, then another sleep in the first minute: does not sleep right after it"
state on Charging SUSPENDED : 'echo Discharging > supply/status' "$end"; run; expect LOMMSM "power button while charging: waits"
state off Discharging SUSPENDED; run idle; [ "$(cat "$t/log")" = 'loginctl lock-session' ] || { echo "FAIL: lock command: only locks"; exit 1; }
state on Discharging SUSPENDED; run locked; expect '' "not locked: leaves the screen on"
state on Discharging SUSPENDED : "$end"; : > "$t/run/cosmic-greeter-1.lock"; run locked; expect OMSM "locked: turns the screen off"
echo ok
