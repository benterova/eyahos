#!/usr/bin/env python3
"""Talk to the rescue shell that the tablet offers over USB when it has no system, or after three failed starts.

  tablet.py wait [seconds]       wait for the rescue shell
  tablet.py check                show the model and the partitions that matter; writes nothing
  tablet.py backup <folder>      copy the partitions that exist only on this one tablet to the PC; writes nothing on the tablet
  tablet.py install <image>      ERASES the user data partition, writes the system there, reads it back and compares
  tablet.py run <command>        run one command in the rescue shell

The rescue shell has no password and no encryption. It is reachable only through the USB cable: use a PC that you trust.
"""
import hashlib, os, pathlib, re, socket, sys, threading, time, zlib

HOST, DATA_PORT, MB = "172.16.42.1", 9000, 1 << 20
# Calibration, serial numbers and keys of this one tablet. Samsung's firmware files do not contain them.
UNIQUE = ["efs", "sec_efs", "persist", "modemst1", "modemst2", "fsg", "fsc", "param", "devinfo", "keydata", "keyrefuge", "steady", "misc"]
# Replaced by the installation. Stock firmware contains them too; a copy makes the way back simpler.
REPLACED = ["boot", "vendor_boot", "dtbo", "vbmeta"]

def fail(text): sys.exit("ERROR: " + text)

def run(command, timeout=20):
    """Run a command over telnet; returns (exit code, output)."""
    s = socket.create_connection((HOST, 23), 5); s.settimeout(1); raw = b""
    def plain(d):
        out, i = b"", 0
        while i < len(d):
            if d[i] == 255 and i + 2 < len(d):
                if d[i + 1] in (251, 253): s.sendall(bytes([255, 254 if d[i + 1] == 251 else 252, d[i + 2]]))
                i += 3
            else: out += d[i:i + 1]; i += 1
        return out
    time.sleep(.5)
    s.sendall(("export PS1=; stty -echo 2>/dev/null; echo ST''ART; " + command + "; echo EN''D:$?:\n").encode())
    end = time.time() + timeout
    while time.time() < end and not re.search(rb"END:\d+:", raw):
        try: d = s.recv(65536)
        except socket.timeout: continue
        if not d: break
        raw += plain(d)
    s.close(); text = raw.decode("utf8", "replace").replace("\r", "").split("START\n", 1)[-1]
    m = re.search(r"END:(\d+):", text)
    if not m: fail(f"no answer from the tablet in {timeout} seconds: {command[:60]}")
    return int(m[1]), text[:m.start()]

def must(command, timeout=20):
    code, out = run(command, timeout)
    if code: fail(f"'{command[:80]}' failed on the tablet: {out.strip()[-300:]}")
    return out

def wait(seconds):
    end = time.time() + seconds
    while time.time() < end:
        try: socket.create_connection((HOST, 23), 2).close(); return
        except OSError: time.sleep(2)
    fail(f"no rescue shell at {HOST}. Look at the tablet's screen, and check that the PC has an address in 172.16.42.x on the new USB network")

def partitions():
    """name -> (device, bytes). Names come from the partition table, so nothing depends on the order of the disks."""
    out = must("for u in /sys/class/block/*/uevent; do d=${u%/uevent}; n=$(sed -n 's/^PARTNAME=//p' $u); [ -n \"$n\" ] && echo \"P $n ${d##*/} $(cat $d/size)\"; done; true", 60)
    found = {}
    for line in out.splitlines():
        f = line.split()
        if len(f) == 4 and f[0] == "P" and f[3].isdigit():
            if f[1] in found: fail(f"two partitions are called {f[1]}")
            found[f[1]] = (f[2], int(f[3]) * 512)
    return found

def model():
    out = must("tr '\\0' '\\n' < /proc/device-tree/compatible; echo; tr '\\0' '\\n' < /proc/device-tree/model; echo")
    if "gta9pwifi" not in out: fail("this is not a Galaxy Tab A9+ Wi-Fi (gta9pwifi): " + " ".join(out.split()))
    return out.strip().splitlines()[-1]

def target(parts, release=False):
    if "userdata" not in parts: fail("there is no partition called userdata")
    dev, size = parts["userdata"]
    if not re.fullmatch(r"[a-z]+[0-9]+", dev): fail(f"unexpected device name {dev}")
    if size < 16 << 30: fail(f"userdata has only {size >> 30} GB, which does not look right")
    # After failed starts the old system is mounted on /newroot. Writing to a mounted partition would damage the new one.
    if release and "/newroot" in must(f"grep '^/dev/{dev} ' /proc/mounts; true"): run("umount /newroot")
    if must(f"grep -c '^/dev/{dev} ' /proc/mounts; true").split()[0] != "0": fail("userdata is in use. Start the tablet into the rescue shell first")
    return dev, size

def connect():
    for _ in range(30):
        try: return socket.create_connection((HOST, DATA_PORT), 5)
        except OSError: time.sleep(.5)
    fail("the tablet does not open the data connection")

def backup(folder):
    folder = pathlib.Path(folder); model(); parts = partitions()
    if folder.exists() and any(folder.iterdir()): fail(f"{folder} is not empty; an old backup is never overwritten")
    missing = [n for n in ("efs", "persist") if n not in parts]
    if missing: fail("partitions not found: " + ", ".join(missing))
    folder.mkdir(parents=True, exist_ok=True); folder.chmod(0o700); sums = []
    for name in UNIQUE + REPLACED:
        if name not in parts: continue
        dev, size = parts[name]
        if size > 512 * MB: print(f"{name}: skipped, {size >> 20} MB"); continue
        file, digest, res = folder / f"{name}.img", hashlib.sha256(), []
        t = threading.Thread(target=lambda: res.append(run(f"dd if=/dev/{dev} bs=1M 2>/dev/null | nc -l -p {DATA_PORT}", 300))); t.start()
        with connect() as c, os.fdopen(os.open(file, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as f:
            c.settimeout(60)
            while d := c.recv(MB): f.write(d); digest.update(d)
        t.join()
        if file.stat().st_size != size: fail(f"{name}: got {file.stat().st_size} of {size} bytes")
        if must(f"sha256sum /dev/{dev}", 120).split()[0] != digest.hexdigest(): fail(f"{name}: the copy differs from the tablet")
        sums.append(f"{digest.hexdigest()}  {file.name}\n"); print(f"{name}: {size >> 10} KB, checked", flush=True)
    (folder / "SHA256SUMS").write_text("".join(sums))
    print(f"\nThe backup is in {folder}. Keep a second copy somewhere else, and keep it private: it identifies your tablet.")

def install(image):
    image = pathlib.Path(image); size = image.stat().st_size
    if size % MB: fail("the image has an odd size")
    with image.open("rb") as f:
        f.seek(1080)
        if f.read(2) != b"\x53\xef": fail("the image is not an ext4 file system")
    print("tablet:", model()); dev, room = target(partitions(), release=True)
    if size > room: fail("the image is larger than the partition")
    print(f"writing {size >> 20} MB to userdata ({dev}, {room >> 30} GB)", flush=True)
    res, digest, start = [], hashlib.sha256(), time.time()
    t = threading.Thread(target=lambda: res.append(run(f"set -o pipefail; nc -l -p {DATA_PORT} | gunzip -c | dd of=/dev/{dev} bs=1M conv=fsync 2>&1 && sync", 3600))); t.start()
    pack, sent, shown = zlib.compressobj(1, zlib.DEFLATED, 31), 0, 0
    with connect() as c, image.open("rb") as f:
        c.settimeout(300)
        while d := f.read(4 * MB):
            digest.update(d); c.sendall(pack.compress(d)); sent += len(d)
            if sent * 10 // size > shown: shown = sent * 10 // size; print(f"  {shown * 10} %", flush=True)
        c.sendall(pack.flush()); c.shutdown(socket.SHUT_WR)
        t.join()
    if not res or res[0][0]: fail("writing failed: " + (res[0][1][-300:] if res else "no answer") + "\nThe tablet has no complete system now. Run install again")
    print(f"written in {time.time() - start:.0f} s, reading it back", flush=True)
    got = must(f"echo 3 > /proc/sys/vm/drop_caches; dd if=/dev/{dev} bs=1M count={size // MB} 2>/dev/null | sha256sum", 1800).split()[0]
    if got != digest.hexdigest(): fail("the tablet holds something else than the image. Run install again")
    print("the tablet holds exactly the image")

if __name__ == "__main__":
    a = sys.argv[1:]
    match a:
        case ["wait", *n]: wait(int(n[0]) if n else 120); print("the rescue shell answers")
        case ["check"]:
            print("tablet:", model()); p = partitions(); d, s = target(p); print(f"userdata: {d}, {s >> 30} GB")
            print("to back up:", ", ".join(n for n in UNIQUE + REPLACED if n in p))
        case ["backup", folder]: backup(folder)
        case ["install", image]: install(image)
        case ["run", *words] if words: code, out = run(" ".join(words), 60); print(out, end=""); sys.exit(code)
        case _: sys.exit(__doc__)
