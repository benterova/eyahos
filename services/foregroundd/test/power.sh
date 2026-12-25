# CPU energy estimate between two points: time at each clock x power of the energy model x busy share of the cluster. Comparisons only.
psnap(){ cat /sys/devices/system/cpu/cpufreq/policy0/stats/time_in_state | sed 's/^/L /'; sed 's/^/B /' /sys/devices/system/cpu/cpufreq/policy6/stats/time_in_state; awk '/^cpu[0-7] /{print "C",substr($1,4),$2+$3+$4+$7+$8,$5+$6}' /proc/stat; awk '/^(intr|ctxt)/{print $1,$2}' /proc/stat; cat /proc/uptime | sed 's/^/U /'; }
pdiff(){ python3 - "$1" "$2" <<'PY'
import sys,glob
pw={}
for c,k in((0,'L'),(6,'B')):
    for d in glob.glob(f'/sys/kernel/debug/energy_model/cpu{c}/ps:*'): pw[k,open(d+'/frequency').read().strip()]=int(open(d+'/power').read())/1e3
def rd(f):
    r={}
    for l in open(f):
        a=l.split()
        if a[0] in 'LB': r[a[0],a[1]]=int(a[2])/100
        elif a[0]=='C': r['C',int(a[1])]=(int(a[2]),int(a[3]))
        else: r[a[0]]=float(a[1])
    return r
a,b=rd(sys.argv[1]),rd(sys.argv[2]); T=b['U']-a['U']; out=[]; tot=0
for k,cs in(('L',range(6)),('B',(6,7))):
    busy=sum(b['C',c][0]-a['C',c][0] for c in cs)/max(1,sum(sum(b['C',c])-sum(a['C',c]) for c in cs))
    fr={f:b[q,f]-a[q,f] for (q,f) in [x for x in pw] if q==k}; s=sum(fr.values()) or 1
    mw=sum(v*pw[k,f] for f,v in fr.items())/s*busy*len(cs); tot+=mw
    out.append(f"{'little' if k=='L' else 'big'} {100*busy:.0f}% busy {sum(v*int(f) for f,v in fr.items())/s/1e6:.2f} GHz")
print(f"cpu={tot:.0f}mW {' '.join(out)} intr/s={(b['intr']-a['intr'])/T:.0f} ctxt/s={(b['ctxt']-a['ctxt'])/T:.0f}")
PY
}
