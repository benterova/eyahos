# Adds, merges, splits, edits and deletes books with a finger in landscape.
. $(dirname $SCRIPT)/window.sh; A=$HOME/Audiobooks; L=$HOME/.local/share/io.github.cosmic_ext.Audiobooks
BOOKS=8 fill; app 5; touch $T/mark
echo "== import"; tap 1228 36 60 1.5; tap 1048 161; shot 01-import-all; tap 1052 764 60 5; shot 02-imported; echo "left in Downloads:"; ls $HOME/Downloads; (cd $A; ls); back; sleep 1; shot 03-library-after
count() { sed 's/"id"/\n&/g' $L/library.json | grep -c '^"id"'; }
echo "== merge, books $(count)"; swipe 640 700 640 400 8 1; printf "down 0 120 300\nsleep 900\nup 0\n" | touch_; sleep .6; tap 330 300; shot 04-two-selected; tap 960 758; sleep 1; echo "books $(count)"; shot 05-merged
ls $L; grep -A3 panicked $T/window.log
