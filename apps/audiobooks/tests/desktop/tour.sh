. $(dirname $SCRIPT)/window.sh; P=$([ $W -gt $HT ] && echo l || echo p)
app 3; shot 00-empty; pkill -x audiobooks; sleep .5
demo $SPEECH ${BOOKS:-40}; scan > $T/books.txt; now=$(date +%s); n=0
awk -F'\t' '$4>3000000{print $1, $4}' $T/books.txt | head -9 | while read id d; do n=$((n+1)); if [ $n -gt 6 ]; then progress $id $d $d $((now-n*9000)) true; else progress $id $((d*n/8)) $d $((now-n*3600)); fi; done
app 6; shot 01-library
swipe $((W/2)) $((HT*3/4)) $((W/2)) $((HT/4)); shot 02-scrolled
swipe $((W/2)) $((HT/3)) $((W/2)) $((HT*9/10)) 4 1.5
tap 150 230; shot 03-player
if [ $P = l ]; then play="942 480" more="1240 32" row=597 c=(720 868 1015 1163); else play="400 1022" more="760 32" row=1160 c=(180 325 475 620); fi
tap $play 60 2.5; shot 04-playing
tap ${c[0]} $row; shot 05-speed; back
tap ${c[1]} $row; shot 06-sleep; back
tap ${c[2]} $row; shot 07-bookmarks; back
tap ${c[3]} $row; shot 08-chapters; back
tap $more; shot 09-menu
tap $((W/2)) $((HT/2-10)); shot 10-from-menu; back
back; shot 11-small-player
tap $((W-52)) 36; sleep 1; shot 12-import; back
tap $((W-106)) 36; shot 13-settings; back
state; cat $T/window.log | grep -A12 panicked
