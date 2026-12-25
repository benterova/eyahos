# Measures a page in a blank Brave under different settings, in turn. Runs as root on the tablet, inside knob.sh.
# usage: knob.py <url> <settle seconds> <window seconds> <config> [<config>...]     config: name:key=value,key=value
# keys: gpu (MHz floor), svc=old|new|off (which program runs), s (seconds to settle), poll (devfreq ms), top / shell (uclamp.min in %), lat (wake latency in us), idle (cpuidle governor), rate (schedutil us), q0..q7 / ql / qb (wake latency of one core, the slow cores, the fast cores), min0 / min6 (clock floor in MHz)
import base64, glob, json, os, re, signal, socket, struct, sys, time, urllib.request as u
P = 9446; G = '/sys/class/devfreq/5900000.gpu/'; F = '/sys/devices/system/cpu/cpufreq/policy'; B = '/sys/class/power_supply/battery/'
APP = '/sys/fs/cgroup/user.slice/user-1000.slice/user@1000.service/app.slice'
rf = lambda p: open(p).read().strip()
def wr(p, v):
    try: open(p, 'w').write(str(v))
    except OSError as e: print('write failed', p[-40:], v, e, flush=True)
def ws():
    for _ in range(80):
        try:
            for x in json.load(u.urlopen(f'http://127.0.0.1:{P}/json', timeout=3)):
                if x['type'] == 'page': return x['webSocketDebuggerUrl']
        except Exception: pass
        time.sleep(.25)
    sys.exit('no page')
path = ws().split(str(P), 1)[1]; s = socket.create_connection(('127.0.0.1', P)); s.settimeout(25)
s.send(f'GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{P}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {base64.b64encode(os.urandom(16)).decode()}\r\nSec-WebSocket-Version: 13\r\n\r\n'.encode()); s.recv(4096); n = 0
def rd(k):
    b = b''
    while len(b) < k: b += s.recv(k - len(b))
    return b
def call(m, **a):
    global n; n += 1; b = json.dumps({'id': n, 'method': m, 'params': a}).encode()
    s.send((b'\x81' + (bytes([0x80 | len(b)]) if len(b) < 126 else b'\xfe' + struct.pack('>H', len(b)))) + b'\0\0\0\0' + b)
    while 1:
        h = rd(2); l = h[1] & 127
        if l == 126: l = struct.unpack('>H', rd(2))[0]
        elif l == 127: l = struct.unpack('>Q', rd(8))[0]
        r = json.loads(rd(l))
        if r.get('id') == n: return r.get('result', r)
def ev(e): return call('Runtime.evaluate', expression=e, awaitPromise=True, returnByValue=True, userGesture=True).get('result', {}).get('value')
Q = '(()=>{const v=document.querySelector("video"),q=v&&v.getVideoPlaybackQuality();return q?[q.totalVideoFrames,q.droppedVideoFrames]:[window.F||0,window.L||0]})()'
comp = next(p for p in os.listdir('/proc') if p.isdigit() and os.path.exists(f'/proc/{p}/comm') and rf(f'/proc/{p}/comm') == 'cosmic-comp')
shell = '/sys/fs/cgroup' + rf(f'/proc/{comp}/cgroup').split('::')[1]
def tops():
    r = set()
    for p in os.listdir('/proc'):
        try:
            if p.isdigit() and b'pw-fstest' in open(f'/proc/{p}/cmdline', 'rb').read(): r.add('/sys/fs/cgroup' + rf(f'/proc/{p}/cgroup').split('::')[1])
        except OSError: pass
    r |= {os.path.dirname(x) for x in r if '/app-' in os.path.dirname(x)}
    return [x for x in r if 'app.slice/' in x]
pw = {(c, open(d + '/frequency').read().strip()): int(open(d + '/power').read()) / 1e3 for c in (0, 6) for d in glob.glob(f'/sys/kernel/debug/energy_model/cpu{c}/ps:*')}
LF = 0
def flips():
    # The line is missing when somebody else read it since the last refresh of the screen.
    global LF
    for _ in range(4):
        m = re.search(r'total_framecount:(\d+)', rf('/sys/kernel/debug/dri/1/crtc-0/status'))
        if m: LF = int(m[1]); break
        time.sleep(.013)
    return LF
def gputime():
    r = {}
    for l in rf(G + 'trans_stat').splitlines():
        m = re.match(r'\s*\*?\s*(\d+):.*\s(\d+)$', l)
        if m: r[int(m[1]) // 10**6] = int(m[2])
    return r
def snap():
    c = {}
    for l in open('/proc/stat'):
        a = l.split()
        if re.match(r'cpu\d', a[0]): v = list(map(int, a[1:9])); c[int(a[0][3:])] = (sum(v) - v[3] - v[4], sum(v))
    return dict(t=time.time(), c=c, f={k: {a: int(b) for a, b in (l.split() for l in rf(F + f'{k}/stats/time_in_state').splitlines())} for k in (0, 6)}, g=gputime(), q=ev(Q), fl=flips())
def diff(a, b, w):
    mw = 0; fr = []
    for k, cs in ((0, range(6)), (6, (6, 7))):
        busy = sum(b['c'][i][0] - a['c'][i][0] for i in cs) / max(1, sum(b['c'][i][1] - a['c'][i][1] for i in cs)); d = {f: b['f'][k][f] - a['f'][k][f] for f in b['f'][k]}; t = sum(d.values()) or 1
        mw += sum(v * pw[k, f] for f, v in d.items()) / t * busy * len(cs); fr.append((round(sum(v * int(f) for f, v in d.items()) / t / 1000), round(100 * busy)))
    g = {f: b['g'][f] - a['g'][f] for f in b['g']}; t = sum(g.values()) or 1; T = b['t'] - a['t']
    return dict(frames=b['q'][0] - a['q'][0], dropped=b['q'][1] - a['q'][1], flips=round((b['fl'] - a['fl']) / T, 1), gpu=round(sum(f * v for f, v in g.items()) / t), little=fr[0], big=fr[1], cpu_mw=round(mw), batt_mw=round(1000 * sum(w) / max(1, len(w))))
# Not the value found here: foregroundd may be boosting at this moment, and that floor would then stay for good.
g0 = {G + 'min_freq': min(map(int, rf(G + 'available_frequencies').split())), G + 'polling_interval': rf(G + 'polling_interval')}
for k in (0, 6):
    for f in ('schedutil/rate_limit_us', 'scaling_min_freq'): g0[F + f'{k}/' + f] = rf(F + f'{k}/' + f)
lat = None
K = 0
def flick(_):
    # A quick swipe over the test page and time to glide. Only while that page has the focus.
    global K
    # foregroundd gives this share only to the application in front.
    if not any(rf(t + '/cpu.weight') == '800' for t in T): raise SystemExit('the test page is not in front %s' % [rf(t + '/cpu.weight') for t in T])
    K += 1; a, b = (620, 250) if K % 4 < 2 else (250, 620)
    down(640, a)
    for i in range(1, 9): time.sleep(.009); move(640, a + (b - a) * i / 8)
    up(); time.sleep(float(os.environ.get('GLIDE', 2)))
if os.environ.get('TOUCH'):
    keep = sys.argv; sys.argv = ['tp.py', 'R']; TP = {}; exec(open('/tmp/pw/tp.py').read(), TP); sys.argv = keep; down, move, up = TP['down'], TP['move'], TP['up']
USED = 0
def service(which):
    # The installed program (old), the one in /tmp/pw (new), or none (off). Nothing else is touched then.
    global USED; import subprocess; USED = 1
    subprocess.run(['sh', '/tmp/pw/svc.sh', which], stdin=subprocess.DEVNULL)
def setx(c, T):
    global lat
    if 'svc' in c: return service(c['svc'])
    if USED and not c: return
    wr(G + 'min_freq', int(c.get('gpu', 266)) * 10**6); wr(G + 'polling_interval', c.get('poll', 50))
    for t in T: wr(t + '/cpu.uclamp.min', c.get('top', 0))
    wr(shell + '/cpu.uclamp.min', c.get('shell', 0))
    for k in (0, 6): wr(F + f'{k}/schedutil/rate_limit_us', c.get('rate', 1000)); wr(F + f'{k}/scaling_min_freq', int(c[f'min{k}']) * 1000 if f'min{k}' in c else g0[F + f'{k}/scaling_min_freq'])
    if lat: lat.close(); lat = None
    wr('/sys/devices/system/cpu/cpuidle/current_governor', c.get('idle', 'menu'))
    for i in range(8): wr(f'/sys/devices/system/cpu/cpu{i}/power/pm_qos_resume_latency_us', c.get(f'q{i}', c.get('ql' if i < 6 else 'qb', 0)))
    if 'lat' in c: lat = open('/dev/cpu_dma_latency', 'wb', buffering=0); lat.write(struct.pack('i', int(c['lat'])))
signal.signal(signal.SIGTERM, lambda *a: sys.exit(3)); T = []
try:
    call('Page.navigate', url=sys.argv[1]); time.sleep(float(sys.argv[2])); T = tops(); W = float(sys.argv[3])
    print('groups', [t.split('app.slice/')[1] for t in T], rf(B + 'status'), rf(B + 'capacity'), 'start', ev('document.querySelector("video")?[document.querySelector("video").videoWidth,innerWidth,innerHeight]:0'), flush=True)
    for x in sys.argv[4:]:
        name, _, kv = x.partition(':'); c = dict(p.split('=') for p in kv.split(',') if p); setx(c, T); time.sleep(float(c.get('s', .7))); w = []; a = snap()
        while time.time() - a['t'] < W: (flick if os.environ.get('TOUCH') else time.sleep)(.45); w.append(abs(int(rf(B + 'current_now'))) * int(rf(B + 'voltage_now')) / 1e12)
        print(name.ljust(10), json.dumps(diff(a, snap(), w)), flush=True)
except BaseException as e: print('ERR', repr(e), flush=True)
finally:
    if USED: service('old')
    else:
        setx({}, T)
        for p, v in g0.items(): wr(p, v)
