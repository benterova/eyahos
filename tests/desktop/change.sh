# Edits, splits and deletes a book with a finger in landscape.
. $(dirname $SCRIPT)/window.sh; A=$HOME/Audiobooks; L=$HOME/.local/share/io.github.cosmic_ext.Audiobooks
BOOKS=8 fill; app 5
count() { sed 's/"id"/\n&/g' $L/library.json | grep -c '^"id"'; }
menu() { tap 1240 32; }
tap 150 230; menu; tap 514 458; shot 01-edit; tap 830 285; keys 45 45; shot 02-typed; tap 1230 24; sleep 1; shot 03-saved; grep -o '"title":"What the Orchard Said[^"]*"' $L/library.json
echo "== split, books $(count)"; menu; tap 514 516; shot 04-files; tap 1036 403; shot 05-cut; tap 1150 24 60 1.5; echo "books $(count)"; shot 06-split
back; sleep .5; shot 07-library
echo "== delete"; tap 150 230; menu; tap 514 747; shot 08-question; tap 840 744; sleep 1; echo "books $(count)"; shot 09-deleted; find $HOME/.local/share/Trash | head -4
grep -A3 panicked $T/window.log
