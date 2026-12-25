# Runs a browser with a new profile and the test page, and prints the time between frames while the page scrolls.
# usage: browser.py <seconds> <binary> [flags...]     It talks to the browser over a pipe, not over a network port.
import json, os, subprocess, sys, tempfile, time, shutil, select
secs = float(sys.argv[1]); prof = tempfile.mkdtemp(prefix='fgprofile', dir='/var/tmp')
r1, w1 = os.pipe(); r2, w2 = os.pipe()
def fds():
    a, b = os.dup(r1), os.dup(w2); os.dup2(a, 3); os.dup2(b, 4)
p = subprocess.Popen([sys.argv[2], f'--user-data-dir={prof}', '--no-first-run', '--no-default-browser-check', '--password-store=basic', '--remote-debugging-pipe', *sys.argv[3:], 'file:///tmp/fgpage.html'],
    preexec_fn=fds, close_fds=False, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
os.close(r1); os.close(w2); buf = b''; n = 0
def call(m, sid=None, **a):
    global buf, n; n += 1; os.write(w1, json.dumps(dict(id=n, method=m, params=a, **({'sessionId': sid} if sid else {}))).encode() + b'\0'); end = time.time() + 10
    while time.time() < end:
        while b'\0' in buf:
            x, buf = buf.split(b'\0', 1); x = json.loads(x)
            if x.get('id') == n: return x.get('result', x)
        if select.select([r2], [], [], 1)[0]: buf += os.read(r2, 1 << 20)
JS = """(()=>{const S=window.S={f:[],l:[]};let y=scrollY,last=0,m=0;addEventListener('touchmove',e=>{if(!m)m=e.timeStamp},{passive:true});
(function r(t){const n=scrollY;if(n!==y){if(last&&t-last<250)S.f.push(t-last);last=t;if(m)S.l.push(performance.now()-m)}else if(t-last>250)last=0;m=0;y=n;requestAnimationFrame(r)})(0);return 1})()"""
def show(d):
    f = sorted(d['f']); l = sorted(d['l']); q = lambda v, p: v[min(len(v) - 1, int(len(v) * p))] if v else 0
    return f"n={len(f)} fps={1000 * len(f) / max(1, sum(f)):.1f} p50={q(f, .5):.1f} p95={q(f, .95):.1f} p99={q(f, .99):.1f} ms late(>25ms)={100 * sum(x > 25 for x in f) / max(1, len(f)):.1f}% | touch to page p50={q(l, .5):.1f} p95={q(l, .95):.1f}"
try:
    time.sleep(4); g = call('SystemInfo.getInfo').get('gpu', {}); print('BROWSER gpu', {k: v for k, v in g.get('featureStatus', {}).items() if k in ('gpu_compositing', 'rasterization', 'video_decode', 'canvas_oop_rasterization', 'vulkan', 'direct_rendering_display_compositor')}, g.get('auxAttributes', {}).get('glRenderer'), 'decoders', len(g.get('videoDecoding', [])))
    t = [x for x in call('Target.getTargets')['targetInfos'] if x['type'] == 'page'][0]['targetId']; sid = call('Target.attachToTarget', targetId=t, flatten=True)['sessionId']
    ev = lambda x: call('Runtime.evaluate', sid=sid, expression=x, returnByValue=True)['result']['value']
    ev(JS); time.sleep(secs); print('BROWSER', show(json.loads(ev('JSON.stringify(S)'))))
finally:
    p.terminate()
    try: p.wait(5)
    except subprocess.TimeoutExpired: p.kill()
    shutil.rmtree(prof, ignore_errors=True)
