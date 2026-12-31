#!/usr/bin/env python3
"""Tests of the service with a stand-in for the recorder. Usage: service.py PROGRAM ROOT CLIPS TEST...
ROOT holds lib/, small/ and silero_vad.onnx; CLIPS holds 10s.wav, 60s.wav and 1860s.wav. Everything runs in a folder of its own."""
import difflib, glob, os, re, shutil, signal, subprocess, sys, tempfile, threading, time
P, ROOT, CLIPS = map(os.path.abspath, sys.argv[1:4]); HERE = os.path.dirname(os.path.abspath(__file__))
RUN = tempfile.mkdtemp(prefix="dictate-"); SPOOL = RUN + "/tablet-dictate"
ENV = dict(os.environ, XDG_RUNTIME_DIR=RUN, DICTATE_ROOT=ROOT, DICTATE_RECORD=HERE + "/recorder.py", SKIP=RUN + "/skip", DBUS_SESSION_BUS_ADDRESS=f"unix:path={RUN}/bus")
def words(t): return re.findall(r"[a-z']+", t.lower())
def same(a, b): return difflib.SequenceMatcher(None, words(a), words(b), autojunk=False).ratio()
def pids(role):
    found = []
    for d in glob.glob("/proc/[0-9]*"):
        try:
            if open(d + "/cmdline").read().split("\0")[:2] == [P, role] and ("XDG_RUNTIME_DIR=" + RUN) in open(d + "/environ").read().split("\0"): found.append(int(d[6:]))
        except OSError: pass
    return found
def rss(pid):
    try: return int(re.search(r"VmRSS:\s+(\d+)", open(f"/proc/{pid}/status").read())[1]) // 1024
    except (OSError, TypeError): return 0
def reset(clip, rate=1, **more):
    for role in "serve", "worker":
        for p in pids(role): os.kill(p, 9)
    time.sleep(.2); shutil.rmtree(SPOOL, True)
    for f in "/skip", "/tablet-dictate.sock":
        if os.path.exists(RUN + f): os.remove(RUN + f)
    ENV.update(CLIP=f"{CLIPS}/{clip}.wav", RATE=str(rate), DICTATE_KEEP="180"); ENV.pop("DICTATE_RECORD", 0); ENV["DICTATE_RECORD"] = HERE + "/recorder.py"; ENV.update(more)
class Talk:
    def __init__(self, *args):
        self.t0 = time.time(); self.lines = []; self.p = subprocess.Popen([P, "talk", *args], env=ENV, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)
        threading.Thread(target=self.read, daemon=True).start()
    def read(self):
        for l in self.p.stdout: self.lines.append((time.time() - self.t0, l.rstrip("\n")))
    def tell(self, l): self.p.stdin.write(l + "\n"); self.p.stdin.flush()
    def wait(self, start, secs=30):
        end = time.time() + secs; n = 0
        while time.time() < end:
            for t, l in self.lines[n:]:
                n += 1
                if l.startswith(start): return t, l
            time.sleep(.005)
        return None, None
    def text(self): return " ".join(l.split(" ", 2)[2] for _, l in self.lines if l.startswith("final "))
    def done(self):
        n = sum(l.startswith("final ") for _, l in self.lines); self.tell(f"got {n}"); self.p.stdin.close(); self.p.wait(5)
def oneshot(clip): return subprocess.run([P, "--file", f"{CLIPS}/{clip}.wav"], env=ENV, capture_output=True, text=True).stdout
def ok(name, good, note=""): print("ok   " if good else "WRONG", name, note, flush=True)
def clean(): time.sleep(.2); return not any(os.path.exists(f"{SPOOL}/{f}") for f in ("text", "state")) and not glob.glob(SPOOL + "/sound.*")
def ordered(t): n = [int(l.split()[1]) for _, l in t.lines if l.startswith("final ")]; return n == list(range(1, len(n) + 1))
def t_normal():
    for clip, secs in ("10s", 10), ("60s", 40):
        reset(clip); t = Talk(); s, _ = t.wait("started"); f, _ = t.wait("live "); time.sleep(max(0, secs - (time.time() - t.t0))); a = time.time(); t.tell("stop"); t.wait("end"); b = time.time(); t.done()
        ok(f"normal {clip}", t.lines[-1][1] == "end ok" and clean() and ordered(t), f"recording after {s:.2f} s, first words after {f:.2f} s, end {b - a:.2f} s after the stop, {len(words(t.text()))} words")
def t_crash():
    ref = oneshot("60s")
    for who in "worker", "serve":
        reset("60s", 3); t = Talk(); t.wait("started")
        for i in range(2): time.sleep(5); [os.kill(p, 9) for p in pids(who)]
        time.sleep(15); t.tell("stop"); t.wait("end"); r = same(ref, t.text()); ends = [l for _, l in t.lines if l.startswith("end")]; t.done()
        ok(f"{who} killed twice", ends == ["end ok"] and r > .97 and ordered(t) and clean(), f"same words {r:.3f}")
def t_gone():
    ref = oneshot("10s"); reset("10s"); t = Talk(); t.wait("started"); time.sleep(10.2); t.p.kill(); time.sleep(2.5)
    l = Talk("--left"); l.wait("end", 10); r = same(ref, l.text()); ok("client killed, the next one gets the text", r > .97, f"{r:.3f}"); l.done(); ok("nothing left", clean())
    reset("10s"); t = Talk(); t.wait("started"); time.sleep(5); [os.kill(p, 9) for p in pids("serve") + [t.p.pid]]; time.sleep(.5); l = Talk("--left"); _, e = l.wait("end", 10)
    ok("client and service killed", len(words(l.text())) > 5 and not pids("nothing"), f"{l.text()!r}, {e}"); l.done(); l = Talk("--left"); ok("asked again", l.p.wait(5) == 1)
def t_cancel():
    reset("10s"); t = Talk(); t.wait("started"); time.sleep(3); t.tell("cancel"); t.wait("end"); t.done(); u = Talk(); s, _ = u.wait("started"); os.remove(RUN + "/skip"); time.sleep(4); u.tell("stop"); _, e = u.wait("end")
    ok("cancel, then a new one", t.lines[-1][1] == "end cancelled" and e in ("end ok", "end silent") and s < 1, f"{s:.2f} s, {e}"); u.done(); ok("nothing left", clean())
    v = Talk(); v.wait("started"); w = Talk(); _, e = w.wait("end"); ok("a second one", e == "end busy", e); w.p.kill(); v.tell("cancel"); v.wait("end"); v.done()
def t_microphone():
    reset("10s", DICTATE_RECORD="/bin/false"); t = Talk(); a, e = t.wait("end", 15); ok("no microphone", e == "end microphone", f"after {a:.1f} s"); t.done()
def t_commands():
    reset("10s"); run = lambda *a: subprocess.run([P, *a], env=ENV, capture_output=True, text=True)
    ok("start", run("start").returncode == 0); time.sleep(10); a = time.time(); r = run("stop"); ok("stop", r.returncode == 0 and len(words(r.stdout)) > 15, f"{time.time() - a:.2f} s, {len(words(r.stdout))} words"); ok("stop without a recording", run("stop").returncode == 1)
    run("start"); ok("cancel", run("cancel").returncode == 0 and clean()); ok("usage", run("nonsense").returncode == 2)
def t_idle():
    reset("10s", DICTATE_KEEP="2"); t = Talk(); t.wait("started"); time.sleep(3); t.tell("stop"); t.wait("end"); t.done(); a = pids("serve") + pids("worker"); time.sleep(3); ok("gone when idle", len(a) == 2 and not pids("serve") + pids("worker"))
def t_long():
    rate = 12; reset("1860s", rate); t = Talk(); t.wait("started"); w = []; s = []; end = time.time() + 1862 / rate
    while time.time() < end: time.sleep(2); w.append(max(map(rss, pids("worker")), default=0)); s.append(max(map(rss, pids("serve")), default=0))
    spool = sum(os.path.getsize(f) for f in glob.glob(SPOOL + "/sound.*")); a = time.time(); t.tell("stop"); t.wait("end", 120); b = time.time(); n = len(words(t.text())); open(RUN + "/../long.txt", "w").write(t.text())
    ok("31 minutes", ordered(t) and t.lines[-1][1] == "end ok", f"{n} words, end {b - a:.2f} s after the stop, model process MB {w[4::max(1, len(w) // 8)]}, service MB {max(s)}, sound kept {spool >> 10} kB"); t.done()
def t_headset():
    ref = oneshot("60s"); used = RUN + "/used"
    for how in "ok", "silent", "hangs", "ends", "zeros":
        if os.path.exists(used): os.remove(used)
        reset("60s", DICTATE_SOURCE="built-in", DICTATE_HEADSET="headset", HEADSET=how, USED=used); serve = subprocess.Popen([P, "serve"], env=ENV, stderr=open(RUN + "/err", "w")); time.sleep(.3); t = Talk(); s, _ = t.wait("started"); time.sleep(40); a = time.time(); t.tell("stop"); t.wait("end"); b = time.time(); part = " ".join(words(t.text())); full = " ".join(words(ref)[:len(words(t.text()))])
        r = same(full, part); t.done(); log = open(RUN + "/err").read(); ok(f"headset {how}", ("is used after" in log) == (how != "silent") and ("built-in one goes on" in log) == (how != "ok") and t.lines[-1][1] == "end ok" and r > .95 and ordered(t) and clean() and os.path.exists(used) == (how != "silent"), f"recording after {s:.2f} s, same words {r:.3f}, end {b - a:.2f} s after the stop, " + str([(words(full)[i:j], words(part)[k:l]) for o, i, j, k, l in difflib.SequenceMatcher(None, words(full), words(part), autojunk=False).get_opcodes() if o != "equal"])); serve.kill()
    for k in "DICTATE_SOURCE", "DICTATE_HEADSET", "HEADSET": ENV.pop(k)
def t_media():
    import json
    os.mkdir(RUN + "/bin"); open(RUN + "/bin/pactl", "w").write('#!/usr/bin/env python3\nimport json, os, sys\nd = json.load(open(os.environ["XDG_RUNTIME_DIR"] + "/pactl")); r = d.get(sys.argv[-1], []); print(r if isinstance(r, str) else json.dumps(r))\n'); os.chmod(RUN + "/bin/pactl", 0o755)
    bus = subprocess.Popen(["dbus-daemon", "--session", "--nofork", f"--address=unix:path={RUN}/bus", "--print-address"], stdout=subprocess.PIPE, text=True); bus.stdout.readline(); old = ENV["PATH"]; ENV["PATH"] = RUN + "/bin:" + old; log = RUN + "/log"
    # Each in a control group of its own, as the desktop starts them
    def player(name, status): p = subprocess.Popen(["systemd-run", "--user", "--scope", "-q", "env", "DBUS_SESSION_BUS_ADDRESS=" + ENV["DBUS_SESSION_BUS_ADDRESS"], sys.executable, HERE + "/player.py", name, status, log], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1); p.stdout.readline(); return p
    ps = {n: player(n, s) for n, s in (("music", "Playing"), ("still", "Paused"), ("cast", "Playing"), ("call", "Playing"))}
    stream = lambda n, corked=False: {"corked": corked, "properties": {"application.name": n, "application.process.id": str(ps[n].pid)}}
    speaker = {"name": "speaker", "active_port": "x", "properties": {}}; sink = lambda prof: {"name": "bt", "active_port": "x", "properties": {"device.api": "bluez5", "api.bluez5.address": "AA", "api.bluez5.profile": prof}}; card = lambda i: {"index": i, "properties": {"device.api": "bluez5", "api.bluez5.address": "AA"}, "profiles": {}, "active_profile": "x"}
    base = {"sink-inputs": [stream("music"), stream("cast", True), stream("call")], "source-outputs": [stream("call")], "sinks": [speaker, sink("a2dp-sink")], "cards": [card(1)], "get-default-sink": "speaker", "sources": [], "get-default-source": "mic"}
    def world(**k): open(RUN + "/pactl.new", "w").write(json.dumps({**base, **k})); os.rename(RUN + "/pactl.new", RUN + "/pactl")
    def orders(): return [l.split()[1:] for l in open(log)] if os.path.exists(log) else []
    def run(name, want, during=lambda t: None, after=lambda: None, secs=1.5, stop="stop"):
        if os.path.exists(log): os.remove(log)
        t = Talk(); s, _ = t.wait("started"); time.sleep(1); during(t); t.tell(stop); t.wait("end"); after(); t.done(); time.sleep(secs); ok(name, orders() == want, f"{orders()}, recording after {s:.2f} s"); return t
    paused, played = ["music", "told", "Paused"], ["music", "told", "Playing"]; world(); reset("10s")
    run("only music here is paused, and goes on", [paused, played]); run("the same after a cancel", [paused, played], stop="cancel")
    touch = lambda t: (ps["music"].stdin.write("touch\n"), time.sleep(.5)); run("somebody touched it", [paused, ["music", "touched", "Playing"], ["music", "touched", "Paused"]], touch)
    def again(): p = ps["music"]; p.kill(); ps["music"] = player("music", "Playing"); base["sink-inputs"][0] = stream("music"); world()
    again(); run("the service is killed", [paused, played], lambda t: ([os.kill(p, 9) for p in pids("serve")], time.sleep(1.5)))
    def dead(t): [os.kill(p, 9) for p in pids("serve") + [t.p.pid]]; time.sleep(.3); subprocess.Popen([P, "serve"], env=ENV); time.sleep(4.5)
    if os.path.exists(log): os.remove(log)
    t = Talk(); t.wait("started"); time.sleep(1); dead(t); ok("the service and the keyboard are killed", orders() == [paused, played], str(orders())); l = Talk("--left"); l.wait("end"); l.done()
    bt = {"get-default-sink": "bt"}; world(**bt); headset = lambda t: world(**bt, sinks=[speaker, sink("headset-head-unit")])
    a = []; run("goes on when the headset plays music again", [paused, played], headset, lambda: (time.sleep(2), a.append(orders()), world(**bt))); ok("  and not before", a == [[paused]])
    run("the headset was disconnected", [paused], lambda t: world(), secs=9); again(); world(**bt); run("disconnected and connected again", [paused], lambda t: world(**bt, cards=[card(2)]), secs=9)
    again(); deaf = player("deaf", "deaf"); run("a player that does not answer", [paused, played]); deaf.kill()
    [p.kill() for p in ps.values()]; bus.kill(); ENV["PATH"] = old; os.remove(RUN + "/pactl")
try:
    for name in sys.argv[4:]: globals()["t_" + name]()
finally:
    for role in "serve", "worker", "talk":
        for p in pids(role): os.kill(p, 9)
    shutil.rmtree(RUN, True)
