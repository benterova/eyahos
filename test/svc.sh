# Root, on the tablet: svc.sh old|new|off    the installed program, the one in /tmp/pw, or none
[ "$1" = new ] || systemctl stop fgdtest 2>/dev/null; [ "$1" = old ] && systemctl start foregroundd
[ "$1" = old ] || systemctl stop foregroundd
if [ "$1" = new ] && ! systemctl -q is-active fgdtest; then
  cp /tmp/pw/foregroundd /usr/local/libexec/foregroundd.test
  systemd-run --quiet --collect --unit fgdtest --property=StateDirectory=foregroundd-test --property=RuntimeDirectory=foregroundd --property=Nice=-5 --property=ExecStopPost="/usr/local/libexec/foregroundd.test --reset" -E FOREGROUND_CONF=/tmp/pw/foreground.conf /usr/local/libexec/foregroundd.test -v 8>&-
fi
exit 0
