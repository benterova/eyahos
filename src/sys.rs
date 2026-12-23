//! Small wrappers around Linux interfaces.
use std::{
    ffi::CString,
    fs::File,
    io::{Read, Write},
    os::fd::{AsRawFd, FromRawFd, RawFd},
    path::Path,
    time::Duration,
};

pub fn signals() -> File {
    unsafe {
        let mut m: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut m);
        libc::sigaddset(&mut m, libc::SIGTERM);
        libc::sigaddset(&mut m, libc::SIGINT);
        libc::sigprocmask(libc::SIG_BLOCK, &m, std::ptr::null_mut());
        File::from_raw_fd(libc::signalfd(-1, &m, libc::SFD_CLOEXEC))
    }
}

pub fn poll(fds: &[RawFd], timeout: Option<Duration>) -> Vec<bool> {
    let mut p: Vec<_> = fds.iter().map(|fd| libc::pollfd { fd: *fd, events: libc::POLLIN, revents: 0 }).collect();
    let ms = timeout.map_or(-1, |t| if t.is_zero() { 0 } else { t.as_millis().min(3_600_000) as i32 + 1 });
    let n = unsafe { libc::poll(p.as_mut_ptr(), p.len() as _, ms) };
    p.iter().map(|p| n > 0 && p.revents != 0).collect()
}

pub fn drain(fd: RawFd) {
    let mut b = [0u8; 256];
    while unsafe { libc::read(fd, b.as_mut_ptr().cast(), b.len()) } > 0 {}
}

pub fn mem_available_mb() -> u64 {
    let s = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    s.lines().find_map(|l| l.strip_prefix("MemAvailable:")?.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(u64::MAX) / 1024
}

/// The request lasts as long as the file is open, so it also ends when this program does.
pub fn latency_request(us: i32) -> Option<File> {
    let mut f = std::fs::OpenOptions::new().write(true).open("/dev/cpu_dma_latency").ok()?;
    f.write_all(&us.to_ne_bytes()).ok()?;
    Some(f)
}

pub struct Inotify(File);
impl Inotify {
    pub fn new() -> Self {
        Inotify(unsafe { File::from_raw_fd(libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK)) })
    }
    /// Watching a directory twice changes nothing, so this can be called again to pick up one that was made anew.
    pub fn watch(&self, dir: &Path) {
        let Ok(c) = CString::new(dir.as_os_str().as_encoded_bytes()) else { return };
        unsafe { libc::inotify_add_watch(self.0.as_raw_fd(), c.as_ptr(), libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVED_TO) };
    }
    pub fn fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
    pub fn read(&self) -> Vec<String> {
        let mut out = vec![];
        let mut b = [0u8; 8192];
        while let Ok(n) = (&self.0).read(&mut b) {
            let mut i = 0;
            while i + 16 <= n {
                let len = u32::from_ne_bytes(b[i + 12..i + 16].try_into().unwrap()) as usize;
                let name = &b[i + 16..i + 16 + len];
                out.push(String::from_utf8_lossy(name.split(|c| *c == 0).next().unwrap_or(&[])).into_owned());
                i += 16 + len;
            }
            if n == 0 {
                break;
            }
        }
        out
    }
}

const EV_KEY: u16 = 1;
const BTN_TOUCH: u16 = 0x14a;

#[repr(C)]
struct InputMask {
    kind: u32,
    size: u32,
    codes: u64,
}

/// The touchscreen, read next to the compositor without taking it away. An event mask lets only "finger down" and
/// "finger up" through, so a moving finger does not wake this program.
pub struct Touch(File);
impl Touch {
    pub fn open() -> Option<Self> {
        use std::os::unix::fs::OpenOptionsExt;
        for e in std::fs::read_dir("/sys/class/input").ok()?.flatten() {
            let n = e.file_name().into_string().ok()?;
            let props = std::fs::read_to_string(e.path().join("device/properties")).unwrap_or_default();
            // INPUT_PROP_DIRECT: the finger is on the picture, unlike on a touchpad.
            if !n.starts_with("event") || u64::from_str_radix(props.trim(), 16).unwrap_or(0) & 2 == 0 {
                continue;
            }
            let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(format!("/dev/input/{n}")).ok()?;
            let none = [0u8; 96];
            let mut keys = none;
            keys[BTN_TOUCH as usize / 8] |= 1 << (BTN_TOUCH % 8);
            // EVIOCSMASK = _IOW('E', 0x93, struct input_mask)
            let set = |kind: u16, bits: &[u8]| {
                let m = InputMask { kind: kind as u32, size: bits.len() as u32, codes: bits.as_ptr() as u64 };
                unsafe { libc::ioctl(f.as_raw_fd(), 0x4010_4593, &m) }
            };
            set(EV_KEY, &keys);
            for k in [2u16, 3, 4] {
                set(k, &none);
            }
            return Some(Touch(f));
        }
        None
    }
    pub fn fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
    /// None: the device is gone. Some(None): nothing new. Some(Some(down)): the finger came down or left.
    pub fn read(&mut self) -> Option<Option<bool>> {
        let mut b = [0u8; 24 * 32];
        let mut last = None;
        loop {
            match self.0.read(&mut b) {
                Ok(0) => return None,
                Ok(n) => {
                    for e in b[..n].chunks_exact(24) {
                        let (t, c) = (u16::from_ne_bytes([e[16], e[17]]), u16::from_ne_bytes([e[18], e[19]]));
                        if t == EV_KEY && c == BTN_TOUCH {
                            last = Some(e[20] != 0)
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Some(last),
                Err(_) => return None,
            }
        }
    }
}
