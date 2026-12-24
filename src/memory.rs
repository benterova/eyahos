//! Compresses the memory of browser tabs in the background early, instead of waiting until memory is short.
//!
//! A browser keeps all its tabs in one control group, so `cg::reclaim` cannot tell the tab in front from the others. The
//! browser itself can: it lowers the priority ("nice") of every page process that is neither seen nor heard. That needs
//! the permission to raise it again, see `linux/extra/memory/system`. Without it all
//! processes keep the normal priority, nothing counts as background, and this file does nothing.
//!
//! Four things keep a page out of this: the browser gives it the normal priority (in front, in view, or heard), its
//! application records sound (a call), it has a call or sound of its own, silent or not, or it works all the time (a video
//! without sound, a download, a game).
//!
//! The memory moves to compressed swap. Nothing is lost and no page reloads: coming back costs reading it again.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// One process: its number, and its start time, so that a reused number is noticed.
pub type Id = (u32, u64);

/// A page that needs more than this much of one core, in percent, is doing something. It is asked again later.
const BUSY: f64 = 3.0;

/// Looks at most this often. It only looks after a touch, never by a timer of its own at rest.
const PAUSE: Duration = Duration::from_secs(20);

/// What `Tabs::look` found.
#[derive(Default, Debug, PartialEq)]
pub struct Found {
    /// Came back from the background or ended since the last look.
    pub left: Vec<Id>,
    /// Long enough in the background, not compressed since.
    pub ready: Vec<Id>,
}

struct Waiting {
    /// When it has waited long enough.
    due: Instant,
    /// Processor time in hundredths of a second, and when it was read.
    used: u64,
    at: Instant,
    done: bool,
}

#[derive(Default)]
pub struct Tabs {
    known: HashMap<Id, Waiting>,
    looked: Option<Instant>,
    /// When to look again without a touch: once for each tab that went to the background, and only while memory is short.
    pub wake: Option<Instant>,
    /// Memory was short at the last look.
    short: bool,
}

impl Tabs {
    pub fn due(&self, now: Instant) -> bool {
        self.looked.is_none_or(|t| now.saturating_duration_since(t) >= PAUSE) || self.next().is_some_and(|t| t <= now)
    }

    /// Something happened too soon after the last look, for example a new tab went to the background: look once more when the
    /// pause is over, or it would be missed until the next touch. Not while memory is free.
    pub fn later(&mut self) {
        if let Some(t) = self.looked.filter(|_| self.short).map(|t| t + PAUSE) {
            self.wake = Some(self.wake.map_or(t, |w| w.min(t)))
        }
    }

    /// When the next process has waited long enough.
    fn next(&self) -> Option<Instant> {
        self.known.values().filter(|w| !w.done).map(|w| w.due).min()
    }

    /// Takes the processes that are in the background now. Those that have been there for `after` are ready, but only while
    /// memory is short and if they did almost nothing meanwhile. A process that was in front in between starts from zero.
    /// The numbers are the processor time used so far.
    pub fn look(&mut self, now: Instant, background: &HashMap<Id, u64>, after: Duration, short: bool) -> Found {
        self.looked = Some(now);
        let mut found = Found::default();
        self.known.retain(|id, _| {
            let still = background.contains_key(id);
            found.left.extend((!still).then_some(*id));
            still
        });
        for (id, used) in background {
            self.known.entry(*id).or_insert(Waiting { due: now + after, used: *used, at: now, done: false });
        }
        if short {
            for (id, w) in self.known.iter_mut().filter(|(_, w)| !w.done && w.due <= now) {
                let used = background[id];
                let percent = used.saturating_sub(w.used) as f64 / now.saturating_duration_since(w.at).as_secs_f64().max(0.01);
                (w.used, w.at) = (used, now);
                if percent > BUSY {
                    w.due = now + after;
                    continue;
                }
                w.done = true;
                found.ready.push(*id);
            }
        } else {
            // Enough free memory: ask again after the next touch, not at once.
            self.known.values_mut().filter(|w| !w.done && w.due <= now).for_each(|w| w.due = now + PAUSE);
        }
        self.short = short;
        self.wake = if short { self.next() } else { None };
        found
    }
}

/// Processor time used so far, in hundredths of a second, from /proc/PID/stat.
fn used(stat: &str) -> Option<u64> {
    let f: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    Some(f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?)
}

/// Priority and start time from /proc/PID/stat. The name in brackets can contain anything, also brackets and spaces.
fn nice_and_start(stat: &str) -> Option<(i64, u64)> {
    let f: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    Some((f.get(16)?.parse().ok()?, f.get(19)?.parse().ok()?))
}

/// A page process of a Chromium browser or an Electron program. Extensions count as pages here: they are asleep mostly.
fn is_page(cmdline: &str) -> bool {
    // Chromium separates the arguments of its child processes with spaces, everybody else with zeros.
    cmdline.split(['\0', ' ']).any(|a| a == "--type=renderer")
}

fn read(p: String) -> String {
    std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

/// The names of the threads that Chromium starts in a page for a call or for sound (the kernel cuts them at 15 letters). They
/// cover what the priority does not: a call in which nobody speaks and the microphone is off. WebRTC's threads stay until the
/// page is closed, so a page that had a call is left alone for good.
fn in_use(thread: &str) -> bool {
    ["WebRTC_", "AudioOutputDev", "AudioInputDev"].iter().any(|n| thread.starts_with(n))
}

fn has_call_or_sound(pid: u32) -> bool {
    std::fs::read_dir(format!("/proc/{pid}/task")).is_ok_and(|d| d.flatten().any(|t| in_use(&read(t.path().join("comm").display().to_string()))))
}

/// The page processes in these control groups that the browser has put into the background, with their processor time.
pub fn background<'a>(groups: impl Iterator<Item = &'a PathBuf>) -> HashMap<Id, u64> {
    let mut out = HashMap::new();
    for g in groups {
        for pid in read(format!("{}/cgroup.procs", g.display())).lines().filter_map(|l| l.parse::<u32>().ok()) {
            // The cheap file first: most processes have the normal priority.
            let stat = read(format!("/proc/{pid}/stat"));
            if let Some((nice, start)) = nice_and_start(&stat)
                && nice > 0
                && !has_call_or_sound(pid)
                && is_page(&read(format!("/proc/{pid}/cmdline")))
            {
                out.insert((pid, start), used(&stat).unwrap_or(0));
            }
        }
    }
    out
}

/// Chromium gives every page this value, the one in front as well, and never changes it on Linux.
const PAGE: &str = "300";
const BACKGROUND_PAGE: &str = "600";

/// When memory runs out the kernel ends the process with the highest value first. With this it takes a tab in the
/// background and not the one in front. Any value that is not from Chromium or from here stays as it is.
pub fn expendable(id: Id, yes: bool) {
    let (from, to) = if yes { (PAGE, BACKGROUND_PAGE) } else { (BACKGROUND_PAGE, PAGE) };
    let f = format!("/proc/{}/oom_score_adj", id.0);
    if nice_and_start(&read(format!("/proc/{}/stat", id.0))).is_some_and(|(_, t)| t == id.1) && read(f.clone()).trim() == from {
        let _ = std::fs::write(f, to);
    }
}

/// Puts the values of all pages back.
pub fn reset() {
    for pid in std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok()) {
        if is_page(&read(format!("/proc/{pid}/cmdline"))) && let Some((_, start)) = nice_and_start(&read(format!("/proc/{pid}/stat"))) {
            expendable((pid, start), false)
        }
    }
}

/// The parts of a process that only it uses and that only swap can hold: private, writable, without a file.
fn own_memory(maps: &str) -> Vec<(usize, usize)> {
    let one = |l: &str| {
        let mut f = l.split_whitespace();
        let (range, mode, _, _, inode, name) = (f.next()?, f.next()?, f.next()?, f.next()?, f.next()?, f.next().unwrap_or(""));
        let (a, b) = range.split_once('-')?;
        let (a, b) = (usize::from_str_radix(a, 16).ok()?, usize::from_str_radix(b, 16).ok()?);
        let own = inode == "0" && mode.starts_with("rw") && mode.ends_with('p') && (name.is_empty() || name == "[heap]" || name.starts_with("[anon:"));
        (own && b > a).then_some((a, b))
    };
    maps.lines().filter_map(one).collect()
}

/// Asks the kernel to move this memory of another process to the swap. False: the process is gone or it is not allowed.
fn page_out(pidfd: &std::os::fd::OwnedFd, part: &[(usize, usize)]) -> bool {
    use std::os::fd::AsRawFd;
    let v: Vec<libc::iovec> = part.iter().map(|(a, b)| libc::iovec { iov_base: *a as *mut _, iov_len: b - a }).collect();
    // SAFETY: `v` lives until the call returns and holds v.len() entries. Its addresses belong to the other process: the
    // kernel checks them against that process and never reads or writes them in this one. MADV_PAGEOUT keeps the content.
    unsafe { libc::syscall(libc::SYS_process_madvise, pidfd.as_raw_fd(), v.as_ptr(), v.len(), libc::MADV_PAGEOUT, 0) >= 0 }
}

fn open(id: Id) -> Option<std::os::fd::OwnedFd> {
    use std::os::fd::{FromRawFd, OwnedFd};
    // SAFETY: pidfd_open takes two numbers and returns a new descriptor or -1, which is checked before it gets an owner.
    let fd = unsafe {
        let fd = libc::syscall(libc::SYS_pidfd_open, id.0, 0);
        if fd < 0 {
            return None;
        }
        OwnedFd::from_raw_fd(fd as i32)
    };
    // The number could have been given to a new process before the descriptor was open.
    (nice_and_start(&read(format!("/proc/{}/stat", id.0)))?.1 == id.1).then_some(fd)
}

/// At most this much per step, so that a tab that comes back does not wait long.
const STEP: usize = 8 << 20;

/// Ranges cut into steps of at most STEP.
fn steps(ranges: &[(usize, usize)]) -> Vec<Vec<(usize, usize)>> {
    let (mut all, mut now, mut size) = (vec![], vec![], 0);
    for &(mut a, b) in ranges {
        while a < b {
            let n = (b - a).min(STEP - size);
            now.push((a, a + n));
            (a, size) = (a + n, size + n);
            // The kernel takes at most 1024 ranges at once.
            if size == STEP || now.len() == 1024 {
                all.push(std::mem::take(&mut now));
                size = 0;
            }
        }
    }
    all.extend((!now.is_empty()).then_some(now));
    all
}

fn squeeze(id: Id) {
    let Some(fd) = open(id) else { return };
    for s in steps(&own_memory(&read(format!("/proc/{}/maps", id.0)))) {
        // Stop as soon as the browser wants the page back in front.
        if nice_and_start(&read(format!("/proc/{}/stat", id.0))).is_none_or(|(n, t)| n <= 0 || t != id.1) || !page_out(&fd, &s) {
            return;
        }
    }
}

/// Runs in a thread of its own at the lowest priority, one process after the other.
pub fn compress(ids: Vec<Id>) {
    if ids.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        crate::cg::lowest_priority();
        ids.into_iter().for_each(squeeze);
    });
}

/// Memory of the graphics driver that this process holds, in bytes. Several descriptors can stand for one client.
fn graphics(fdinfo: &[String]) -> u64 {
    let mut clients: HashMap<&str, u64> = HashMap::new();
    for t in fdinfo {
        let field = |k: &str| t.lines().find_map(|l| l.strip_prefix(k)).map(str::trim);
        if field("drm-driver:") != Some("msm") {
            continue;
        }
        let Some(id) = field("drm-client-id:") else { continue };
        let mut f = field("drm-resident-memory:").unwrap_or("0").split_whitespace();
        let n: u64 = f.next().and_then(|n| n.parse().ok()).unwrap_or(0);
        clients.insert(id, n * match f.next() { Some("KiB") => 1 << 10, Some("MiB") => 1 << 20, _ => 1 });
    }
    clients.values().sum()
}

/// The graphics memory of all processes in this control group.
pub fn graphics_of(group: &Path) -> u64 {
    let of = |pid: &str| {
        let files = std::fs::read_dir(format!("/proc/{pid}/fd")).into_iter().flatten().flatten();
        // Only the graphics device, so that a browser with a thousand open files stays cheap.
        let gpu = files.filter(|f| std::fs::read_link(f.path()).is_ok_and(|t| t.starts_with("/dev/dri")));
        graphics(&gpu.map(|f| read(format!("/proc/{pid}/fdinfo/{}", f.file_name().to_string_lossy()))).collect::<Vec<_>>())
    };
    read(format!("{}/cgroup.procs", group.display())).lines().map(of).sum()
}

/// Lets the graphics driver give up the buffers that were not used for the longest time, up to this many bytes. The driver
/// does the same by itself when memory is short, but never for `memory.reclaim` of one group: its cache is global. The file
/// takes only buffers that the graphics processor is not using. They become normal memory that can go to the swap.
pub fn release_graphics(bytes: u64) {
    let devices = std::fs::read_dir("/sys/kernel/debug/dri").into_iter().flatten().flatten();
    // The same device can appear under several names, so only the first one is asked.
    if let Some(f) = devices.map(|d| d.path().join("shrink")).find(|f| f.exists()) {
        let _ = std::fs::write(f, (bytes / 4096).to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const MIN: Duration = Duration::from_secs(60);

    fn stat(pid: u32, nice: i64, start: u64) -> String {
        format!("{pid} (brave (x) 1) S 1 2 3 0 -1 4 5 6 7 8 9 10 11 12 20 {nice} 21 0 {start} 99 98")
    }

    #[test]
    fn priority_and_start() {
        assert_eq!(nice_and_start(&stat(7, 5, 4711)), Some((5, 4711)));
        assert_eq!(nice_and_start(&stat(7, -8, 1)), Some((-8, 1)));
        assert_eq!(nice_and_start(""), None);
        assert_eq!(nice_and_start("7 (x) S 1"), None);
        let own = nice_and_start(&read("/proc/self/stat".into())).unwrap();
        // SAFETY: getpriority takes two numbers and returns one.
        assert_eq!(own.0, unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) } as i64);
        assert!(own.1 > 0);
    }

    #[test]
    fn pages() {
        assert!(is_page("/opt/brave --type=renderer --lang=en"));
        assert!(is_page("/opt/brave\0--type=renderer\0--extension-process\0"));
        assert!(!is_page("/opt/brave --type=gpu-process"));
        assert!(!is_page("grep --type=rendererx"));
    }

    #[test]
    fn only_memory_of_its_own() {
        let m = "1000-3000 rw-p 00000000 00:00 0 \n\
                 3000-4000 r-xp 00000000 08:23 77 /opt/brave\n\
                 4000-5000 rw-p 00001000 08:23 77 /opt/brave\n\
                 5000-6000 rw-s 00000000 00:01 12 /dev/shm/x (deleted)\n\
                 6000-7000 ---p 00000000 00:00 0 \n\
                 7000-8000 rw-p 00000000 00:00 0 [heap]\n\
                 8000-9000 rw-p 00000000 00:00 0 [anon:v8]\n\
                 9000-a000 rw-p 00000000 00:00 0 [stack]\n\
                 nonsense\n";
        assert_eq!(own_memory(m), [(0x1000, 0x3000), (0x7000, 0x8000), (0x8000, 0x9000)]);
    }

    #[test]
    fn small_steps() {
        let s = steps(&[(0, 3 * STEP / 2), (4 * STEP, 5 * STEP)]);
        assert!(s.iter().all(|p| p.iter().map(|(a, b)| b - a).sum::<usize>() <= STEP && p.len() <= 1024));
        assert_eq!(s.iter().flatten().map(|(a, b)| b - a).sum::<usize>(), 5 * STEP / 2);
        assert_eq!(steps(&(0..3000).map(|i| (i * 8192, i * 8192 + 4096)).collect::<Vec<_>>()).iter().map(Vec::len).collect::<Vec<_>>(), [1024, 1024, 952]);
        assert!(steps(&[]).is_empty());
    }

    fn is(left: &[Id], ready: &[Id]) -> Found {
        Found { left: left.into(), ready: ready.into() }
    }

    #[test]
    fn compressed_once_until_seen_again() {
        let (mut t, a, tab) = (Tabs::default(), Instant::now(), (7, 1));
        let one = HashMap::from([(tab, 5)]);
        assert!(t.due(a));
        assert_eq!((t.look(a, &one, MIN, true), t.wake), (is(&[], &[]), Some(a + MIN)));
        assert!(!t.due(a + PAUSE / 2) && t.due(a + PAUSE) && t.due(a + MIN));
        assert_eq!((t.look(a + MIN, &one, MIN, true), t.wake), (is(&[], &[tab]), None));
        // Done: no timer is left and nothing happens again, however long it waits.
        assert_eq!((t.look(a + 9 * MIN, &one, MIN, true), t.wake), (is(&[], &[]), None));
        // In front, then in the background again: from zero.
        assert_eq!(t.look(a + 10 * MIN, &HashMap::new(), MIN, true), is(&[tab], &[]));
        assert_eq!(t.look(a + 11 * MIN, &one, MIN, true), is(&[], &[]));
        assert_eq!(t.look(a + 12 * MIN, &one, MIN, true), is(&[], &[tab]));
        // The same number with another start time is another process.
        assert_eq!(t.look(a + 13 * MIN, &HashMap::from([((7, 2), 5)]), MIN, true), is(&[tab], &[]));
    }

    #[test]
    fn a_tab_right_after_a_look_is_not_missed() {
        let (mut t, a, tab) = (Tabs::default(), Instant::now(), (7, 1));
        t.look(a, &HashMap::new(), MIN, true);
        assert_eq!(t.wake, None);
        // A new tab three seconds later.
        assert!(!t.due(a + Duration::from_secs(3)));
        t.later();
        assert_eq!(t.wake, Some(a + PAUSE));
        t.look(a + PAUSE, &HashMap::from([(tab, 5)]), MIN, true);
        assert_eq!(t.wake, Some(a + PAUSE + MIN));
        assert_eq!((t.look(a + PAUSE + MIN, &HashMap::from([(tab, 5)]), MIN, true), t.wake), (is(&[], &[tab]), None));
        // With free memory nothing is planned.
        t.look(a + 5 * MIN, &HashMap::from([(tab, 5)]), MIN, false);
        t.later();
        assert_eq!(t.wake, None);
    }

    #[test]
    fn a_call_is_seen_in_the_threads() {
        // As a real Brave shows them.
        assert!(["WebRTC_Signalin\n", "WebRTC_W_and_N\n", "AudioOutputDevi\n", "AudioInputDevic\n"].iter().all(|t| in_use(t)));
        assert!(!["ThreadPoolAudio\n", "Media\n", "Compositor\n", "brave\n"].iter().any(|t| in_use(t)));
        let (tell, wait) = std::sync::mpsc::channel::<()>();
        let (ready, started) = std::sync::mpsc::channel();
        let run = move || {
            ready.send(()).unwrap();
            let _ = wait.recv();
        };
        let t = std::thread::Builder::new().name("WebRTC_Signalin".into()).spawn(run).unwrap();
        started.recv().unwrap();
        assert!(has_call_or_sound(std::process::id()));
        drop(tell);
        t.join().unwrap();
    }

    #[test]
    fn a_page_at_work_is_left_alone() {
        let (mut t, a, tab) = (Tabs::default(), Instant::now(), (7, 1));
        // A video without sound: 5 % of a core, for as long as it plays.
        t.look(a, &HashMap::from([(tab, 0)]), MIN, true);
        for i in 1..20 {
            assert_eq!(t.look(a + i * MIN, &HashMap::from([(tab, 300 * i as u64)]), MIN, true), is(&[], &[]), "minute {i}");
            assert_eq!(t.wake, Some(a + (i + 1) * MIN));
        }
        // It ended: compressed after one quiet minute.
        assert_eq!(t.look(a + 20 * MIN, &HashMap::from([(tab, 5710)]), MIN, true), is(&[], &[tab]));
    }

    #[test]
    fn waits_while_memory_is_free() {
        let (mut t, a, tab) = (Tabs::default(), Instant::now(), (7, 1));
        let one = HashMap::from([(tab, 5)]);
        t.look(a, &one, MIN, false);
        // No timer while memory is free: at rest nothing may wake the processor.
        assert_eq!((t.look(a + 2 * MIN, &one, MIN, false), t.wake), (is(&[], &[]), None));
        assert!(!t.due(a + 2 * MIN + PAUSE / 2));
        assert_eq!(t.look(a + 3 * MIN, &one, MIN, true), is(&[], &[tab]));
    }

    /// The page in front, in view or heard has the normal priority or a higher one.
    #[test]
    fn only_lowered_pages_count() {
        for (nice, counts) in [(-8, false), (0, false), (5, true)] {
            assert_eq!(nice_and_start(&stat(7, nice, 1)).unwrap().0 > 0, counts);
        }
        assert_eq!(used(&stat(7, 5, 1)), Some(9 + 10));
        // This test runs at some priority, but it is no page of a browser.
        assert!(background([PathBuf::from("/nowhere")].iter()).is_empty());
    }

    /// Raising one's own value needs no permission, so the test process stands in for a page.
    #[test]
    fn background_pages_go_first() {
        let me = std::process::id();
        let (f, start) = (format!("/proc/{me}/oom_score_adj"), nice_and_start(&read(format!("/proc/{me}/stat"))).unwrap().1);
        std::fs::write(&f, PAGE).unwrap();
        expendable((me, start + 1), true);
        assert_eq!(read(f.clone()).trim(), PAGE, "a reused number was changed");
        expendable((me, start), true);
        assert_eq!(read(f.clone()).trim(), BACKGROUND_PAGE);
        std::fs::write(&f, "700").unwrap();
        expendable((me, start), true);
        expendable((me, start), false);
        assert_eq!(read(f).trim(), "700", "a value of somebody else was changed");
    }

    #[test]
    fn graphics_memory() {
        let f = |id: &str, m: &str| format!("pos:\t0\ndrm-driver:\tmsm\ndrm-client-id:\t{id}\ndrm-resident-memory:\t{m}\n");
        assert_eq!(graphics(&[f("3", "2 MiB"), f("3", "2 MiB"), f("4", "512 KiB"), "pos:\t0\n".into()]), (2 << 20) + (512 << 10));
        assert_eq!(graphics(&["drm-driver:\ti915\ndrm-client-id:\t1\ndrm-resident-memory:\t9 MiB\n".into()]), 0);
    }

    /// The real call, on this process. Needs swap; without it the kernel keeps the memory and only the content is checked.
    #[test]
    fn content_survives() {
        let mut v = vec![0u8; 32 << 20];
        v.iter_mut().enumerate().step_by(64).for_each(|(i, b)| *b = (i / 64 % 251) as u8);
        let (a, b) = ((v.as_ptr() as usize).next_multiple_of(4096), (v.as_ptr() as usize + v.len()) & !4095);
        let me = std::process::id();
        let id = (me, nice_and_start(&read(format!("/proc/{me}/stat"))).unwrap().1);
        assert!(open((me, id.1 + 1)).is_none(), "another process with this number was taken for the same one");
        let fd = open(id).unwrap();
        for s in steps(&[(a, b)]) {
            if !page_out(&fd, &s) {
                // A container without CAP_SYS_PTRACE filters the call. Then there is nothing to test here.
                println!("not allowed: {}", std::io::Error::last_os_error());
                return;
            }
        }
        let swapped = read("/proc/self/status".into()).lines().find_map(|l| l.strip_prefix("VmSwap:")?.split_whitespace().next()?.parse::<u64>().ok());
        println!("in swap afterwards: {swapped:?} kB");
        assert!(v.iter().enumerate().step_by(64).all(|(i, b)| *b == (i / 64 % 251) as u8));
    }
}
