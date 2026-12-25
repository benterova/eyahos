#!/bin/bash
# Tests the player without a window. Usage, from the host: tests/desktop/run.sh player
. $(dirname $0)/audio.sh; X=$HOME/Audiobooks; mkdir -p "$X/Ada Example/The Long Rain" $X/speech; S=$(dirname $0)/../data
for i in 1 2 3 4; do cp $S/vbr.mp3 "$X/Ada Example/The Long Rain/0$i - Part $i.mp3"; done; cp $S/chapters.m4b $X/; cp ${SPEECH:-$S}/*.m4a $X/speech 2>/dev/null
scan; R=$(scan 2>/dev/null | awk -F'\t' '/Long Rain/{print $1}'); G=$(scan 2>/dev/null | awk -F'\t' '/Tone Garden/{print $1}')
RUST_LOG=info audiobooks-player 2> $T/player.log & sleep 1
echo "== load without playing"; own "{\"Load\":{\"book\":\"$R\",\"play\":false}}"; state; sink; mpris PlaybackStatus; cat $T/logind.log 2>/dev/null
echo "== play"; own '"Play"' 1.5; state; sink; mpris PlaybackStatus; mpris Metadata; mpris Position; cat $T/logind.log
pw-record --target null -P '{ stream.capture.sink=true }' --rate 48000 $T/rec.wav & R2=$!; sleep 4; kill $R2; echo "== after 4 s more (files of 4 s)"; state; mpris Metadata | grep -o '"xesam:album" s "[^"]*"'
echo "== next, previous, previous, seek"; call Next; state; mpris Position; call Previous; state; call Previous; state; call Seek 1500000; mpris Position
echo "== speed 2 and boost"; own '{"Speed":2.0}'; own '{"Boost":6.0}' ; state; mpris Rate
echo "== pause"; call Pause; sleep 1; state; sink; mpris PlaybackStatus; cat $T/logind.log; cpu audiobooks-player 5
echo "== saved"; cat $HOME/.local/share/io.github.cosmic_ext.Audiobooks/progress/$R.json; echo
echo "== end of chapter timer"; own '{"Speed":1.0}'; own "{\"Load\":{\"book\":\"$G\",\"play\":true}}" .3; own '{"Sleep":"Chapter"}' .2; state; sleep 2.5; state
echo "== to the end"; own '{"Seek":7000}' .1; own '"Play"' 2; state; mpris PlaybackStatus
echo "== killed while it plays"; own '"Play"' 1; pkill -9 -x audiobooks-play; sleep .3; cat $HOME/.local/share/io.github.cosmic_ext.Audiobooks/progress/$G.json; echo; cat $T/logind.log
audiobooks-player 2>> $T/player.log & sleep 1; own "{\"Load\":{\"book\":\"$G\",\"play\":true}}"
echo "== the file is gone"; mv $X/speech /tmp/; H=$(scan 2>/dev/null | awk -F'\t' '/vbr|hev2|he\t/{print $1; exit}'); mv "$X/Ada Example" $X/away; own "{\"Load\":{\"book\":\"$R\",\"play\":true}}" 1; state; mv $X/away "$X/Ada Example"
echo "== stop"; call Stop; sleep 1; pgrep -x audiobooks-play || echo "the player has ended"; sink; tail -5 $T/player.log
