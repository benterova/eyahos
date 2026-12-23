# Swipes up and down over the middle of the screen, about 90 movements a second, only while the test window is in front.
import sys, time
sys.argv = ['tp.py', 'R']
exec(open('/tmp/tp.py').read())
def front():
    try: return open(f"/proc/{int(open('/tmp/fgbench.front').read())}/comm").read() == 'fgbench\n'
    except (OSError, ValueError): return False
k = 0
while front():
    a, b = (600, 200) if k % 2 == 0 else (200, 600)
    k += 1; down(640, a); t = time.monotonic()
    try:
        for i in range(1, 41):
            t += .011; time.sleep(max(0, t - time.monotonic()))
            if not front(): break
            move(640, a + (b - a) * i / 40)
    finally: up()
    time.sleep(.12)
