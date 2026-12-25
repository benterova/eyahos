//! The few kernel interfaces the splash needs. Files are opened below directory handles taken at the start, because
//! switch_root moves /dev, /proc and /sys away from this process's own root.
use std::ffi::CString;
use std::io::{Error, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::raw::{c_char, c_int, c_long, c_ulong, c_void};

mod c {
    use super::*;
    #[repr(C)]
    pub struct PollFd {
        pub fd: c_int,
        pub events: i16,
        pub revents: i16,
    }
    #[repr(C)]
    pub struct Time {
        pub s: c_long,
        pub ns: c_long,
    }
    extern "C" {
        pub fn openat(dir: c_int, path: *const c_char, flags: c_int, ...) -> c_int;
        pub fn ioctl(fd: c_int, req: c_ulong, ...) -> c_int;
        pub fn pwrite(fd: c_int, buf: *const c_void, n: usize, at: i64) -> isize;
        pub fn klogctl(cmd: c_int, buf: *mut c_char, n: c_int) -> c_int;
        pub fn kill(pid: c_int, sig: c_int) -> c_int;
        pub fn fork() -> c_int;
        pub fn waitpid(pid: c_int, status: *mut c_int, flags: c_int) -> c_int;
        pub fn setsid() -> c_int;
        pub fn dup2(from: c_int, to: c_int) -> c_int;
        pub fn signal(sig: c_int, f: usize) -> usize;
        pub fn poll(p: *mut PollFd, n: c_ulong, ms: c_int) -> c_int;
        pub fn clock_gettime(id: c_int, t: *mut Time) -> c_int;
        pub fn syscall(n: c_long, ...) -> c_long;
        pub fn memfd_create(name: *const c_char, flags: u32) -> c_int;
        pub fn execv(path: *const c_char, argv: *const *const c_char) -> c_int;
        pub fn _exit(code: c_int) -> !;
        pub fn mlockall(flags: c_int) -> c_int;
    }
}

const RDONLY: c_int = 0;
const RDWR: c_int = 2;
const NOCTTY: c_int = 0o400;
const NONBLOCK: c_int = 0o4000;
const CLOEXEC: c_int = 0o2000000;

pub const SIGHUP: c_int = 1;
pub const SIGINT: c_int = 2;
pub const SIGKILL: c_int = 9;
pub const SIGUSR1: c_int = 10;
pub const SIGPIPE: c_int = 13;
pub const SIGTERM: c_int = 15;

pub struct Dir(OwnedFd);

impl Dir {
    pub fn open(path: &str) -> std::io::Result<Dir> {
        Ok(Dir(std::fs::File::open(path)?.into()))
    }
    fn at(&self, name: &str, flags: c_int) -> std::io::Result<OwnedFd> {
        let n = CString::new(name)?;
        let fd = unsafe { c::openat(self.0.as_raw_fd(), n.as_ptr(), flags | CLOEXEC) };
        if fd < 0 {
            return Err(Error::last_os_error());
        }
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }
    pub fn read(&self, name: &str) -> std::io::Result<String> {
        let mut b = Vec::new();
        std::fs::File::from(self.at(name, RDONLY)?).read_to_end(&mut b)?;
        Ok(String::from_utf8_lossy(&b).into_owned())
    }
    pub fn write(&self, name: &str, text: &[u8]) -> std::io::Result<()> {
        std::fs::File::from(self.at(name, 1 | NOCTTY)?).write_all(text)
    }
}

/// Seconds since the kernel started.
pub fn uptime() -> f32 {
    let mut t = c::Time { s: 0, ns: 0 };
    unsafe { c::clock_gettime(1, &mut t) };
    t.s as f32 + t.ns as f32 * 1e-9
}

/// Which messages of the kernel go to the screen: 7 is the usual amount, 3 only grave ones.
pub fn console_level(n: i32) {
    unsafe { c::klogctl(8, std::ptr::null_mut(), n) };
}

/// The last lines of the kernel's log, ready to print.
pub fn log_tail(dev: &Dir, lines: usize) -> String {
    let mut all = std::collections::VecDeque::new();
    if let Ok(fd) = dev.at("kmsg", RDONLY | NONBLOCK) {
        let mut f = std::fs::File::from(fd);
        let mut b = [0u8; 8192];
        loop {
            match f.read(&mut b) {
                Ok(0) => break,
                Ok(n) => {
                    if let Some(l) = log_line(&String::from_utf8_lossy(&b[..n])) {
                        all.push_back(l);
                        if all.len() > lines {
                            all.pop_front();
                        }
                    }
                }
                // EPIPE: some records were overwritten while reading; go on with the next one.
                Err(e) if e.raw_os_error() == Some(32) => continue,
                Err(_) => break,
            }
        }
    }
    all.into_iter().collect()
}

/// "6,1234,5678901,-;text\n KEY=value" becomes "[    5.678901] text\r\n".
pub fn log_line(rec: &str) -> Option<String> {
    let (head, text) = rec.split_once(';')?;
    let us: u64 = head.split(',').nth(2)?.parse().ok()?;
    let clean: String = text.lines().next()?.chars().filter(|c| !c.is_control()).collect();
    Some(format!("[{:5}.{:06}] {clean}\r\n", us / 1_000_000, us % 1_000_000))
}

/// The numbers of the pictures that the display shows now, from debugfs `dri/N/state`.
pub fn shown_pictures(state: &str) -> Vec<u32> {
    let mut out = Vec::new();
    let mut on = false;
    let mut plane = false;
    for l in state.lines() {
        let t = l.trim();
        if !l.starts_with([' ', '\t']) {
            plane = l.starts_with("plane[");
            on = false;
        } else if plane {
            if let Some(v) = t.strip_prefix("crtc=") {
                on = v != "(null)";
            } else if let Some(v) = t.strip_prefix("fb=") {
                if let (true, Ok(n)) = (on, v.parse()) {
                    if n != 0 {
                        out.push(n);
                    }
                }
            }
        }
    }
    out
}

pub fn display_state(sys: &Dir) -> Option<Vec<u32>> {
    let mut all = Vec::new();
    let mut any = false;
    for n in 0..4 {
        if let Ok(s) = sys.read(&format!("kernel/debug/dri/{n}/state")) {
            any = true;
            all.extend(shown_pictures(&s).into_iter().map(|p| p + n * 100_000));
        }
    }
    any.then_some(all)
}

// ---- text consoles

pub struct Vt(OwnedFd);

impl Vt {
    /// Number of the console in front.
    pub fn front(dev: &Dir) -> Option<u16> {
        let fd = dev.at("tty0", RDWR | NOCTTY | NONBLOCK).ok()?;
        let mut s = [0u16; 3];
        (unsafe { c::ioctl(fd.as_raw_fd(), 0x5603, s.as_mut_ptr()) } == 0).then_some(s[0])
    }
    pub fn open(dev: &Dir, n: u16) -> Option<Vt> {
        dev.at(&format!("tty{n}"), RDWR | NOCTTY | NONBLOCK).ok().map(Vt)
    }
    pub fn is_text(&self) -> bool {
        let mut m: c_int = -1;
        unsafe { c::ioctl(self.0.as_raw_fd(), 0x4B3B, &mut m as *mut c_int) == 0 && m == 0 }
    }
    /// A program such as the compositor has taken charge of this console.
    pub fn is_taken(&self) -> bool {
        let mut m = [0u8; 8];
        unsafe { c::ioctl(self.0.as_raw_fd(), 0x5601, m.as_mut_ptr()) == 0 && m[0] == 1 }
    }
    /// Takes charge of changes away from this console, or lets go of it. The kernel refuses to leave a console in graphics
    /// mode that nobody is in charge of: the desktop's `chvt 7` would fail. If this process dies, the kernel notices and
    /// changes without asking.
    pub fn charge(&self, take: bool) {
        // struct vt_mode: mode, waitv, relsig, acqsig, frsig. The signal is ignored, see main; `allow` asks instead.
        let mut m = [0u8; 8];
        if take {
            m[0] = 1;
            m[2..4].copy_from_slice(&(SIGUSR1 as i16).to_ne_bytes());
            m[4..6].copy_from_slice(&(SIGUSR1 as i16).to_ne_bytes());
        }
        unsafe { c::ioctl(self.0.as_raw_fd(), 0x5602, m.as_ptr()) };
    }
    /// Agrees to a change to another console, if somebody has asked for one.
    pub fn allow(&self) {
        unsafe { c::ioctl(self.0.as_raw_fd(), 0x5605, 1 as c_long) };
    }
    /// Changes from this console, which is in front, to another one, without a detour through text mode.
    pub fn change_to(&self, dev: &Dir, n: u16) -> bool {
        self.charge(true);
        unsafe { c::ioctl(self.0.as_raw_fd(), 0x5606, n as c_long) };
        let done = (0..50).any(|_| {
            self.allow();
            std::thread::sleep(std::time::Duration::from_millis(2));
            Vt::front(dev) == Some(n)
        });
        self.charge(false);
        done
    }
    /// Frees console `n`, if nobody uses it.
    pub fn free(&self, n: u16) {
        unsafe { c::ioctl(self.0.as_raw_fd(), 0x5608, n as c_long) };
    }
    pub fn set_text(&self, text: bool) {
        unsafe { c::ioctl(self.0.as_raw_fd(), 0x4B3A, if text { 0 } else { 1 } as c_long) };
    }
}

// ---- framebuffer

pub struct Frame {
    fd: OwnedFd,
    pub name: String,
    pub w: i32,
    pub h: i32,
    line: usize,
    start: usize,
    bgr: bool,
}

impl Frame {
    pub fn open(dev: &Dir) -> Result<Frame, String> {
        let fd = dev.at("fb0", RDWR).map_err(|e| format!("fb0: {e}"))?;
        let mut v = [0u32; 40];
        let mut f = [0u8; 80];
        unsafe {
            if c::ioctl(fd.as_raw_fd(), 0x4600, v.as_mut_ptr()) != 0 || c::ioctl(fd.as_raw_fd(), 0x4602, f.as_mut_ptr()) != 0 {
                return Err(format!("fb0: {}", Error::last_os_error()));
            }
        }
        let name = String::from_utf8_lossy(&f[..16]).trim_end_matches('\0').to_string();
        let line = u32::from_ne_bytes([f[48], f[49], f[50], f[51]]) as usize;
        let bgr = match (v[6], v[8], v[11], v[14]) {
            (32, 16, 8, 0) => false,
            (32, 0, 8, 16) => true,
            (bits, r, g, b) => return Err(format!("fb0 ({name}): {bits} bits with colours at {r}, {g}, {b} are not supported")),
        };
        let (w, h) = (v[0] as i32, v[1] as i32);
        if !(200..=8192).contains(&w) || !(200..=8192).contains(&h) || line < w as usize * 4 {
            return Err(format!("fb0 ({name}): {w} x {h} is not supported"));
        }
        Ok(Frame { fd, name, w, h, line, start: v[5] as usize * line + v[4] as usize * 4, bgr })
    }

    /// Switches the display on. A new driver leaves that to the text console, which does nothing while it is in graphics
    /// mode, so the screen would stay black until the desktop comes. Without effect if a compositor holds the display.
    pub fn light(&self) {
        let mut v = [0u32; 40];
        unsafe {
            if c::ioctl(self.fd.as_raw_fd(), 0x4600, v.as_mut_ptr()) == 0 {
                v[21] = 128; // activate: FB_ACTIVATE_NOW | FB_ACTIVATE_FORCE
                c::ioctl(self.fd.as_raw_fd(), 0x4601, v.as_mut_ptr());
            }
        }
    }

    /// False once another driver has replaced this one.
    pub fn is_alive(&self) -> bool {
        let mut v = [0u32; 40];
        unsafe { c::ioctl(self.fd.as_raw_fd(), 0x4600, v.as_mut_ptr()) == 0 }
    }

    /// Copies an area of the picture to the screen. Fails if the driver is gone.
    pub fn show(&self, px: &[u32], r: crate::raster::Rect) -> bool {
        let r = r.cut(crate::raster::Rect { x0: 0, y0: 0, x1: self.w, y1: self.h });
        if r.is_empty() {
            return true;
        }
        let mut turned = Vec::new();
        for y in r.y0 as usize..r.y1 as usize {
            let mut row = &px[y * self.w as usize + r.x0 as usize..y * self.w as usize + r.x1 as usize];
            if self.bgr {
                turned.clear();
                turned.extend(row.iter().map(|p| p.swap_bytes() >> 8));
                row = &turned;
            }
            let at = (self.start + y * self.line + r.x0 as usize * 4) as i64;
            if unsafe { c::pwrite(self.fd.as_raw_fd(), row.as_ptr().cast(), row.len() * 4, at) } < 0 {
                return false;
            }
        }
        true
    }
}

// ---- keys

/// True if a volume key is down on any input device. Only looks; the keys still reach everybody else.
pub fn volume_key(dev: &Dir, open: &mut Vec<OwnedFd>, look_for_new: bool) -> bool {
    if look_for_new {
        *open = (0..16).filter_map(|n| dev.at(&format!("input/event{n}"), RDONLY | NONBLOCK).ok()).collect();
    }
    open.iter().any(|fd| {
        let mut keys = [0u8; 96];
        let req = (2u64 << 30 | (keys.len() as u64) << 16 | 0x45 << 8 | 0x18) as c_ulong;
        let ok = unsafe { c::ioctl(fd.as_raw_fd(), req, keys.as_mut_ptr()) } >= 0;
        ok && [114usize, 115].iter().any(|k| keys[k / 8] >> (k % 8) & 1 == 1)
    })
}

// ---- processes and modules

#[cfg(target_arch = "aarch64")]
const NR: (c_long, c_long) = (273, 106);
#[cfg(target_arch = "x86_64")]
const NR: (c_long, c_long) = (313, 176);

pub fn load_module(path: &str) -> Result<(), String> {
    let f = std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let none = CString::default();
    if unsafe { c::syscall(NR.0, f.as_raw_fd() as c_long, none.as_ptr(), 0 as c_long) } == 0 {
        return Ok(());
    }
    match Error::last_os_error() {
        e if e.raw_os_error() == Some(17) => Ok(()), // already there
        e => Err(format!("{path}: {e}")),
    }
}

pub fn unload_module(name: &str) {
    let n = CString::new(name).unwrap_or_default();
    unsafe { c::syscall(NR.1, n.as_ptr(), 0o4000 as c_long) };
}

pub fn send(pid: i32, sig: i32) -> bool {
    unsafe { c::kill(pid, sig) == 0 }
}

pub fn on_signal(sig: i32, f: Option<extern "C" fn(c_int)>) {
    unsafe { c::signal(sig, f.map_or(1, |f| f as *const () as usize)) };
}

/// Own session and nothing left of the caller's input and output, so that a shell does not wait for it.
pub fn detach(dev: &Dir) {
    unsafe { c::setsid() };
    if let Ok(null) = dev.at("null", RDWR) {
        for n in 0..3 {
            unsafe { c::dup2(null.as_raw_fd(), n) };
        }
    }
}

/// Keeps the program in memory, so that it goes on even if the storage behind it is gone.
pub fn stay_in_memory() {
    unsafe { c::mlockall(1) };
}

pub fn quit(code: i32) -> ! {
    unsafe { c::_exit(code) }
}

/// Splits into parent (Some(child)) and child (None). Only used before any thread exists.
pub fn split() -> std::io::Result<Option<i32>> {
    match unsafe { c::fork() } {
        -1 => Err(Error::last_os_error()),
        0 => Ok(None),
        n => Ok(Some(n)),
    }
}

/// None while the child runs; otherwise its exit code, or -1 if a signal ended it.
pub fn ended(pid: i32) -> Option<i32> {
    let mut s = 0;
    match unsafe { c::waitpid(pid, &mut s, 1) } {
        0 => None,
        n if n == pid && s & 0x7F == 0 => Some(s >> 8 & 255),
        _ => Some(-1),
    }
}

/// Waits for data on a pipe. Some(false): nothing came in time. None: a signal arrived.
pub fn wait_readable(fd: RawFd, ms: i32) -> Option<bool> {
    let mut p = c::PollFd { fd, events: 1, revents: 0 };
    match unsafe { c::poll(&mut p, 1, ms) } {
        -1 => None,
        n => Some(n > 0),
    }
}

/// Starts the program again from a copy in memory, so that it does not keep the root file system busy at shutdown.
pub fn run_from_memory(args: &[&str]) {
    let Ok(image) = std::fs::read("/proc/self/exe") else { return };
    let name = CString::new("eyahos-splash").unwrap_or_default();
    let fd = unsafe { c::memfd_create(name.as_ptr(), 1) };
    if fd < 0 {
        return;
    }
    let mut f = unsafe { std::fs::File::from_raw_fd(fd) };
    if f.write_all(&image).is_err() {
        return;
    }
    let args: Vec<CString> = args.iter().filter_map(|a| CString::new(*a).ok()).collect();
    let mut list: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).collect();
    list.push(std::ptr::null());
    if let Ok(path) = CString::new(format!("/proc/self/fd/{fd}")) {
        unsafe { c::execv(path.as_ptr(), list.as_ptr()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_lines() {
        assert_eq!(log_line("6,339,5140900,-;NET: Registered\n SUBSYSTEM=x\n").unwrap(), "[    5.140900] NET: Registered\r\n");
        assert_eq!(log_line("3,1,12,c;bad \x1b[2J thing").unwrap(), "[    0.000012] bad [2J thing\r\n");
        assert!(log_line("garbage").is_none());
    }

    #[test]
    fn display_state_text() {
        let s = "plane[31]: plane-0\n\tcrtc=crtc-0\n\tfb=60\n\t\tallocated by = [fbcon]\n\t\trefcount=2\n\tcrtc-pos=1200x1920+0+0\n\
                 plane[37]: plane-1\n\tcrtc=(null)\n\tfb=0\ncrtc[50]: crtc-0\n\tenable=1\nplane[38]: c\n\tcrtc=crtc-0\n\tfb=71\n";
        assert_eq!(shown_pictures(s), [60, 71]);
        assert!(shown_pictures("").is_empty());
    }
}
