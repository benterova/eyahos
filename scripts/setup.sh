#!/usr/bin/env bash
# Ask the few questions and write eyahos.conf. An agent can write the file itself instead, see eyahos.conf.example.
. "$(dirname "$0")/common.sh"
[ ! -e "$CONF" ] || die "$CONF exists already. Change it there, or move it away first"
ask() { local a; read -r -p "$1 [$2]: " a; printf %s "${a:-$2}"; }
u=$(ask "Name of the account on the tablet" tablet); n=$(ask "Name of the tablet in the network" eyahos)
while :; do read -r -s -p "Passcode, digits only, 6 or more: " p; echo; [[ $p =~ ^[0-9]{6,}$ ]] || { echo "Digits only, and at least 6."; continue; }; read -r -s -p "Once more: " q; echo; [ "$p" = "$q" ] && break; echo "They differ."; done
d=; for k in "$HOME"/.ssh/id_ed25519.pub "$HOME"/.ssh/id_rsa.pub; do [ -f "$k" ] && { d=$k; break; }; done
k=$(ask "Public SSH key, or none" "${d:-none}"); [ "$k" != none ] || k=
z=$(ask "Time zone" "$(timedatectl show -p Timezone --value 2>/dev/null || echo Etc/UTC)"); l=$(ask "Language" en_US.UTF-8); e=$(ask "Extras: brave, tailscale, or none" brave); [ "$e" != none ] || e=
(umask 077; printf 'TABLET_USER=%q\nTABLET_PIN=%q\nTABLET_NAME=%q\nSSH_KEY=%q\nTIMEZONE=%q\nLOCALE=%q\nEXTRAS=%q\n' "$u" "$p" "$n" "$k" "$z" "$l" "$e" > "$CONF")
echo "written to $CONF, readable only for you"
