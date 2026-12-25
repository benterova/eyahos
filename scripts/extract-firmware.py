#!/usr/bin/env python3
"""Take the device firmware out of Samsung's stock firmware for the SM-X210. Runs in the build container.

Usage: extract-firmware.py <stock.zip, or folder with the AP_ and BL_ files> <output folder> <temporary folder>
Needs about 15 GB in the temporary folder. The files belong to Samsung, Qualcomm and Chipone: use them on your own tablet, do not publish them.
"""
import pathlib, re, shutil, struct, subprocess, sys, tarfile, zipfile

src, out, tmp = map(pathlib.Path, sys.argv[1:4])
shutil.rmtree(tmp, ignore_errors=True); tmp.mkdir(parents=True)
run = lambda *a, **k: subprocess.run([str(x) for x in a], check=True, **k)

def packages():
    """(name, open stream) of the AP_ and BL_ archives"""
    if src.is_dir():
        for p in sorted(src.iterdir()):
            if re.match(r"(AP|BL)_.*\.tar(\.md5)?$", p.name): yield p.name, p.open("rb")
    else:
        z = zipfile.ZipFile(src)
        for n in z.namelist():
            if re.match(r"(AP|BL)_.*\.tar(\.md5)?$", n): yield n, z.open(n)

want = {"super.img", "modem.bin", "NON-HLOS.bin", "dspso.bin"}
for name, stream in packages():
    if not re.search(r"X210(?![0-9A-Z]*X216)", name): sys.exit(f"{name} is not for the SM-X210")
    with tarfile.open(fileobj=stream, mode="r|") as tar:
        for m in tar:
            base = m.name.removesuffix(".lz4")
            if base not in want or (tmp / base).exists(): continue
            print("unpacking", m.name, flush=True)
            f = tar.extractfile(m)
            with (tmp / base).open("wb") as o:
                if m.name.endswith(".lz4"):
                    p = subprocess.Popen(["lz4", "-dc"], stdin=subprocess.PIPE, stdout=o); shutil.copyfileobj(f, p.stdin, 1 << 20); p.stdin.close()
                    if p.wait(): sys.exit(f"{m.name} is damaged")
                else: shutil.copyfileobj(f, o, 1 << 20)
            want.discard(base)
            if not want & {"super.img", "modem.bin"} and name.startswith("AP"): break
if want: sys.exit("not found in the stock firmware: " + ", ".join(sorted(want)))

# The vendor file system is a logical partition in super.img.
sup = tmp / "super.img"
if sup.open("rb").read(4) == b"\x3a\xff\x26\xed":
    run("simg2img", sup, tmp / "super.raw"); sup.unlink(); sup = tmp / "super.raw"
with sup.open("rb") as f:
    f.seek(4096); magic, _, _, _, _, slots = struct.unpack("<II32sIII", f.read(52))
    if magic != 0x616C4467: sys.exit("super.img has an unknown layout")
    f.seek(4096 * 3); head = f.read(4096)
    if struct.unpack_from("<I", head)[0] != 0x414C5030: sys.exit("super.img has unknown metadata")
    size, = struct.unpack_from("<I", head, 8)
    tables = [struct.unpack_from("<III", head, 80 + 12 * i) for i in range(4)]
    f.seek(4096 * 3 + size); body = f.read(max(o + n * s for o, n, s in tables))
    rows = lambda i, fmt: [struct.unpack_from(fmt, body, tables[i][0] + k * tables[i][2]) for k in range(tables[i][1])]
    parts, extents = rows(0, "<36sIIII"), rows(1, "<QIQI")
    first, count = next((p[2], p[3]) for p in parts if p[0].rstrip(b"\0") in (b"vendor", b"vendor_a") and p[3])
    with (tmp / "vendor.img").open("wb") as o:
        for sectors, kind, start, _ in extents[first:first + count]:
            if kind: o.seek(sectors * 512, 1); continue
            f.seek(start * 512); left = sectors * 512
            while left: b = f.read(min(left, 1 << 24)); o.write(b); left -= len(b)
sup.unlink()

v = tmp / "vendor"; v.mkdir(); img = tmp / "vendor.img"
kind = img.open("rb").read(2048)
if kind[1024:1028] == b"\xe2\xe1\xf5\xe0": run("fsck.erofs", f"--extract={v}", "--no-preserve", "--force", img, stdout=subprocess.DEVNULL)
elif kind[1080:1082] == b"\x53\xef":
    for d in ("firmware", "etc/sensors"): (v / d).mkdir(parents=True); run("debugfs", "-R", f"rdump /{d} {(v / d).parent}", img, stderr=subprocess.DEVNULL)
else: sys.exit("the vendor partition has an unknown file system")
fat = tmp / "fat"; fat.mkdir()
for n in ("NON-HLOS.bin", "modem.bin"): run("mcopy", "-n", "-Q", "-i", tmp / n, "::/image/*.*", fat)
dsp = tmp / "dsp"; dsp.mkdir(); run("debugfs", "-R", f"rdump /adsp {dsp}", tmp / "dspso.bin", stderr=subprocess.DEVNULL)

fw = out / "firmware"; q = fw / "qcom/sm6375/samsung/gta9pwifi"; s = out / "sensors"
for d in (fw, s): shutil.rmtree(d, ignore_errors=True)
def put(files, to, name=None):
    files = list(files)
    if not files: sys.exit(f"nothing found for {to}")
    to.mkdir(parents=True, exist_ok=True)
    for f in files: shutil.copyfile(f, to / (name or f.name))
for g in ("adsp.*", "adspr.jsn", "adsps.jsn", "adspua.jsn", "a615_zap.*", "modem.*", "modemr.jsn", "modemuw.jsn", "wlanmdsp.mbn", "venus.*"): put(fat.glob(g), q)
for g in ("fs1958.fsm", "vpu20_1v.mbn", "vpu20_2v.mbn"): put(v.glob("firmware/" + g), q)
put(v.glob("firmware/crbtfw21.tlv"), fw / "qca"); put(v.glob("firmware/crnv21.bin"), fw / "qca")
put(v.glob("firmware/bdwlan.bin"), fw / "ath10k/WCN3990/hw1.0", "board.bin")
# Touch firmware, one file for each maker of the screen. The tablet picks its own when it starts, see system/panel.
put(v.glob("firmware/chipone_icnl9951r_fw_*.bin"), fw / "chipone")
put((f for f in (dsp / "adsp").rglob("*") if f.is_file()), s / "dsp/adsp")
put(v.glob("etc/sensors/sns_reg_config"), s / "sensors", "sns_reg.conf")
shutil.rmtree(tmp)
print("firmware for your own tablet is in", out)
