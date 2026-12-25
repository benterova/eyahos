. /tmp/fgknobs.sh; . /tmp/fgpower.sh
qos(){ exec 7<>/dev/cpu_dma_latency; printf '\x64\0\0\0' >&7; }; noqos(){ exec 7>&-; }
one(){ local n=$1 q=$2; shift 2; [ $q = 1 ] && qos; psnap >/tmp/fgp.a; r=$(run "$@"); psnap >/tmp/fgp.b; [ $q = 1 ] && noqos; echo "$n | $r | $(pdiff /tmp/fgp.a /tmp/fgp.b)"; }
GPU=/sys/class/devfreq/5900000.gpu; gpu(){ echo $1 > $GPU/min_freq; }
restore_(){ clear_; gpu 266000000; }
