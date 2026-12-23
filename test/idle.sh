# Root, on the tablet: battery power with nothing going on, for each wake setting in turn.   SETS="menu teo 100"  (a number is a wake latency limit in us)
exec 8>/run/lock/tab-test; flock -w 120 8 || exit 3; G=/sys/devices/system/cpu/cpuidle/current_governor; O=$(cat $G); trap 'echo $O > $G' EXIT; trap 'exit 4' TERM INT HUP
timeout 58 python3 -I - ${SETS:-menu teo 100 menu teo 100} <<'P'
import struct,sys,time,os
B='/sys/class/power_supply/battery/'; rf=lambda p:open(p).read().strip(); G='/sys/devices/system/cpu/cpuidle/current_governor'
print(rf(B+'status'),'brightness',rf('/sys/class/backlight/'+os.listdir('/sys/class/backlight')[0]+'/actual_brightness'))
def cpu(): f=list(map(int,open('/proc/stat').readline().split()[1:])); return sum(f)-f[3]-f[4],sum(f)
for l in sys.argv[1:]:
    f=None
    open(G,'w').write('menu' if l.isdigit() else l)
    if l.isdigit(): f=open('/dev/cpu_dma_latency','wb',buffering=0); f.write(struct.pack('i',int(l)))
    time.sleep(1); w=[]; c=cpu(); t=time.time()
    while time.time()-t<7.5: time.sleep(.5); w.append(abs(int(rf(B+'current_now')))*int(rf(B+'voltage_now'))/1e9)
    d=cpu(); w.sort(); print(l,'mW mean %.0f median %.0f min %.0f max %.0f cpu %.1f%%'%(sum(w)/len(w),w[len(w)//2],w[0],w[-1],100*(d[0]-c[0])/(d[1]-c[1])),flush=True)
    if f: f.close()
P
