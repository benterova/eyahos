# Root, on the tablet: runs knob.py ($ARGS) against a blank Brave that is started the way the desktop starts applications.
exec 8>/run/lock/tab-test; flock -w 120 8 || { echo busy; exit 3; }; . /tmp/ue.sh; D=/home/ben/.cache/pw-fstest; rm -rf $D; U mkdir -p $D/data
UN=app-pwtest@t$RANDOM.service
trap 'U systemctl --user stop $UN 2>/dev/null; pkill -f user-data-dir=$D; sleep 1; rm -rf $D' EXIT; trap 'exit 4' TERM INT HUP PIPE
U systemd-run --user --quiet --collect --unit $UN --property=ExitType=cgroup --property=RuntimeMaxSec=70 -E WAYLAND_DISPLAY=$W -E XDG_DATA_HOME=$D/data /usr/bin/brave-browser-stable --class=pwtest --user-data-dir=$D --remote-debugging-port=9446 --mute-audio --no-first-run --no-default-browser-check --password-store=basic --autoplay-policy=no-user-gesture-required about:blank 8>&-
timeout ${MAX:-56} python3 -I /tmp/pw/${PY:-knob.py} $ARGS
