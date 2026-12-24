# Uses the window with a finger in landscape and says what came of it.
. $(dirname $SCRIPT)/window.sh; A=$HOME/Audiobooks; L=$HOME/.local/share/io.github.cosmic_ext.Audiobooks
fill; app 6
pos() { state | sed 's/.*"position":\([0-9]*\).*/\1/'; }
swipe 330 700 330 300; shot 01-swipe-on-cards
swipe 330 300 330 780 4 1.5
printf "down 0 330 450\nsleep 900\nup 0\n" | touch_; sleep .8; shot 02-long-press; back
tap 150 230; tap 942 480 60 1.5
echo "== dragging the slider"; echo "before $(pos)"; swipe 700 363 1000 363 10; echo "after $(pos)"; shot 03-seek
echo "== speed"; tap 718 597; swipe 528 549 640 549 8; state | grep -o '"speed":[0-9.]*'; shot 04-speed; tap 684 606; state | grep -o '"speed":[0-9.]*'; tap 750 720; state | grep -o '"boost":[0-9.]*'; shot 05-boost; back
echo "== sleep"; tap 868 597; tap 441 634; state | grep -o '"sleep":.*'; shot 06-sleep; back
echo "== bookmark"; tap 1015 597; tap 566 721; keys 35 23; shot 07-note; tap 831 700; shot 08-saved; cat $L/bookmarks/* 2>/dev/null; echo; back
echo "== chapter 5"; tap 1163 597; tap 640 522; echo "$(pos)"
echo "== closed window keeps playing"; pkill -x audiobooks; sleep 1; a=$(pos); sleep 2; b=$(pos); echo "$a $b"; cpu audiobooks-player 10; app 4; shot 09-again
back; tap 1228 36 60 1.5; shot 10-import; grep -A3 panicked $T/window.log
