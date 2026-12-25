#!/usr/bin/env bash
# packaging/desktop/ondemand with stand-ins for busctl, systemd-run, systemctl and the programs. Nothing is started on the PC.
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"; t=$(mktemp -d); trap 'rm -rf "$t"' EXIT; mkdir "$t/bin" "$t/real"
sed "s#^n=\${0\#\#\*/}; p=/usr/lib/cosmic-tablet/bin/\$n#n=\${0\#\#*/}; p=$t/real/\$n#" "$here/packaging/desktop/ondemand" > "$t/bin/cosmic-launcher"
cat > "$t/bin/busctl" <<S
#!/bin/sh
case " \$* " in
  *" status "*) test -e "$t/up" ;;
  *) test -e "$t/up" || exit 1; echo "call \$*" >> "$t/log" ;;
esac
S
cat > "$t/bin/systemd-run" <<S
#!/bin/sh
case " \$* " in *" -p KillMode=process "*) ;; *) echo "no KillMode" >> "$t/log" ;; esac
[ ! -e "$t/loaded" ] || { echo "Unit was already loaded" >&2; exit 1; }
echo started >> "$t/log"; : > "$t/up"
S
printf '#!/bin/sh\necho "systemctl $*" >> "%s/log"; : > "%s/up"\n' "$t" "$t" > "$t/bin/systemctl"
printf '#!/bin/sh\necho "program $*" >> "%s/log"\n' "$t" > "$t/real/cosmic-launcher"
chmod +x "$t"/bin/* "$t"/real/*
export PATH="$t/bin:$PATH"; unset XDG_ACTIVATION_TOKEN
call="call --user --auto-start=no call com.system76.CosmicLauncher /com/system76/CosmicLauncher org.freedesktop.DbusActivation Activate a{sv}"
expect() { [ "$(cat "$t/log")" = "$1" ] || { echo "FAIL: $2"; cat "$t/log"; exit 1; }; rm "$t/log"; }
"$t/bin/cosmic-launcher"; expect $'started\nprogram ' "first start"
"$t/bin/cosmic-launcher"; expect "$call 0" "running: one call"
XDG_ACTIVATION_TOKEN=abc "$t/bin/cosmic-launcher"; expect "$call 1 activation-token s abc" "running, with a token"
"$t/bin/cosmic-launcher" alt-tab; expect "program alt-tab" "with arguments"
# Stopped, but a program that was opened from it keeps the unit loaded
rm "$t/up"; : > "$t/loaded"
"$t/bin/cosmic-launcher"; expect $'systemctl --user start cosmic-launcher\nprogram ' "the unit is still loaded"
echo ok
