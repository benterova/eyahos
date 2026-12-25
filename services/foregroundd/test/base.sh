. /tmp/ue.sh; . /tmp/fglib.sh; T=${T:-7}; N=${N:-5}
for i in $(seq $N); do echo "$C none $(frames --secs $T --work 3)"; done
hog --secs 200; for i in $(seq $N); do echo "$C hog $(frames --secs $T --work 3)"; done; nohog
build; for i in $(seq $N); do echo "$C build $(frames --secs $T --work 3)"; done; nobuild
