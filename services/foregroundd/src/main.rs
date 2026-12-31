//! foregroundd: gives the application in front priority, the way Android's top-app and background groups do.
//!
//! It waits for events and does nothing in between: window changes from the compositor, the finger touching or leaving the
//! screen, new application groups, sound streams starting or stopping, and the desktop drawing. While something moves on
//! the screen, `engine` counts the pictures and gives as much speed as they need. Priorities are written to the
//! control groups that systemd makes for each application. `foregroundd --reset` puts the kernel's defaults back.
mod apps;
mod audio;
mod call;
mod cg;
mod config;
mod control;
mod ctl;
mod engine;
mod hide;
mod memory;
mod screen;
mod sense;
mod store;
mod sys;
mod wl;

use apps::Group;
use config::Config;
use std::{
    collections::{HashMap, HashSet},
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    /// In a call, wherever its window is.
    Call,
    /// The window in front.
    Top,
    /// Seen or heard, but not in front.
    Perceptible,
    /// No window in sight and silent.
    Hidden,
}

struct Applied {
    class: Class,
    hidden: hide::Clock,
}

struct Daemon {
    cfg: Config,
    engine: engine::Engine,
    groups: Vec<Group>,
    applied: HashMap<PathBuf, Applied>,
    known: HashSet<PathBuf>,
    sounding: Vec<audio::Stream>,
    /// Streams that ended a moment ago: a call can be silent for some seconds.
    faded: Vec<audio::Stream>,
    faded_until: Option<Instant>,
    /// Applications that had a window. Only they can become hidden.
    seen: HashSet<PathBuf>,
    /// Applications that were started and have no window yet, with the time to stop waiting for one.
    starting: HashMap<PathBuf, Instant>,
    stale: bool,
    verbose: bool,
    tabs: memory::Tabs,
    /// Programs that said they are in a call.
    callers: Vec<call::Caller>,
    call: call::Call,
}

impl Daemon {
    /// Groups are scanned again only when a window or an application group came or went.
    fn rescan(&mut self) {
        self.groups = apps::scan(self.cfg.uid);
        let shell = apps::shell_group(self.cfg.uid);
        if let Some(s) = &shell {
            cg::write(s, "cpu.weight", self.shell_share());
            cg::write(s, "memory.low", self.cfg.shell_memory_low << 20);
            cg::write(s, "cpu.uclamp.min", self.engine.help.shell.max(self.cfg.base_shell));
        }
        self.engine.shell = shell;
        let helpers = apps::shell_helpers(self.cfg.uid);
        for p in &helpers {
            // session.slice also holds services that have nothing to do with the screen, so it gets less.
            cg::write(p, "cpu.weight", if p.ends_with("session.slice") { self.cfg.shell_weight.min(400) } else { self.cfg.shell_weight });
            cg::write(p, "cpu.uclamp.min", self.engine.help.helpers);
        }
        self.engine.helpers = helpers;
        let paths: HashSet<_> = self.groups.iter().flat_map(|g| g.paths.iter().cloned()).collect();
        self.applied.retain(|p, _| paths.contains(p));
        self.starting.retain(|p, _| paths.contains(p));
        self.seen.retain(|p| paths.contains(p));
    }

    fn classify(&mut self, windows: &[wl::Window]) {
        let mut wanted: Vec<(PathBuf, Class)> = vec![];
        let mut claimed: HashSet<usize> = HashSet::new();
        for w in windows {
            let class = if w.activated { Class::Top } else if w.visible(windows) { Class::Perceptible } else { Class::Hidden };
            let found = apps::find(&self.groups, &w.app_id);
            if self.verbose && found.is_empty() {
                println!("no group for the window {}", w.app_id)
            }
            for i in found {
                claimed.insert(i);
                wanted.extend(self.groups[i].paths.iter().map(|p| (p.clone(), class)));
            }
        }
        let mut sound: HashSet<usize> = HashSet::new();
        for s in self.sounding.iter().chain(&self.faded) {
            let found = apps::find_stream(&self.groups, s);
            if self.verbose {
                println!("sound {s:?} {:?}", found.iter().flat_map(|i| self.groups[*i].paths.first()).collect::<Vec<_>>())
            }
            // Sound from an unknown program: nobody is slowed down until it ends.
            if found.is_empty() { sound.extend(0..self.groups.len()) } else { sound.extend(found) }
        }
        for (i, g) in self.groups.iter().enumerate() {
            for p in &g.paths {
                if claimed.contains(&i) {
                    self.starting.remove(p);
                    self.seen.insert(p.clone());
                } else if g.paths.iter().any(|q| self.starting.contains_key(q)) {
                    wanted.push((p.clone(), Class::Top));
                } else if self.applied.contains_key(p) {
                    // Had a window before, for example a messenger that lives in the tray now. A program whose window was
                    // never found stays normal, because it could be the one in front.
                    wanted.push((p.clone(), if self.seen.contains(p) { Class::Hidden } else { Class::Perceptible }));
                }
            }
            if sound.contains(&i) {
                wanted.extend(g.paths.iter().filter(|p| self.seen.contains(*p)).map(|p| (p.clone(), Class::Perceptible)));
            }
        }
        let calls = if self.cfg.call { call::in_call(&self.groups, self.callers.iter().map(|c| c.pid), self.sounding.iter()) } else { HashSet::new() };
        for i in &calls {
            wanted.extend(self.groups[*i].paths.iter().map(|p| (p.clone(), Class::Call)));
        }
        let front = windows.iter().find(|w| w.activated);
        self.engine.front = front.map_or("desktop".to_string(), |w| store::clean(&w.app_id));
        self.engine.front_sound = !(self.sounding.is_empty() && self.faded.is_empty()) && front.is_some_and(|w| apps::find(&self.groups, &w.app_id).iter().any(|i| sound.contains(i)));
        self.engine.context();
        // One application can have several windows: the most important one counts.
        let mut best: HashMap<PathBuf, Class> = HashMap::new();
        for (p, c) in wanted {
            let e = best.entry(p).or_insert(c);
            if (c as u8) < (*e as u8) {
                *e = c
            }
        }
        for (p, c) in best {
            if self.applied.get(&p).is_none_or(|a| a.class != c) {
                self.apply(&p, c);
                let a = self.applied.entry(p).or_insert(Applied { class: c, hidden: Default::default() });
                a.class = c;
                a.hidden.change(c, Instant::now());
            }
        }
        self.surround(&calls);
    }

    /// The desktop stands next to the user's applications as a whole. Those are raised in a call, so it is raised with them: a finger
    /// is answered as fast as without a call, and what a call moves back is the rest.
    fn shell_share(&self) -> u64 {
        if self.call.on { (self.cfg.shell_weight * call::RAISE).min(10000) } else { self.cfg.shell_weight }
    }

    /// What has to change around the applications in a call, or back when there is none any more.
    fn surround(&mut self, calls: &HashSet<usize>) {
        let was = self.call.on;
        if calls.is_empty() {
            if was {
                self.call.end()
            }
        } else {
            let pids: Vec<u32> = calls.iter().flat_map(|i| self.groups[*i].pids.iter().copied()).collect();
            let paths: Vec<&Path> = calls.iter().flat_map(|i| self.groups[*i].paths.iter().map(|p| p.as_path())).collect();
            self.call.begin(self.cfg.uid, &pids, &paths)
        }
        if was != self.call.on && let Some(s) = &self.engine.shell {
            cg::write(s, "cpu.weight", self.shell_share());
        }
        if self.verbose && was != self.call.on {
            println!("call {}", if self.call.on { "begins" } else { "ends" })
        }
        self.engine.calls = calls.iter().filter_map(|i| Some(self.groups[*i].paths.first()?.file_name()?.to_string_lossy().split('@').next()?.to_string())).collect();
        self.engine.call_wake = self.call.on && self.cfg.call_wake;
        self.apply_help();
    }

    fn apply(&self, p: &Path, c: Class) {
        let k = &self.cfg;
        if self.verbose {
            println!("{c:?} {}", p.file_name().unwrap_or_default().to_string_lossy())
        }
        let (weight, low, max) = match c {
            Class::Call => (k.call_weight, k.call_memory_low, "max".to_string()),
            Class::Top => (k.top_weight, k.top_memory_low, "max".to_string()),
            Class::Perceptible => (100, 0, "max".to_string()),
            Class::Hidden => (k.hidden_weight, 0, k.hidden_clamp.to_string()),
        };
        if c != Class::Hidden {
            cg::write(p, "cgroup.freeze", 0)
        }
        cg::write(p, "cpu.weight", weight);
        cg::write(p, "memory.low", low << 20);
        cg::write(p, "cpu.uclamp.max", max);
        cg::write(p, "cpu.uclamp.min", self.floor(c));
        cg::oom_hint(p, matches!(c, Class::Call | Class::Top));
    }

    /// The lowest speed for an application, in percent.
    fn floor(&self, c: Class) -> u64 {
        match c {
            Class::Call => self.cfg.call_clamp.max(self.engine.help.top),
            Class::Top => self.engine.help.top,
            _ => 0,
        }
    }

    /// Puts what the engine wants into force.
    fn apply_help(&mut self) {
        if self.engine.apply() {
            for (p, a) in self.applied.iter().filter(|(_, a)| matches!(a.class, Class::Call | Class::Top)) {
                cg::write(p, "cpu.uclamp.min", self.floor(a.class))
            }
        }
    }

    /// Finds applications that have just been started and gives them priority before their window is there.
    fn find_started(&mut self) {
        let now: HashSet<PathBuf> = apps::leaves(self.cfg.uid).into_iter().collect();
        let is_new = |p: &&PathBuf| !self.known.contains(*p) && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("app-") || n.to_string_lossy().starts_with("run-"));
        let fresh: Vec<PathBuf> = now.iter().filter(is_new).cloned().collect();
        for leaf in &fresh {
            self.starting.insert(leaf.clone(), Instant::now() + Duration::from_secs(20));
        }
        let new: Vec<PathBuf> = fresh.iter().flat_map(|l| apps::with_slice(l)).collect();
        self.known = now;
        if new.is_empty() {
            return;
        }
        cg::enable_cpu(self.cfg.uid);
        self.engine.boost(self.cfg.boost_start_ms, true);
        self.apply_help();
        for p in new {
            self.apply(&p, Class::Top);
            self.applied.insert(p, Applied { class: Class::Top, hidden: Default::default() });
        }
    }

    /// Looks after browser tabs in the background: they are the first to go when nothing else helps, and after a while their
    /// memory is compressed. Returns when the next tab is due.
    fn tabs(&mut self, now: Instant) -> Option<Instant> {
        // Not while the finger is on the screen; the end of the boost comes back here.
        if self.cfg.tabs_after == 0 || self.engine.boosted() {
            return None;
        }
        if !self.tabs.due(now) {
            self.tabs.later();
            return self.tabs.wake;
        }
        let calls = calling(&self.groups, self.sounding.iter().chain(&self.faded));
        let found = memory::background(self.applied.keys().filter(|p| p.extension().is_some_and(|e| e != "slice") && !calls.contains(*p)));
        let short = sys::mem_available_mb() < self.cfg.reclaim_below;
        let t = self.tabs.look(now, &found, Duration::from_secs(self.cfg.tabs_after), short);
        t.ready.iter().for_each(|id| memory::expendable(*id, true));
        t.left.iter().for_each(|id| memory::expendable(*id, false));
        if self.verbose && !t.ready.is_empty() {
            println!("compress tabs {:?}", t.ready)
        }
        memory::compress(t.ready);
        self.tabs.wake
    }

    /// Does what is due and returns the time until the next thing to do, if there is any.
    fn timers(&mut self) -> Option<Duration> {
        let now = Instant::now();
        let mut next: Vec<Instant> = vec![];
        next.extend(self.engine.timers(now));
        self.apply_help();
        if let Some(t) = self.faded_until {
            if t <= now {
                self.faded_until = None;
                self.faded.clear();
                self.stale = true;
            } else {
                next.push(t)
            }
        }
        let n = self.starting.len();
        self.starting.retain(|_, t| *t > now);
        self.stale |= n != self.starting.len();
        next.extend(self.starting.values());
        // Not while the finger is on the screen; the end of the boost comes back here.
        if !self.engine.boosted() && (self.cfg.reclaim_after > 0 || !self.cfg.freeze.is_empty()) {
            let free = sys::mem_available_mb();
            let low = self.cfg.reclaim_after > 0 && free < self.cfg.reclaim_below;
            let urgent = free < self.cfg.reclaim_below / 2;
            let after = Duration::from_secs(self.cfg.reclaim_after.max(10));
            for (p, a) in self.applied.iter_mut().filter(|(_, a)| a.class == Class::Hidden) {
                let Some(due) = a.hidden.due(after, urgent) else { continue };
                if due > now {
                    // Nobody is woken for the second time; the next touch comes by here.
                    next.extend(a.hidden.first().then_some(due));
                    continue;
                }
                if self.cfg.freeze.iter().any(|f| p.to_string_lossy().contains(f.as_str())) {
                    cg::write(p, "cgroup.freeze", 1)
                }
                // With enough free memory this is asked again at the next event.
                if low && p.extension().is_some_and(|e| e != "slice") {
                    a.hidden.done(now);
                    if self.verbose {
                        println!("reclaim {}", p.display())
                    }
                    cg::reclaim(p, self.cfg.reclaim_percent, self.cfg.reclaim_graphics)
                }
            }
        }
        next.extend(self.tabs(now));
        if self.call.on {
            if self.call.hold() {
                if let Some(s) = &self.engine.shell {
                    cg::write(s, "cpu.weight", self.shell_share());
                }
                for (p, _) in self.applied.iter().filter(|(_, a)| a.class == Class::Call) {
                    self.apply(p, Class::Call);
                }
            }
            next.push(now + Duration::from_secs(3));
        }
        if self.stale {
            return Some(Duration::ZERO);
        }
        next.into_iter().min().map(|n| n.saturating_duration_since(now))
    }
}

/// The groups of applications that record sound, for example in a call. Which of a browser's pages does it is not known here,
/// so all of them are left alone. An unknown program: every application is left alone until it ends.
fn calling<'a>(groups: &[Group], streams: impl Iterator<Item = &'a audio::Stream>) -> HashSet<PathBuf> {
    let mut out = HashSet::new();
    for s in streams.filter(|s| s.capture) {
        let found = apps::find_stream(groups, s);
        let all = found.is_empty();
        out.extend(groups.iter().enumerate().filter(|(i, _)| all || found.contains(i)).flat_map(|(_, g)| g.paths.iter().cloned()));
    }
    out
}

fn main() {
    let cfg = Config::load();
    let arg = std::env::args().nth(1).unwrap_or_default();
    if arg == "--reset" {
        return cg::reset(cfg.uid);
    }
    if arg == "ctl" {
        return ctl::client(&std::env::args().skip(2).collect::<Vec<_>>());
    }
    let sig = sys::signals();
    cg::prepare(&cfg);
    let app_dir = apps::app_slice(cfg.uid);
    let mut touch = sys::Touch::open();
    let (tx, audio_rx) = std::sync::mpsc::channel();
    let audio_fd = audio::spawn(cfg.uid, tx);
    let ino = sys::Inotify::new();
    let runtime = PathBuf::from(format!("/run/user/{}", cfg.uid));
    let control = ctl::listen();
    let engine = engine::Engine::new(Config::load(), arg == "-v");
    let mut d = Daemon {
        cfg, engine, groups: vec![], applied: HashMap::new(), known: HashSet::new(), sounding: vec![], faded: vec![], faded_until: None, seen: HashSet::new(), starting: HashMap::new(), stale: true, verbose: arg == "-v", tabs: Default::default(), callers: vec![], call: Default::default(),
    };
    cg::enable_cpu(d.cfg.uid);
    d.known = apps::leaves(d.cfg.uid).into_iter().collect();
    let mut wl: Option<wl::Client> = None;
    let mut retry = Some(Instant::now());
    let mut tries = 0;
    loop {
        ino.watch(&app_dir);
        apps::slices(d.cfg.uid).iter().for_each(|s| ino.watch(s));
        ino.watch(&apps::session_slice(d.cfg.uid));
        ino.watch(&runtime);
        if retry.is_some_and(|r| r <= Instant::now()) {
            wl = wl::Client::connect(d.cfg.uid);
            d.stale = true;
            d.engine.desktop(wl.as_ref().map(|w| w.pid));
            if let Some(w) = &wl {
                d.engine.display = w.display.clone()
            }
            tries += 1;
            // Try for a while after the desktop ended, then wait until it makes a new socket.
            retry = (wl.is_none() && tries < 30).then(|| Instant::now() + Duration::from_secs(2));
        }
        if let Some(w) = &mut wl {
            if !w.dispatch() {
                // The desktop ended. Nothing is in front until it is back.
                wl = None;
                d.engine.desktop(None);
                tries = 0;
                retry = Some(Instant::now() + Duration::from_secs(1));
                continue;
            }
            d.engine.screen = w.mode().or(d.engine.screen);
            let (changed, list) = (w.take_changed(), w.take_list_changed());
            if changed || d.stale {
                if list || d.stale {
                    d.rescan()
                }
                d.stale = false;
                d.classify(w.windows());
            }
        } else {
            // No desktop, so no windows. A call goes on as it is, and still has to end.
            if d.stale && d.callers.is_empty() && d.sounding.is_empty() {
                d.surround(&HashSet::new())
            }
            d.stale = false;
        }
        let mut timeout = d.timers();
        if let Some(r) = retry {
            let r = r.saturating_duration_since(Instant::now());
            timeout = Some(timeout.map_or(r, |t| t.min(r)));
        }
        let mut fds = vec![sig.as_raw_fd(), ino.fd(), audio_fd.as_raw_fd(), touch.as_ref().map_or(-1, |t| t.fd()), wl.as_ref().map_or(-1, |w| w.fd()), control.as_ref().map_or(-1, |c| c.as_raw_fd())];
        let callers = fds.len();
        fds.extend(d.callers.iter().map(|c| c.fd()));
        let activity = fds.len();
        fds.extend(d.engine.activity.fds());
        let ready = sys::poll(&fds, timeout);
        if ready[0] {
            break;
        }
        if ready[1] {
            for name in ino.read() {
                if name.starts_with("app-") || name.starts_with("run-") {
                    d.stale = true;
                    // Watch a new slice before looking into it, so that nothing slips through in between.
                    apps::slices(d.cfg.uid).iter().for_each(|s| ino.watch(s));
                    d.find_started();
                } else if name.starts_with("cosmic-") {
                    d.stale = true;
                } else if name.starts_with("wayland-") && wl.is_none() {
                    tries = 0;
                    retry = Some(Instant::now() + Duration::from_millis(500));
                }
            }
        }
        if ready[2] {
            sys::drain(audio_fd.as_raw_fd());
            while let Ok(p) = audio_rx.try_recv() {
                let gone: Vec<_> = d.sounding.iter().filter(|s| !p.contains(s)).cloned().collect();
                if !gone.is_empty() {
                    d.faded.extend(gone);
                    d.faded_until = Some(Instant::now() + Duration::from_secs(15));
                }
                d.sounding = p
            }
            d.stale = true;
        }
        if ready[3] {
            match touch.as_mut().and_then(|t| t.read()) {
                Some(Some(down)) => {
                    d.engine.touching = down;
                    d.engine.boost(d.cfg.boost_touch_ms, false);
                }
                Some(None) => {}
                None => {
                    touch = None;
                    d.engine.touching = false;
                }
            }
        }
        // Before new ones come in, because the numbers in `ready` belong to the list as it was.
        if ready[callers..activity].iter().any(|r| *r) {
            d.callers.retain(|c| c.alive());
            d.stale = true;
        }
        if ready[5] && let Some((line, mut s, pid)) = control.as_ref().and_then(|c| ctl::accept(c, d.cfg.uid)) {
            if line == "call" && d.callers.len() < 16 {
                let _ = std::io::Write::write_all(&mut s, b"ok\n");
                d.callers.push(call::Caller::new(pid, s));
                d.stale = true;
            } else {
                let _ = std::io::Write::write_all(&mut s, d.engine.request(&line).as_bytes());
            }
        }
        if ready[activity..].iter().any(|r| *r) {
            d.engine.active()
        }
    }
    d.call.end();
    cg::reset(d.cfg.uid);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_protects_the_whole_browser() {
        let g = |path: &str, pid: u32| Group::for_test(path, pid);
        let groups = [g("/a/brave", 10), g("/a/electron", 20)];
        let s = |pid: u32, capture| audio::Stream { pids: vec![pid], capture, ..Default::default() };
        let paths = |v: &[&str]| v.iter().map(PathBuf::from).collect::<HashSet<_>>();
        assert_eq!(calling(&groups, [s(10, true)].iter()), paths(&["/a/brave"]));
        // Playing alone does not count: the browser itself keeps the priority of a page that is heard.
        assert_eq!(calling(&groups, [s(10, false)].iter()), paths(&[]));
        assert_eq!(calling(&groups, [s(99, true)].iter()), paths(&["/a/brave", "/a/electron"]));
    }
}
