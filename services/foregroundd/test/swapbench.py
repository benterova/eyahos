# Compares compression methods for the swap with real memory of a test browser. usage: swapbench.py <file with memory pages>
# Works on a zram device of its own that is removed afterwards. The swap in use is not touched. Run as root.
import mmap, os, random, sys, time
data = open(sys.argv[1], 'rb').read(); n = len(data) // 4096; Z = '/sys/block/zram%s/'
dev = open('/sys/class/zram-control/hot_add').read().strip(); z = Z % dev
buf = mmap.mmap(-1, 4096)
try:
    for alg in sys.argv[2:] or ['lz4', 'zstd']:
        w = lambda k, v: open(z + k, 'w').write(v)
        w('reset', '1'); w('comp_algorithm', alg); w('disksize', str(n * 4096))
        time.sleep(.3); fd = os.open('/dev/zram' + dev, os.O_RDWR | os.O_DIRECT)
        t = time.monotonic()
        for i in range(n): buf[:] = data[i * 4096:i * 4096 + 4096]; os.pwritev(fd, [buf], i * 4096)
        tw = time.monotonic() - t; order = list(range(n)); random.Random(1).shuffle(order); l = []
        for i in order:
            t = time.monotonic_ns(); os.preadv(fd, [buf], i * 4096); l.append(time.monotonic_ns() - t)
        os.close(fd); s = open(z + 'mm_stat').read().split(); l.sort()
        print(f"{alg}: {n} pages, ratio {int(s[0]) / int(s[2]):.2f}, write {tw / n * 1e6:.1f} us/page, read median {l[n // 2] / 1e3:.1f} us, p99 {l[n * 99 // 100] / 1e3:.1f} us")
        w('reset', '1')
finally:
    open('/sys/class/zram-control/hot_remove', 'w').write(dev)
