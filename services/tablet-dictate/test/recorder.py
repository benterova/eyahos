#!/usr/bin/env python3
"""Stand-in for pw-record in tests: plays a WAV file into the pipe. RATE=20 is twenty times real time, HOLD keeps silence
coming afterwards until it is stopped, as a microphone does. SKIP is a file with the number of samples given out so far, so
that a recorder that is started again, or a second one, goes on where the speech is then."""
import os, signal, sys, time, wave
f = wave.open(os.environ["CLIP"]); speed = float(os.environ.get("RATE", "1")); sound = f.readframes(f.getnframes())
skip = os.environ.get("SKIP"); at = int(open(skip).read() or 0) * 2 if skip and os.path.exists(skip) else 0
# A headset: HEADSET is what it does ("ok", "silent", "hangs", "ends", "zeros"), it begins after 1.5 s and fails after 20 s
head = os.environ.get("HEADSET") if "headset" in sys.argv else None
if head:
    signal.signal(signal.SIGINT, lambda *_: sys.exit()); time.sleep(1.5)
    while head == "silent": time.sleep(1)
    fails = time.time() + 20 / speed; at = int(open(skip).read() or 0) * 2; open(os.environ["USED"], "w").write("yes"); skip = None
stop = []; signal.signal(signal.SIGINT, lambda *_: stop.append(1)); start = time.time(); n = 0; out = sys.stdout.buffer
while not stop:
    part = sound[at:at + 3200]; at += 3200
    if len(part) < 3200: part += bytes(3200 - len(part))
    if head and head != "ok" and time.time() > fails:
        if head == "ends": break
        while head == "hangs" and not stop: time.sleep(.1)
        part = bytes(3200)
    try: out.write(part); out.flush()
    except BrokenPipeError: break
    if skip: open(skip + ".new", "w").write(str(at // 2)); os.replace(skip + ".new", skip)
    n += 1; wait = start + n * 0.1 / speed - time.time()
    if wait > 0: time.sleep(wait)
