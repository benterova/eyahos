. /tmp/fglib.sh; G=/sys/fs/cgroup; T=${T:-4}
US=user.slice; UU=$US/user-1000.slice; UM=$UU/user@1000.service; AP=$UM/app.slice
CC(){ sed 's/^0::.//' /proc/$(pgrep -x cosmic-comp)/cgroup; }
clear_(){ for d in $US $UU $UM $AP $(CC); do echo 0 >$G/$d/cpu.uclamp.min; done; pkill -x fgbench; systemctl stop fgbuild 2>/dev/null; }
# run <compositor clamp> <application clamp> <arguments of frames>
run(){ local c=$1 a=$2 k; shift 2; for k in $US $UU $UM $AP; do echo $(( c>a?c:a )) >$G/$k/cpu.uclamp.min; done; echo $c > $G/$(CC)/cpu.uclamp.min
 (for k in 1 2 3 4 5 6; do sleep .2; for f in $G/$AP/app-fgbench@*; do [ -e $f ] && echo $a > $f/cpu.uclamp.min; done; done) 2>/dev/null 8>&- &
 echo "$(cat /proc/loadavg | cut -d' ' -f1) comp=$c app=$a $* $(frames --secs $T "$@")"; }
restore_(){ clear_; }
