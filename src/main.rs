//! foregroundd: gives the application in front priority, the way Android's top-app and background groups do.
//!
//! It waits for four things and does nothing in between: window changes from the compositor, the finger touching or
//! leaving the screen, new application groups, and sound streams starting or stopping. Priorities are written to the
//! control groups that systemd makes for each application. `foregroundd --reset` puts the kernel's defaults back.
mod apps;
mod audio;
mod cg;
mod config;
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
enum Class {
    /// The window in front.
    Top,
    /// Seen or heard, but not in front.
    Perceptible,
    /// No window in sight and silent.
    Hidden,
}

struct Applied {
    class: Class,
    since: Instant,
    reclaimed: bool,
}

struct Daemon {
    cfg: Config,
    groups: Vec<Group>,
    applied: HashMap<PathBuf, Applied>,
    /// The compositor with the panel, and the other parts of the desktop.
    shell: Option<PathBuf>,
    helpers: Vec<PathBuf>,
    known: HashSet<PathBuf>,
    sounding: Vec<audio::Stream>,
    /// Streams that ended a moment ago: a call can be silent for some seconds.
    faded: Vec<audio::Stream>,
    faded_until: Option<Instant>,
    /// Applications that had a window. Only they can become hidden.
    seen: HashSet<PathBuf>,
    touching: bool,
    boost_until: Option<Instant>,
    boosted: bool,
    /// Applications that were started and have no window yet, with the time to stop waiting for one.
    starting: HashMap<PathBuf, Instant>,
    stale: bool,
    qos: Option<std::fs::File>,
    verbose: bool,
}

impl Daemon {
    /// Groups are scanned again only when a window or an application group came or went.
    fn rescan(&mut self) {
        self.groups = apps::scan(self.cfg.uid);
        self.shell = apps::shell_group(self.cfg.uid);
        if let Some(s) = &self.shell {
            cg::write(s, "cpu.weight", self.cfg.shell_weight);
            cg::write(s, "memory.low", self.cfg.shell_memory_low << 20);
            cg::write(s, "cpu.uclamp.min", if self.boosted { self.cfg.boost_shell } else { self.cfg.base_shell });
        }
        self.helpers = apps::shell_helpers(self.cfg.uid);
        for p in &self.helpers {
            cg::write(p, "cpu.weight", self.cfg.shell_weight);
            cg::write(p, "cpu.uclamp.min", if self.boosted { self.cfg.boost_top } else { 0 });
        }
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
                self.applied.insert(p, Applied { class: c, since: Instant::now(), reclaimed: false });
            }
        }
    }

    fn apply(&self, p: &Path, c: Class) {
        let k = &self.cfg;
        if self.verbose {
            println!("{c:?} {}", p.file_name().unwrap_or_default().to_string_lossy())
        }
        let (weight, low, max) = match c {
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
        cg::write(p, "cpu.uclamp.min", if c == Class::Top && self.boosted { k.boost_top } else { 0 });
        cg::oom_hint(p, c == Class::Top);
    }

    fn set_boost(&mut self, on: bool) {
        if on == self.boosted {
            return;
        }
        self.boosted = on;
        if let Some(s) = &self.shell {
            cg::write(s, "cpu.uclamp.min", if on { self.cfg.boost_shell } else { self.cfg.base_shell })
        }
        let top = self.applied.iter().filter(|(_, a)| a.class == Class::Top).map(|(p, _)| p);
        for p in top.chain(&self.helpers) {
            cg::write(p, "cpu.uclamp.min", if on { self.cfg.boost_top } else { 0 })
        }
        if self.cfg.boost_gpu_mhz > 0 {
            cg::gpu_floor(on.then_some(self.cfg.boost_gpu_mhz))
        }
        self.qos = if on && self.cfg.boost_wake_latency > 0 { sys::latency_request(self.cfg.boost_wake_latency) } else { None };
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
        self.boost_for(self.cfg.boost_start_ms);
        for p in new {
            self.apply(&p, Class::Top);
            self.applied.insert(p, Applied { class: Class::Top, since: Instant::now(), reclaimed: false });
        }
    }

    fn boost_for(&mut self, ms: u64) {
        let t = Instant::now() + Duration::from_millis(ms);
        if self.boost_until.is_none_or(|b| b < t) {
            self.boost_until = Some(t)
        }
        self.set_boost(true);
    }

    /// Does what is due and returns the time until the next thing to do, if there is any.
    fn timers(&mut self) -> Option<Duration> {
        let now = Instant::now();
        let mut next: Vec<Instant> = vec![];
        if !self.touching && let Some(t) = self.boost_until {
            if t <= now {
                self.boost_until = None;
                self.set_boost(false);
            } else {
                next.push(t)
            }
        }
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
        if !self.boosted && (self.cfg.reclaim_after > 0 || !self.cfg.freeze.is_empty()) {
            let low = self.cfg.reclaim_after > 0 && sys::mem_available_mb() < self.cfg.reclaim_below;
            let after = Duration::from_secs(self.cfg.reclaim_after.max(10));
            for (p, a) in self.applied.iter_mut().filter(|(_, a)| a.class == Class::Hidden && !a.reclaimed) {
                if a.since + after > now {
                    next.push(a.since + after);
                    continue;
                }
                if self.cfg.freeze.iter().any(|f| p.to_string_lossy().contains(f.as_str())) {
                    cg::write(p, "cgroup.freeze", 1)
                }
                // With enough free memory this is asked again at the next event.
                if low && p.extension().is_some_and(|e| e != "slice") {
                    a.reclaimed = true;
                    if self.verbose {
                        println!("reclaim {}", p.display())
                    }
                    cg::reclaim(p, self.cfg.reclaim_percent)
                }
            }
        }
        if self.stale {
            return Some(Duration::ZERO);
        }
        next.into_iter().min().map(|n| n.saturating_duration_since(now))
    }
}

fn main() {
    let cfg = Config::load();
    let arg = std::env::args().nth(1).unwrap_or_default();
    if arg == "--reset" {
        return cg::reset(cfg.uid);
    }
    let sig = sys::signals();
    cg::prepare(&cfg);
    let app_dir = apps::app_slice(cfg.uid);
    let mut touch = sys::Touch::open();
    let (tx, audio_rx) = std::sync::mpsc::channel();
    let audio_fd = audio::spawn(cfg.uid, tx);
    let ino = sys::Inotify::new();
    let runtime = PathBuf::from(format!("/run/user/{}", cfg.uid));
    let mut d = Daemon {
        cfg, groups: vec![], applied: HashMap::new(), shell: None, helpers: vec![], known: HashSet::new(), sounding: vec![], faded: vec![], faded_until: None, seen: HashSet::new(), touching: false, boost_until: None,
        boosted: false, starting: HashMap::new(), stale: true, qos: None, verbose: arg == "-v",
    };
    cg::enable_cpu(d.cfg.uid);
    d.known = apps::leaves(d.cfg.uid).into_iter().collect();
    let mut wl: Option<wl::Client> = None;
    let mut retry = Some(Instant::now());
    let mut tries = 0;
    loop {
        ino.watch(&app_dir);
        apps::slices(d.cfg.uid).iter().for_each(|s| ino.watch(s));
        ino.watch(&runtime);
        if retry.is_some_and(|r| r <= Instant::now()) {
            wl = wl::Client::connect(d.cfg.uid);
            d.stale = true;
            tries += 1;
            // Try for a while after the desktop ended, then wait until it makes a new socket.
            retry = (wl.is_none() && tries < 30).then(|| Instant::now() + Duration::from_secs(2));
        }
        if let Some(w) = &mut wl {
            if !w.dispatch() {
                // The desktop ended. Nothing is in front until it is back.
                wl = None;
                tries = 0;
                retry = Some(Instant::now() + Duration::from_secs(1));
                continue;
            }
            let (changed, list) = (w.take_changed(), w.take_list_changed());
            if changed || d.stale {
                if list || d.stale {
                    d.rescan()
                }
                d.stale = false;
                d.classify(w.windows());
            }
        } else {
            d.stale = false;
        }
        let mut timeout = d.timers();
        if let Some(r) = retry {
            let r = r.saturating_duration_since(Instant::now());
            timeout = Some(timeout.map_or(r, |t| t.min(r)));
        }
        let fds = [sig.as_raw_fd(), ino.fd(), audio_fd.as_raw_fd(), touch.as_ref().map_or(-1, |t| t.fd()), wl.as_ref().map_or(-1, |w| w.fd())];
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
                    d.touching = down;
                    d.boost_for(d.cfg.boost_touch_ms);
                }
                Some(None) => {}
                None => touch = None,
            }
        }
    }
    cg::reset(d.cfg.uid);
}
