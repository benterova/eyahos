//! A call in progress: what is set for it, and how everything goes back.
//!
//! Who is in a call comes from two places. A program can say so itself: it opens the control socket, sends the line `call` and keeps
//! the connection. The kernel closes it when the program ends in any way, so a crash ends the call here too. And a program that
//! records and plays at the same time is taken for one in a call, which covers browsers and other messengers.
//!
//! Every value that is changed outside the application itself is written down first, in memory and in a file, together with what
//! was there. `end` puts it back, and `foregroundd --reset` does so after a crash of this service.
use crate::{apps, audio::Stream};
use std::{
    collections::HashSet,
    fs,
    os::{fd::{AsRawFd, RawFd}, unix::{net::UnixStream, process::CommandExt}},
    path::Path,
    process::{Child, Command, Stdio},
};

const NOTE: &str = "/run/foregroundd/call";

/// A value that was changed: the file, what was in it, what is in it now. A thread's niceness is written as `nice:<thread>`, and
/// `omit:<group>` is the mark that keeps systemd-oomd away from a group.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Change {
    place: String,
    old: String,
    new: String,
}

const OMIT: &std::ffi::CStr = c"user.oomd_omit";

fn read(place: &str) -> Option<String> {
    if let Some(group) = place.strip_prefix("omit:") {
        let (path, mut b) = (std::ffi::CString::new(group).ok()?, [0u8; 8]);
        // SAFETY: both names end in a zero and the buffer has the length given.
        let n = unsafe { libc::getxattr(path.as_ptr(), OMIT.as_ptr(), b.as_mut_ptr().cast(), b.len()) };
        // Without the mark it is empty.
        return Path::new(group).exists().then(|| String::from_utf8_lossy(&b[..n.max(0) as usize]).into_owned());
    }
    match place.strip_prefix("nice:") {
        Some(tid) => {
            // The system call gives 20 minus the niceness, so an error is the only negative answer.
            let n = unsafe { libc::syscall(libc::SYS_getpriority, libc::PRIO_PROCESS, tid.parse::<u32>().ok()?) };
            (n > 0).then(|| (20 - n).to_string())
        }
        None => Some(fs::read_to_string(place).ok()?.trim().to_string()),
    }
}

fn write(place: &str, value: &str) -> bool {
    if let Some(group) = place.strip_prefix("omit:") {
        let Ok(path) = std::ffi::CString::new(group) else { return false };
        // SAFETY: as in `read`.
        return unsafe {
            match value {
                "" => libc::removexattr(path.as_ptr(), OMIT.as_ptr()) == 0,
                v => libc::setxattr(path.as_ptr(), OMIT.as_ptr(), v.as_ptr().cast(), v.len(), 0) == 0,
            }
        };
    }
    match place.strip_prefix("nice:") {
        Some(tid) => match (tid.parse::<u32>(), value.parse::<i32>()) {
            (Ok(t), Ok(n)) => unsafe { libc::setpriority(libc::PRIO_PROCESS, t, n) == 0 },
            _ => false,
        },
        None => fs::write(place, value).is_ok(),
    }
}

/// Puts the old values back, the last change first. A value that somebody else changed in the meantime is left alone.
fn restore(changes: &[Change]) {
    for c in changes.iter().rev() {
        if read(&c.place).is_some_and(|now| now == c.new) {
            write(&c.place, &c.old);
        }
    }
}

fn to_text(changes: &[Change]) -> String {
    changes.iter().map(|c| format!("{}\t{}\t{}\n", c.place, c.old, c.new)).collect()
}

fn from_text(s: &str) -> Vec<Change> {
    s.lines()
        .filter_map(|l| {
            let mut w = l.split('\t').map(str::to_string);
            Some(Change { place: w.next()?, old: w.next()?, new: w.next()? })
        })
        .collect()
}

/// After a crash of this service in the middle of a call.
pub fn reset() {
    reset_from(Path::new(NOTE))
}

fn reset_from(note: &Path) {
    if let Ok(s) = fs::read_to_string(note) {
        restore(&from_text(&s));
        let _ = fs::remove_file(note);
    }
}

/// A program that said it is in a call, for as long as its connection stays open.
pub struct Caller {
    pub pid: u32,
    line: UnixStream,
}

impl Caller {
    pub fn new(pid: u32, line: UnixStream) -> Self {
        let _ = line.set_nonblocking(true);
        Caller { pid, line }
    }
    pub fn fd(&self) -> RawFd {
        self.line.as_raw_fd()
    }
    /// Whether it is still there. Anything it sends is thrown away.
    pub fn alive(&self) -> bool {
        let mut b = [0u8; 64];
        loop {
            match std::io::Read::read(&mut &self.line, &mut b) {
                Ok(0) => return false,
                Ok(_) => {}
                Err(e) => return e.kind() == std::io::ErrorKind::WouldBlock,
            }
        }
    }
}

/// The groups of applications in a call.
pub fn in_call<'a>(groups: &[apps::Group], callers: impl Iterator<Item = u32>, streams: impl Iterator<Item = &'a Stream>) -> HashSet<usize> {
    let mut out: HashSet<usize> = callers.filter_map(|p| groups.iter().position(|g| g.pids.contains(&p))).collect();
    let (mut records, mut plays) = (HashSet::new(), HashSet::new());
    for s in streams {
        // Two copies of a program look the same. Then it is not known which one it is, and nobody is moved ahead by a guess.
        if let [one] = apps::find_stream(groups, s)[..] {
            if s.capture { records.insert(one) } else { plays.insert(one) };
        }
    }
    out.extend(records.intersection(&plays));
    out
}

/// By how much the user's programs count for more than usual, against services such as an update.
pub const RAISE: u64 = 5;

#[derive(Default)]
pub struct Call {
    changes: Vec<Change>,
    /// Holds logind's lock against sleep for as long as it runs.
    awake: Option<Child>,
    pub on: bool,
}

impl Call {
    fn set(&mut self, place: String, new: &str) {
        let Some(old) = read(&place) else { return };
        if old == new || self.changes.iter().any(|c| c.place == place) {
            return;
        }
        // Noted before it is done, so that a crash in between loses nothing.
        self.changes.push(Change { place: place.clone(), old, new: new.to_string() });
        let _ = fs::write(NOTE, to_text(&self.changes));
        write(&place, new);
        // The kernel may show a value in its own way, for example "max" or "30.00".
        if let (Some(now), Some(c)) = (read(&place), self.changes.last_mut()) {
            c.new = now;
            let _ = fs::write(NOTE, to_text(&self.changes));
        }
    }

    /// Everything around the application in a call. Can be repeated: it only adds what is new.
    pub fn begin(&mut self, uid: u32, pids: &[u32], groups: &[&Path]) {
        self.on = true;
        // Shares only count between neighbours, so each level on the way down to the application has to be raised. Neighbours with
        // the kernel's 100: services such as an update next to user.slice, other logins next to this one. The desktop itself is
        // raised by the same factor (`shell_share` in main.rs), so that a finger is still answered.
        let app = apps::app_slice(uid);
        for (dir, weight) in app.ancestors().zip(["400", "500", "500", "500"]) {
            self.set(dir.join("cpu.weight").display().to_string(), weight);
            // A floor only counts up to the floor of every group above it.
            self.set(dir.join("cpu.uclamp.min").display().to_string(), "max");
        }
        let sound = ["pipewire", "pipewire-pulse", "wireplumber", "filter-chain"].map(|n| apps::session_slice(uid).join(format!("{n}.service/cgroup.procs")));
        let sound = sound.iter().flat_map(|f| fs::read_to_string(f).unwrap_or_default().lines().filter_map(|l| l.parse().ok()).collect::<Vec<u32>>());
        for p in pids.iter().copied().chain(sound.collect::<Vec<_>>()) {
            self.set(format!("/proc/{p}/oom_score_adj"), "-500");
        }
        for g in groups {
            self.set(format!("omit:{}", g.display()), "1");
        }
        // The kernel's thread that takes packets from the radio. It competes with whole groups at an ordinary share.
        for t in network_threads() {
            self.set(format!("nice:{t}"), "-15");
        }
        if self.awake.is_none() {
            self.awake = Command::new("/usr/bin/systemd-inhibit")
                .args(["--what=sleep", "--mode=block", "--who=foregroundd", "--why=A call is in progress", "sleep", "infinity"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .process_group(0)
                .spawn()
                .ok();
        }
    }

    /// Sets the shares again that somebody else has changed, and says whether there were any. systemd writes its own values over
    /// them each time it reads its files again, which every installed update makes it do.
    pub fn hold(&self) -> bool {
        let lost: Vec<_> = self.changes.iter().filter(|c| c.place.contains("/cpu.") && read(&c.place).is_some_and(|v| v != c.new)).collect();
        for c in &lost {
            write(&c.place, &c.new);
        }
        !lost.is_empty()
    }

    pub fn end(&mut self) {
        if let Some(mut c) = self.awake.take() {
            // The helper and what it runs, which are a group of their own. Not a polite signal: this service blocks those, and
            // its children inherit that. The lock goes away with the helper.
            // SAFETY: the child was not waited for, so the number still belongs to it.
            unsafe { libc::kill(-(c.id() as i32), libc::SIGKILL) };
            let _ = c.wait();
        }
        restore(&std::mem::take(&mut self.changes));
        let _ = fs::remove_file(NOTE);
        self.on = false;
    }
}

fn network_threads() -> Vec<u32> {
    let all = fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok());
    // Kernel threads are children of number 2 and have no program behind them.
    all.filter(|p| fs::read_to_string(format!("/proc/{p}/comm")).is_ok_and(|c| c.starts_with("napi/")) && fs::read_link(format!("/proc/{p}/exe")).is_err()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::Group;
    use std::path::PathBuf;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("foregroundd-call-{name}-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn who_is_in_a_call() {
        let groups = [Group::for_test("/a/zapfast", 10), Group::for_test("/a/brave", 20), Group::for_test("/a/recorder", 30)];
        let s = |pid, capture| Stream { pids: vec![pid], capture, ..Default::default() };
        let of = |callers: &[u32], streams: &[Stream]| {
            let mut v: Vec<_> = in_call(&groups, callers.iter().copied(), streams.iter()).into_iter().collect();
            v.sort();
            v
        };
        assert_eq!(of(&[10], &[]), [0], "it said so, also while it only rings");
        assert_eq!(of(&[], &[s(20, true), s(20, false)]), [1]);
        assert!(of(&[], &[s(30, true), s(20, false)]).is_empty(), "one records, another one plays music");
        assert!(of(&[], &[s(99, true), s(99, false)]).is_empty(), "nobody known");
        assert_eq!(of(&[10, 77], &[s(20, true), s(20, false)]), [0, 1]);
    }

    #[test]
    fn values_come_back_after_a_crash() {
        let d = dir("crash");
        let (a, b, gone) = (d.join("a"), d.join("b"), d.join("gone"));
        fs::write(&a, "500\n").unwrap();
        fs::write(&b, "7\n").unwrap();
        let c = |p: &Path, old: &str, new: &str| Change { place: p.display().to_string(), old: old.into(), new: new.into() };
        let changes = [c(&a, "100", "500"), c(&b, "100", "500"), c(&gone, "1", "2")];
        assert_eq!(from_text(&to_text(&changes)), changes);
        let note = d.join("note");
        fs::write(&note, to_text(&changes)).unwrap();
        reset_from(&note);
        assert_eq!(fs::read_to_string(&a).unwrap(), "100");
        assert_eq!(fs::read_to_string(&b).unwrap(), "7\n", "somebody else changed it since");
        assert!(!gone.exists() && !note.exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_caller_is_gone_when_its_connection_closes() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let c = Caller::new(1, ours);
        assert!(c.alive());
        std::io::Write::write_all(&mut &theirs, b"anything").unwrap();
        assert!(c.alive());
        drop(theirs);
        assert!(!c.alive());
    }

    #[test]
    fn niceness_is_read_as_people_write_it() {
        let me = format!("nice:{}", unsafe { libc::syscall(libc::SYS_gettid) });
        let old: i32 = read(&me).unwrap().parse().unwrap();
        assert!(write(&me, &(old + 1).min(19).to_string()));
        assert_eq!(read(&me).unwrap(), (old + 1).min(19).to_string());
    }
}
