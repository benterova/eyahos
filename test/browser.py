# Runs a browser with a new profile and the test page, and prints the browser's own frame and input statistics.
# usage: browser.py <seconds> <binary> [flags...]     It talks to the browser over a pipe, not over a network port.
import json, os, subprocess, sys, tempfile, time, shutil, select
secs = float(sys.argv[1]); prof = tempfile.mkdtemp(prefix='fgprofile', dir='/tmp')
r1, w1 = os.pipe(); r2, w2 = os.pipe()
def fds():
    a, b = os.dup(r1), os.dup(w2); os.dup2(a, 3); os.dup2(b, 4)
p = subprocess.Popen([sys.argv[2], f'--user-data-dir={prof}', '--no-first-run', '--no-default-browser-check', '--password-store=basic', '--remote-debugging-pipe', *sys.argv[3:], 'file:///tmp/fgpage.html'],
    preexec_fn=fds, close_fds=False, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
os.close(r1); os.close(w2); buf = b''; n = 0
def call(m, **a):
    global buf, n; n += 1; os.write(w1, json.dumps(dict(id=n, method=m, params=a)).encode() + b'\0'); end = time.time() + 10
    while time.time() < end:
        while b'\0' in buf:
            x, buf = buf.split(b'\0', 1); x = json.loads(x)
            if x.get('id') == n: return x.get('result', x)
        if select.select([r2], [], [], 1)[0]: buf += os.read(r2, 1 << 20)
def hist():
    out = {}
    for h in call('Browser.getHistograms', query='').get('histograms', []): out[h['name']] = h
    return out
def q(a, b, name):
    if name not in b: return 'none'
    old = {(k['low'], k['high']): k['count'] for k in a.get(name, {}).get('buckets', [])}
    l = [(k['low'], k['high'], k['count'] - old.get((k['low'], k['high']), 0)) for k in b[name]['buckets']]; t = sum(x[2] for x in l)
    if not t: return 'none'
    r = []
    for f in (.5, .95):
        c = 0
        for lo, hi, k in l:
            c += k
            if c >= f * t: r.append((lo + hi) // 2); break
    return f"n={t} mean={(b[name]['sum'] - a.get(name, {}).get('sum', 0)) / t:.1f} p50={r[0]} p95={r[1]}"
try:
    time.sleep(5); a = hist(); time.sleep(secs); b = hist()
    if len(sys.argv) > 3 and '--list-histograms' in sys.argv: print('\n'.join(k for k in b if any(s in k for s in ('Smooth', 'EventLatency.GestureScroll', 'Dropped', 'Jank', 'Raster'))))
    for k in ('Graphics.Smoothness.PercentDroppedFrames3.AllInteractions', 'Graphics.Smoothness.PercentDroppedFrames3.CompositorThread.TouchScroll', 'EventLatency.GestureScrollUpdate.Touchscreen.TotalLatency2', 'EventLatency.GestureScrollUpdate.TotalLatency2', 'Event.Jank.DelayedFramesPercentage.FixedWindow'):
        if k in b: print('BROWSER', k, q(a, b, k))
finally:
    p.terminate()
    try: p.wait(5)
    except subprocess.TimeoutExpired: p.kill()
    shutil.rmtree(prof, ignore_errors=True)
