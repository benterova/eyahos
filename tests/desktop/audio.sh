# Starts PipeWire with an output that goes nowhere, and a stand-in for logind. To be sourced inside the container.
Q=$(dirname "${BASH_SOURCE[0]}")
dbus-daemon --session --fork --print-address=3 3> /tmp/system-bus; export DBUS_SYSTEM_BUS_ADDRESS=$(cat /tmp/system-bus)
python3 $Q/logind.py $T/logind.log & sleep .5
(pipewire & wireplumber & pipewire-pulse &) > $T/pipewire.log 2>&1
for i in $(seq 50); do pactl info >/dev/null 2>&1 && break; sleep .1; done
pactl load-module module-null-sink sink_name=null rate=48000 >/dev/null; pactl set-default-sink null
O="io.github.cosmic_ext.Audiobooks.Player /io/github/cosmic_ext/Audiobooks/Player io.github.cosmic_ext.Audiobooks.Player"
own() { busctl --user call $O Do s "$1" >/dev/null; sleep ${2:-.6}; }
state() { busctl --user call $O State | sed 's/^s "//; s/"$//; s/\\"/"/g; s/,"trouble":null//; s/,"at".*//'; }
mpris() { busctl --user get-property org.mpris.MediaPlayer2.audiobooks /org/mpris/MediaPlayer2 org.mpris.MediaPlayer2.Player $1; }
call() { gdbus call --session --dest org.mpris.MediaPlayer2.audiobooks --object-path /org/mpris/MediaPlayer2 --method org.mpris.MediaPlayer2.Player.$1 ${@:2} >/dev/null; sleep .5; }
sink() { pactl list short sinks | grep null | awk '{print "sink", $NF}'; }
cpu() { local p=$(pgrep -x ${1:0:15}) a b; a=$(awk '{print $14+$15}' /proc/$p/stat); w=$(awk '/ctxt/{s+=$2} END{print s}' /proc/$p/task/*/status); sleep $2; b=$(awk '{print $14+$15}' /proc/$p/stat); x=$(awk '/ctxt/{s+=$2} END{print s}' /proc/$p/task/*/status); echo "$1: $((b-a)) ticks and $((x-w)) wakeups in $2 s, $(awk '/^(Rss|Pss|Private_Dirty):/{printf "%s%d MB ",$1,$2/1024}' /proc/$p/smaps_rollup)"; }
