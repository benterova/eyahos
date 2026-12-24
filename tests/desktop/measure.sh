# Memory and processor time of the window and the player with many books.
. $(dirname $SCRIPT)/window.sh
BOOKS=${BOOKS:-200} fill; grep -c . $T/books.txt; app 14; cpu audiobooks 10
for i in $(seq 12); do swipe 640 700 640 100 5 .5; done; shot 01-end; cpu audiobooks 10
for i in $(seq 14); do swipe 640 200 640 780 5 .4; done; sleep 1; shot 02-start; tap 150 230 60 1.5; echo "player page, paused"; cpu audiobooks 10
tap 942 480 60 2; echo "playing with the player page"; cpu audiobooks 10; cpu audiobooks-player 10; shot 03-playing
back; echo "playing with the library"; cpu audiobooks 10; pkill -x audiobooks; sleep 1; echo "window closed"; cpu audiobooks-player 20; own '"Pause"' 4; echo "paused"; cpu audiobooks-player 10
state; du -sh $HOME/.cache/io.github.cosmic_ext.Audiobooks; grep -A3 panicked $T/window.log
