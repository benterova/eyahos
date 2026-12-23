# Walks through the window with a finger, in both orientations. Run by run.sh inside the nested compositor.
. $(dirname $SCRIPT)/audio.sh; H=$(cd $(dirname $SCRIPT)/../../../..; pwd); W=${SIZE%x*} HT=${SIZE#*x}
D=$T/share; mkdir -p $D/icons/Cosmic $D/cosmic; I=$H/src/cosmic-ce/cosmic-icons; cp -r $I/freedesktop/. $I/extra/. $D/icons/Cosmic/; cp $I/index.theme $D/icons/Cosmic/ 2>/dev/null
cp -r $H/src/cosmic-ce/cosmic-settings/resources/default_schema/. $D/cosmic/; export XDG_DATA_DIRS=$D:/usr/share RUST_LOG=${LOG:-warn}
conf() { mkdir -p $HOME/.config/cosmic/$1/v1; printf "$3" > $HOME/.config/cosmic/$1/v1/$2; }
conf com.system76.CosmicComp tablet_mode true; conf com.system76.CosmicTheme.Mode is_dark ${DARK:-true}; for k in show_maximize show_minimize; do conf com.system76.CosmicTk $k false; done
touch_() { python3 $TOUCH; }
tap() { printf "down 0 $1 $2\nsleep ${3:-60}\nup 0\n" | touch_; sleep ${4:-.8}; }
swipe() { local n=${5:-8} s="down 0 $1 $2\n" i; for i in $(seq $n); do s+="sleep 16\nmove 0 $(($1+($3-$1)*i/n)) $(($2+($4-$2)*i/n))\n"; done; printf "${s}up 0\n" | touch_; sleep ${6:-.8}; }
back() { python3 $H/test/apps-key.py 56 105; sleep ${1:-.8}; }
app() { audiobooks 2>> $T/window.log & sleep ${1:-3}; }
progress() { local p=$HOME/.local/share/io.github.cosmic_ext.Audiobooks/progress; mkdir -p $p; echo "{\"position\":$2,\"duration\":$3,\"updated\":$4,\"finished\":${5:-false}}" > $p/$1.json; }
