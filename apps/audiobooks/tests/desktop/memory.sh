# What the memory of the window is made of, for both ways to draw.
. $(dirname $SCRIPT)/window.sh
parts() { awk '/^[0-9a-f]+-/{n=$6?$6:"anon"} /^Private_Dirty/{d[n]+=$2} /^Pss:/{p[n]+=$2} END{for(k in p) if(p[k]>1500) printf "%7d pss %7d dirty  %s\n",p[k],d[k],k}' /proc/$(pgrep -x audiobooks)/smaps | sort -rn | head -14; }
BOOKS=${BOOKS:-200} fill
for b in wgpu tiny-skia; do echo "=== $b"; export ICED_BACKEND=$b; app 14; cpu audiobooks 3; parts; for i in 1 2 3 4 5 6; do swipe 640 700 640 100 5 .5; done; cpu audiobooks 3; parts | head -4; shot $b; pkill -x audiobooks; sleep 1; done
