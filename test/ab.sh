. /tmp/fglib.sh; . /tmp/fgpower.sh
fgon(){ systemd-run --quiet --collect --unit fgdtest --property=ExecStopPost="/tmp/foregroundd --reset" -E FOREGROUND_CONF=/tmp/fg.conf /tmp/foregroundd -v 8>&-; sleep .7; }
# also turns the CPU controller for single applications off again, as it is without this program
fgoff(){ systemctl stop fgdtest 2>/dev/null; echo -cpu | tee $A/app-*.slice/cgroup.subtree_control $A/cgroup.subtree_control >/dev/null 2>&1; }
restore_(){ fgoff; }
# scrolling: swipes with short pauses on a window that redraws for every movement
scroll(){ local t=$(date +%s); app fgbench /tmp/fgbench frames --touch --secs $1 --work ${2:-2} --app-id fgbench; sleep 1.6; psnap > /tmp/fgp.a
 python3 /tmp/fgswipes.py 8>&- & local tp=$!
 sleep $(python3 -c "print($1-2.2)"); psnap >/tmp/fgp.b; kill $tp 2>/dev/null; while pgrep -f 'fgbench frames' >/dev/null; do sleep .2; done; sleep .3
 echo "$(U journalctl --user --since "@$t" -o cat --no-pager -g 'frames=' | tail -1) | $(pdiff /tmp/fgp.a /tmp/fgp.b)"; }
# time from the start command to the first window, in ms: start <unit name> <window name> <command...>
start(){ local u=app-$1@t$RANDOM$RANDOM.service w=$2 r; shift 2; r=$(timeout 25 sudo -n -u ben env XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY=$W DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus /tmp/fgbench launch "$w" systemd-run --user --quiet --collect --unit "$u" -E WAYLAND_DISPLAY=$W -E DISPLAY=:1 --property=ExitType=cgroup "$@" 8>&- </dev/null | head -1)
 sleep 1; U systemctl --user stop "$u" 2>/dev/null; pkill -f 'user-data-dir=/var/tmp/fgb1' ; sleep .6; echo ${r:-none}; }
files(){ start com.system76.CosmicFiles CosmicFiles cosmic-files; }; term(){ start com.system76.CosmicTerm CosmicTerm cosmic-term; }
brave(){ start brave_browser brave brave-browser --user-data-dir=/var/tmp/fgb1 --no-first-run --no-default-browser-check --password-store=basic about:blank; }
# the browser on the test page with real swipes, statistics from the browser itself
web(){ local t=$(date +%s); U /tmp/fgbench guard --secs $(($1+9)) 8>&- & app fgtest python3 /tmp/fgbrowser.py $1 ${BIN:-/opt/brave.com/brave/brave} --class=fgtest $FLAGS; sleep 5; psnap >/tmp/fgp.a; python3 /tmp/fgswipes.py 8>&- & local tp=$!; sleep $(($1-1)); psnap >/tmp/fgp.b; kill $tp; sleep 3
 while pgrep -f fgbrowser.py >/dev/null; do sleep .3; done; U journalctl --user --since "@$t" -o cat --no-pager -g BROWSER | sed 's/BROWSER //'; pdiff /tmp/fgp.a /tmp/fgp.b; }
# a hidden application at work: busy <number> <percent of a core>
busy(){ app fgbusy$1 /opt/brave.com/brave/brave --class=fgbusy$1 --user-data-dir=/var/tmp/fgb$1 --no-first-run --no-default-browser-check --password-store=basic "file:///tmp/fgbusy.html#$2"; sleep 5; }
