# The light theme, search, sorting by series, and coming back from the media controls.
DARK=false; . $(dirname $SCRIPT)/window.sh
BOOKS=20 fill; app 5; shot 01-light; tap 1066 36; keys 19 30 23 49; shot 02-search; back; tap 1120 36; shot 03-sort; tap 640 672 60 1.2; shot 04-series
tap 150 230; tap 942 480 60 1.5; shot 05-player; pkill -x audiobooks; sleep 1; pgrep -xc audiobooks
gdbus call --session --dest org.mpris.MediaPlayer2.audiobooks --object-path /org/mpris/MediaPlayer2 --method org.mpris.MediaPlayer2.Raise; sleep 4; echo "windows $(pgrep -xc audiobooks)"; shot 06-raised
gdbus call --session --dest org.mpris.MediaPlayer2.audiobooks --object-path /org/mpris/MediaPlayer2 --method org.mpris.MediaPlayer2.Raise; sleep 2; echo "windows $(pgrep -xc audiobooks)"
back; tap 1229 758; sleep 1; echo "after closing the small player: players $(pgrep -xc audiobooks-play)"; shot 07-stopped; pkill -x audiobooks; sleep 2; echo "players $(pgrep -xc audiobooks-play)"
grep -A3 panicked $T/window.log
