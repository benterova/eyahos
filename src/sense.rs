//! What the engine observes: when the desktop starts to draw, how many pictures reach the screen, warmth and battery.
//! Every sensor can be missing. Then the engine works without it, with the fixed boosts only.
use std::{
    fs::File,
    os::{
        fd::{AsRawFd, FromRawFd, RawFd},
        unix::fs::FileExt,
    },
    path::PathBuf,
};

/// Wakes this program after the compositor used a certain amount of processor time. While nothing moves on the screen the
/// compositor sleeps, and so does this program; no timer is needed to notice that a video or an animation started.
pub struct Activity {
    pid: u32,
    ms: u64,
    counters: Vec<Counter>,
}
struct Counter {
    tid: i32,
    fd: File,
    ring: *mut u8,
}
const RING: usize = 2 * 4096;
impl Drop for Counter {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.ring.cast(), RING) };
    }
}

/// The start of the kernel's perf_event_attr, in its first published size.
#[repr(C)]
#[derive(Default)]
struct Attr {
    kind: u32,
    size: u32,
    config: u64,
    period: u64,
    sample_type: u64,
    read_format: u64,
    flags: u64,
    wakeup_events: u32,
    bp_type: u32,
    bp_addr: u64,
}

fn counter(tid: i32, ns: u64) -> Option<Counter> {
    // Software event 1: the processor time of one thread.
    let a = Attr { kind: 1, size: size_of::<Attr>() as u32, config: 1, period: ns, wakeup_events: 1, ..Default::default() };
    const CLOEXEC: libc::c_ulong = 8;
    unsafe {
        let fd = libc::syscall(libc::SYS_perf_event_open, &a, tid, -1, -1, CLOEXEC) as i32;
        if fd < 0 {
            return None;
        }
        let fd = File::from_raw_fd(fd);
        let ring = libc::mmap(std::ptr::null_mut(), RING, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd.as_raw_fd(), 0);
        (ring != libc::MAP_FAILED).then(|| Counter { tid, fd, ring: ring.cast() })
    }
}

impl Activity {
    /// The main thread of the compositor and the threads that draw one screen each.
    pub fn open(pid: u32, ms: u64) -> Self {
        let tasks = std::fs::read_dir(format!("/proc/{pid}/task")).into_iter().flatten().flatten();
        let draws = |t: &str| t == pid.to_string() || std::fs::read_to_string(format!("/proc/{pid}/task/{t}/comm")).is_ok_and(|c| c.starts_with("surface-"));
        let ids = tasks.filter_map(|t| t.file_name().into_string().ok()).filter(|t| draws(t)).filter_map(|t| t.parse().ok());
        Activity { pid, ms, counters: ids.take(4).filter_map(|t| counter(t, ms * 1_000_000)).collect() }
    }
    pub fn none() -> Self {
        Activity { pid: 0, ms: 0, counters: vec![] }
    }
    /// A thread ended, as it does when a screen is switched off. Its counter would report that without end.
    pub fn refresh(&mut self, always: bool) {
        let gone = |c: &Counter| !std::path::Path::new(&format!("/proc/{}/task/{}", self.pid, c.tid)).exists();
        if self.pid != 0 && (always || self.counters.iter().any(gone)) {
            *self = Self::open(self.pid, self.ms)
        }
    }
    pub fn fds(&self) -> impl Iterator<Item = RawFd> {
        self.counters.iter().map(|c| c.fd.as_raw_fd())
    }
    pub fn is_empty(&self) -> bool {
        self.counters.is_empty()
    }
    pub fn drain(&self) {
        for c in &self.counters {
            // data_head and data_tail in the first page: everything in the buffer counts as read.
            unsafe {
                let head = std::ptr::read_volatile(c.ring.add(1024).cast::<u64>());
                std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
                std::ptr::write_volatile(c.ring.add(1032).cast::<u64>(), head);
            }
        }
    }
    pub fn enable(&self, on: bool) {
        const ENABLE: libc::c_ulong = 0x2400;
        const DISABLE: libc::c_ulong = 0x2401;
        for c in &self.counters {
            unsafe { libc::ioctl(c.fd.as_raw_fd(), (if on { ENABLE } else { DISABLE }) as _, 0) };
        }
    }
}

/// Counts the pictures that the display controller was given, from the status that its driver publishes.
/// The line with the number is missing when the screen did not refresh since the last reading; then the last number holds.
pub struct Pictures(File, std::cell::Cell<u64>);
impl Pictures {
    pub fn open() -> Option<Self> {
        let crtcs = std::fs::read_dir("/sys/kernel/debug/dri").ok()?.flatten().flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten());
        let files = crtcs.filter(|c| c.file_name().to_string_lossy().starts_with("crtc-")).filter_map(|c| File::open(c.path().join("status")).ok());
        files.map(|f| Pictures(f, Default::default())).find(|p| p.count().is_some())
    }
    pub fn count(&self) -> Option<u64> {
        let mut b = [0u8; 2048];
        let mut n = 0;
        while n < b.len() {
            match self.0.read_at(&mut b[n..], n as u64) {
                Ok(0) => break,
                Ok(k) => n += k,
                Err(_) => return None,
            }
        }
        let text = String::from_utf8_lossy(&b[..n]);
        if n == 0 || !text.starts_with("crtc") {
            return None;
        }
        self.1.set(parse_count(&text).unwrap_or(self.1.get()));
        Some(self.1.get())
    }
}
fn parse_count(s: &str) -> Option<u64> {
    s.split("total_framecount:").nth(1)?.split_whitespace().next()?.parse().ok()
}

/// Temperatures in degrees. They are only read; the kernel's own limits stay as they are.
pub struct Warmth(Vec<PathBuf>);
impl Warmth {
    pub fn open() -> Self {
        let zones = std::fs::read_dir("/sys/class/thermal").into_iter().flatten().flatten().map(|e| e.path());
        let wanted = |p: &PathBuf| std::fs::read_to_string(p.join("type")).is_ok_and(|t| ["cluster0-thermal", "cluster1-thermal", "gpuss0-thermal"].contains(&t.trim()));
        Warmth(zones.filter(wanted).map(|p| p.join("temp")).collect())
    }
    /// The warmest one, or NaN without any.
    pub fn read(&self) -> f64 {
        self.0.iter().filter_map(|p| number(p.to_str()?)).fold(f64::NAN, f64::max) / 1000.0
    }
}

fn number(p: &str) -> Option<f64> {
    std::fs::read_to_string(p).ok()?.trim().parse().ok()
}

#[derive(Clone, Copy, Debug)]
pub struct Battery {
    pub temp: f64,
    pub percent: f64,
    pub discharging: bool,
    /// Power that leaves the battery, in milliwatts.
    pub milliwatts: f64,
}
impl Battery {
    pub fn read() -> Self {
        let f = |n: &str| number(&format!("/sys/class/power_supply/battery/{n}")).unwrap_or(f64::NAN);
        let discharging = std::fs::read_to_string("/sys/class/power_supply/battery/status").is_ok_and(|s| s.trim() == "Discharging");
        Battery { temp: f("temp") / 10.0, percent: f("capacity"), discharging, milliwatts: (f("current_now") * f("voltage_now")).abs() / 1e9 }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn count() {
        assert_eq!(super::parse_count("vblank fps:42 count:7 total:9ms total_framecount:110323\n"), Some(110323));
        assert_eq!(super::parse_count("nothing"), None);
    }
}
