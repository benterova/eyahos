# Source this as root on the tablet after /tmp/ue.sh. Starts test windows the way the desktop starts applications.
# The screen is shared with other testers: every visible run happens inside "held", at most about 60 seconds, with a pause after it.
A=/sys/fs/cgroup/user.slice/user-1000.slice/user@1000.service/app.slice
app(){ local n=$1; shift; U systemd-run --user --quiet --collect --unit "app-$n@t$RANDOM$RANDOM.service" -E WAYLAND_DISPLAY=$W --property=ExitType=cgroup "$@" 8>&-; }
frames(){ local t; t=$(date +%s); app fgbench /tmp/fgbench frames "$@" --app-id fgbench; sleep 1; while pgrep -f "fgbench frames" >/dev/null; do sleep .3; done; sleep .3; U journalctl --user --since "@$t" -o cat --no-pager -g "frames=" | tail -1; }
hog(){ app fghog /tmp/fgbench hog --app-id fghog --secs 58 "$@"; sleep 2; }
nohog(){ pkill -f 'fgbench hog'; sleep 1; }
build(){ # like a compiler run: several processes that start, use CPU, memory and files, and end
 systemd-run --quiet --collect --property=RuntimeMaxSec=58 --unit fgbuild --slice "${1:-system.slice}" bash -c 'for j in 1 2 3 4 5 6 7 8; do (while :; do head -c 6000000 /opt/brave.com/brave/brave | xz -3 -T1 > /tmp/fgb.$j; python3 -c "import ast,inspect,argparse; ast.dump(ast.parse(inspect.getsource(argparse)))" ; done) & done; wait' 8>&-; sleep 2; }
nobuild(){ systemctl stop fgbuild 2>/dev/null; rm -f /tmp/fgb.*; sleep .5; }
# A script whose connection is gone must not wait on and open windows later, so this gives up after a while.
# A real finger raises the touchscreen's interrupt count, test touches do not: then everything stops at once.
finger(){ awk '/chipone/{print $2}' /proc/interrupts; }
screenlock(){ exec 8>/run/screen.lock; flock -w ${WAIT:-80} 8 || { echo "screen in use"; exit 3; }; . /tmp/ue.sh; W0=$(finger)
 ( exec 8>&-; while sleep .5; do [ $(( $(finger) - W0 )) -gt 2 ] && { rm -f /tmp/fgbench.front; pkill -x fgbench; pkill -f 'user-data-dir=/var/tmp/fg'; systemctl stop fgbuild fgdtest; echo "STOPPED: a finger touched the screen"; kill -TERM $$; break; }; done ) & WATCH=$!; }
cleanup(){ [ -n "$WATCH" ] && kill $WATCH 2>/dev/null; pkill -x fgbench; pkill -f 'user-data-dir=/var/tmp/fg'; systemctl stop fgbuild fgdtest 2>/dev/null; sleep 1; rm -rf /var/tmp/fgb[0-9]* /var/tmp/fgprofile*; type restore_ >/dev/null 2>&1 && restore_; }
screenfree(){ cleanup; WATCH=; flock -u 8; exec 8>&-; sleep ${GAP:-11}; }
trap cleanup EXIT; trap 'exit 4' TERM INT HUP PIPE
