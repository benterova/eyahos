//! Ties what is observed to what is set: boosts for a finger or a start, and one control loop for each steady animation.
use crate::{
    cg,
    config::Config,
    control::{CPU, Caps, Flow, GPU, MIN_RATE, Seen, Step, heat},
    ctl::Mode,
    screen, sense,
    store::Store,
    sys,
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

/// Processor time of the compositor between two wake-ups, in ms. About 40 pictures.
const ACTIVITY_MS: u64 = 30;
/// Two wake-ups within this time mean that something is moving.
const BUSY: Duration = Duration::from_millis(1500);
/// How often the pictures are counted after the finger left the screen.
const GLIDE: Duration = Duration::from_millis(250);

/// What is in force at the moment. Percent, percent, MHz and yes or no.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Help {
    pub top: u64,
    pub shell: u64,
    /// The other parts of the desktop: only for a finger or a start.
    pub helpers: u64,
    pub gpu: u64,
    pub wake: bool,
}

struct Run {
    flow: Flow,
    app: String,
    sound: bool,
    kind: Option<&'static str>,
    tick: Instant,
    /// Start of the window that is being counted.
    since: Instant,
    from: u64,
    last: (Instant, u64),
    skip: bool,
    /// Seconds in a row with hardly any picture.
    low: u32,
    /// Sum and number of the graphics clocks seen in this window.
    mhz: (f64, u32),
    rate: f64,
    saved: Instant,
}

pub struct Engine {
    cfg: Config,
    pub mode: Mode,
    pub store: Store,
    pub activity: sense::Activity,
    pictures: Option<sense::Pictures>,
    warmth: sense::Warmth,
    battery: sense::Battery,
    battery_at: Option<Instant>,
    warm_at: Option<Instant>,
    degrees: f64,
    hot: u8,
    pub touching: bool,
    boost_until: Option<Instant>,
    /// A start is boosted to its end, a finger only for as long as something moves.
    fixed_until: Option<Instant>,
    glide: Option<(Instant, u64, u32)>,
    busy_at: Option<Instant>,
    run: Option<Run>,
    pub front: String,
    pub front_sound: bool,
    /// Applications in a call, for the status, and whether that alone keeps the cores from deep sleep.
    pub calls: Vec<String>,
    pub call_wake: bool,
    pub screen: Option<(i32, i32, f64)>,
    pub display: String,
    slowed: bool,
    pub help: Help,
    qos: Option<std::fs::File>,
    verbose: bool,
    pub shell: Option<PathBuf>,
    pub helpers: Vec<PathBuf>,
}

fn kind(sound: bool, rate: f64) -> &'static str {
    match (sound, rate) {
        (true, r) if r < 40.0 => "video-low",
        (true, r) if r < 66.0 => "video-mid",
        (true, _) => "video-high",
        (_, r) if r < 40.0 => "moving-low",
        (_, r) if r < 66.0 => "moving-mid",
        _ => "moving-high",
    }
}

/// Where an unknown application starts. A video with sound gets some help for the processor: decoding in software loses about 3 of
/// 100 pictures without it, and it only costs something while the application runs. The control loop takes it away if it is not needed.
fn first(sound: bool) -> Step {
    Step { cpu: if sound { 2 } else { 0 }, gpu: 0, wake: true }
}

impl Engine {
    pub fn new(cfg: Config, verbose: bool) -> Self {
        let store = Store::load();
        if !cfg.idle_governor.is_empty() {
            cg::idle_governor(&cfg.idle_governor)
        }
        Engine {
            mode: Mode::parse(&store.read("mode")).unwrap_or_default(), store, activity: sense::Activity::none(), pictures: if cfg.adapt { sense::Pictures::open() } else { None },
            warmth: sense::Warmth::open(), battery: sense::Battery::read(), battery_at: None, warm_at: None, degrees: f64::NAN, hot: 0, touching: false, boost_until: None, fixed_until: None,
            glide: None, busy_at: None, run: None, front: "desktop".into(), front_sound: false, calls: vec![], call_wake: false, screen: None, display: String::new(), slowed: false, help: Help::default(), qos: None, verbose,
            shell: None, helpers: vec![], cfg,
        }
    }

    /// The desktop is there (again). `None`: it ended.
    pub fn desktop(&mut self, pid: Option<u32>) {
        self.end_run();
        self.activity = pid.filter(|_| self.pictures.is_some()).map_or(sense::Activity::none(), |p| sense::Activity::open(p, ACTIVITY_MS));
        self.busy_at = None;
    }

    pub fn boosted(&self) -> bool {
        self.boost_until.is_some()
    }

    fn saver(&self) -> bool {
        self.mode == Mode::Saver || (self.mode == Mode::Automatic && self.battery.discharging && self.battery.percent < self.cfg.saver_below as f64)
    }

    fn caps(&self) -> Caps {
        let warm = match self.hot {
            0 => Caps::FULL,
            1 => Caps { cpu: 2, gpu: 2 },
            _ => Caps { cpu: 0, gpu: 0 },
        };
        if self.saver() { Caps { cpu: warm.cpu.min(1), gpu: warm.gpu.min(1) } } else { warm }
    }

    /// Reads the slow sensors when their last values are old. Only called while something is going on.
    fn check(&mut self, now: Instant) {
        let old = |t: Option<Instant>, s| t.is_none_or(|t| now - t >= Duration::from_secs(s));
        if old(self.battery_at, 30) {
            self.battery_at = Some(now);
            self.battery = sense::Battery::read();
        }
        if old(self.warm_at, 5) {
            self.warm_at = Some(now);
            self.degrees = self.warmth.read();
            let h = heat(self.degrees, self.battery.temp, self.hot);
            if h != self.hot && self.verbose {
                println!("heat {h}: {} degrees, battery {}", self.degrees, self.battery.temp)
            }
            if h != self.hot {
                cg::gpu_ceiling([None, Some(650), Some(390)][h.min(2) as usize])
            }
            self.hot = h;
        }
    }

    fn wanted(&self) -> Help {
        let h = self.wanted_by_pictures();
        Help { wake: h.wake || self.call_wake, ..h }
    }

    fn wanted_by_pictures(&self) -> Help {
        let c = self.caps();
        let fast = self.mode == Mode::Performance;
        if self.boosted() {
            let (top, shell, gpu) = (self.cfg.boost_top, self.cfg.boost_shell, self.cfg.boost_gpu_mhz);
            let (top, shell, gpu) = if fast { (top.max(80), shell.max(45), gpu.max(650)) } else { (top, shell, gpu) };
            return Help { top: top.min(CPU[c.cpu]), helpers: top.min(CPU[c.cpu]), shell: shell.min(CPU[c.cpu]), gpu: gpu.min(GPU[c.gpu]), wake: self.cfg.boost_wake_latency > 0 };
        }
        let Some(r) = &self.run else { return Help { shell: self.cfg.base_shell, ..Default::default() } };
        let s = r.flow.step;
        let least = if fast { 2 } else { 0 };
        let (cpu, gpu) = (s.cpu.max(least).min(c.cpu), s.gpu.max(least).min(c.gpu));
        Help { top: CPU[cpu], helpers: 0, shell: (CPU[cpu] * 2 / 3).max(self.cfg.base_shell), gpu: GPU[gpu], wake: s.wake && self.cfg.boost_wake_latency > 0 }
    }

    /// Writes only what changed. Returns true when the groups of the applications need the new value too.
    pub fn apply(&mut self) -> bool {
        let (new, old) = (self.wanted(), self.help);
        if new == old {
            return false;
        }
        self.help = new;
        if self.verbose {
            println!("{new:?} {}", if self.boosted() { "boost" } else if self.run.is_some() { "animation" } else { "rest" })
        }
        if new.shell != old.shell && let Some(s) = &self.shell {
            cg::write(s, "cpu.uclamp.min", new.shell)
        }
        if new.helpers != old.helpers {
            for p in &self.helpers {
                cg::write(p, "cpu.uclamp.min", new.helpers)
            }
        }
        if new.gpu != old.gpu {
            cg::gpu_floor((new.gpu > 0).then_some(new.gpu))
        }
        if new.wake != old.wake {
            self.qos = if new.wake { sys::latency_request(self.cfg.boost_wake_latency) } else { None }
        }
        new.top != old.top
    }

    pub fn boost(&mut self, ms: u64, start: bool) {
        let now = Instant::now();
        self.check(now);
        let t = now + Duration::from_millis(ms);
        if self.boost_until.is_none_or(|b| b < t) {
            self.boost_until = Some(t)
        }
        if start {
            self.fixed_until = Some(t)
        }
        self.glide = None;
    }

    /// The compositor used some processor time.
    pub fn active(&mut self) {
        self.activity.drain();
        self.activity.refresh(false);
        let now = Instant::now();
        let busy = self.busy_at.is_some_and(|t| now - t < BUSY);
        self.busy_at = Some(now);
        if busy && !self.boosted() && self.run.is_none() {
            self.begin_run(now)
        }
    }

    fn begin_run(&mut self, now: Instant) {
        let Some(n) = self.pictures.as_ref().and_then(|p| p.count()) else { return };
        self.check(now);
        // Counting goes by the clock from here on.
        self.activity.enable(false);
        let hz = self.screen.map_or(60.0, |s| s.2);
        self.run = Some(Run {
            flow: Flow::new(first(self.front_sound), None, hz), app: self.front.clone(), sound: self.front_sound, kind: None, tick: now + Duration::from_millis(500), since: now, from: n, last: (now, n),
            skip: true, low: 0, mhz: (0.0, 0), rate: 0.0, saved: now,
        });
        if self.verbose {
            println!("animation in {} (sound {})", self.front, self.front_sound)
        }
    }

    fn remember(&mut self) {
        // What is found while the help is limited or raised by hand says little about the application.
        let free = self.caps() == Caps::FULL && self.mode == Mode::Automatic;
        if let Some(Run { flow, app, kind: Some(k), .. }) = &self.run
            && free
            && flow.settled()
        {
            self.store.put(app, k, flow.step, flow.target.unwrap_or(0.0).round() as u32)
        }
    }

    pub fn end_run(&mut self) {
        self.remember();
        if self.run.take().is_some() {
            self.activity.refresh(true);
            self.busy_at = None;
        }
        if std::mem::take(&mut self.slowed) {
            screen::restore(self.cfg.uid)
        }
    }

    /// Another window is in front, or its sound started or stopped.
    pub fn context(&mut self) {
        if self.run.as_ref().is_some_and(|r| r.app != self.front || r.sound != self.front_sound) {
            self.end_run();
            if !self.boosted() {
                self.begin_run(Instant::now())
            }
        }
    }

    fn tick_run(&mut self, now: Instant) {
        let caps = self.caps();
        let fast = self.mode == Mode::Performance;
        let Some(n) = self.pictures.as_ref().and_then(|p| p.count()) else { return self.end_run() };
        let Some(r) = &mut self.run else { return };
        let per = |a: (Instant, u64)| n.saturating_sub(a.1) as f64 / (now - a.0).as_secs_f64().max(0.001);
        // The counter starts again when the screen was off. A pause of the whole tablet makes the window worthless too.
        let broken = n < r.last.1 || now - r.last.0 > Duration::from_secs(5);
        if !broken && per(r.last) < MIN_RATE {
            r.low += 1;
            if r.low >= 2 {
                return self.end_run();
            }
            // Once can be chance. The number is a running total, so nothing is lost by looking again.
            r.tick = now + Duration::from_secs(1);
            return;
        }
        r.low = 0;
        r.last = (now, n);
        r.tick = now + Duration::from_secs(1);
        if broken || std::mem::take(&mut r.skip) {
            (r.since, r.from, r.mhz) = (now, n, (0.0, 0));
            return;
        }
        if let Some(m) = cg::gpu_clock() {
            r.mhz = (r.mhz.0 + m, r.mhz.1 + 1)
        }
        if now - r.since < Duration::from_millis(1900) {
            return;
        }
        let (rate, secs) = (per((r.since, r.from)), (now - r.since).as_secs_f64());
        // The clock only counts as the governor's own choice while there is no floor under it.
        let gpu_mhz = if r.flow.step.gpu == 0 && r.mhz.1 > 0 { r.mhz.0 / r.mhz.1 as f64 } else { 0.0 };
        (r.since, r.from, r.mhz) = (now, n, (0.0, 0));
        r.rate = rate;
        let old = r.flow.step;
        if r.kind.is_none() {
            let k = kind(r.sound, rate);
            r.kind = Some(k);
            if let Some(e) = self.store.get(&r.app, k) {
                r.flow = Flow::new(Step { cpu: e.cpu, gpu: e.gpu, wake: true }, (e.rate > 0).then_some(e.rate as f64), self.screen.map_or(60.0, |s| s.2));
                r.skip = r.flow.step != old;
                if self.verbose {
                    println!("known: {e:?}")
                }
                return;
            }
        }
        if fast {
            return;
        }
        let new = r.flow.window(Seen { rate, secs, gpu_mhz }, caps);
        // The first moments after a change still belong to the old setting.
        if new != old {
            r.skip = true;
            r.tick = now + Duration::from_millis(400);
        }
        if self.verbose {
            println!("{rate:.1} per second, target {:?}, {old:?} -> {new:?}", r.flow.target)
        }
        let (steady, target, sound) = (r.flow.settled(), r.flow.target.unwrap_or(0.0), r.sound);
        if steady && now - r.saved > Duration::from_secs(20) {
            r.saved = now;
            self.remember();
        }
        let want = self.cfg.video_refresh as f64;
        if want > 0.0 && steady && sound && !self.slowed && want >= target && (want / target).fract().min(1.0 - (want / target).fract()) < 0.02 && let Some(m) = self.screen && m.2 > want + 1.0 {
            self.slowed = true;
            screen::change(self.cfg.uid, &self.display, m, want);
        }
    }

    fn tick_glide(&mut self, now: Instant) -> Option<Instant> {
        let Some(p) = &self.pictures else { return None };
        let n = p.count()?;
        let (still, due) = match self.glide {
            None => (0, true),
            Some((t, _, still)) if now < t + GLIDE => return Some(t + GLIDE).filter(|_| still < 2),
            Some((t, old, still)) => (if (n.saturating_sub(old) as f64) < MIN_RATE * (now - t).as_secs_f64() { still + 1 } else { 0 }, true),
        };
        if due {
            self.glide = Some((now, n, still))
        }
        if still >= 2 {
            // Nothing moves any more: no reason to hold the clocks up.
            self.boost_until = None;
            self.glide = None;
            return None;
        }
        Some(now + GLIDE)
    }

    /// Does what is due and returns the time of the next thing to do.
    pub fn timers(&mut self, now: Instant) -> Option<Instant> {
        if self.fixed_until.is_some_and(|t| t <= now) {
            self.fixed_until = None
        }
        let was = self.boosted();
        let mut next = None;
        if !self.touching && let Some(t) = self.boost_until {
            if t <= now {
                self.boost_until = None;
            } else {
                next = Some(t);
                if self.fixed_until.is_none() && let Some(g) = self.tick_glide(now) {
                    next = Some(t.min(g))
                }
            }
        }
        if was && !self.boosted() {
            // Still moving, for example a video that was tapped, or a long glide: the control loop takes over.
            let moving = self.glide.take().is_some_and(|g| g.2 == 0);
            if self.run.is_none() && moving {
                self.begin_run(now)
            } else if let Some(r) = &mut self.run {
                (r.skip, r.tick) = (true, now + Duration::from_millis(400));
                r.last.0 = now;
                if let Some(n) = self.pictures.as_ref().and_then(|p| p.count()) {
                    r.last.1 = n
                }
            }
        }
        if !self.boosted() && self.run.as_ref().is_some_and(|r| r.tick <= now) {
            self.check(now);
            self.tick_run(now)
        }
        if !self.boosted() && let Some(r) = &self.run {
            next = Some(next.map_or(r.tick, |n: Instant| n.min(r.tick)))
        }
        next
    }

    pub fn request(&mut self, line: &str) -> String {
        let mut w = line.split_whitespace();
        match (w.next(), w.next()) {
            (Some("mode"), Some(m)) => match Mode::parse(m) {
                Some(m) => {
                    self.end_run();
                    self.mode = m;
                    self.store.write("mode", m.name());
                    format!("mode {}\n", m.name())
                }
                None => "modes: automatic, saver, performance\n".into(),
            },
            (Some("mode"), None) => format!("{}\n", self.mode.name()),
            (Some("forget"), _) => {
                self.run = None;
                self.activity.refresh(true);
                self.busy_at = None;
                self.store.forget();
                "forgotten\n".into()
            }
            (Some("status"), _) | (None, _) => self.status(),
            _ => "requests: status, mode [automatic|saver|performance], forget\n".into(),
        }
    }

    fn status(&self) -> String {
        let b = sense::Battery::read();
        let h = self.help;
        let mut s = format!("mode: {}{}\n", self.mode.name(), if self.saver() && self.mode != Mode::Saver { " (saving, the battery is low)" } else { "" });
        s += &format!("state: {}\n", if self.boosted() { "boost" } else if self.run.is_some() { "animation" } else { "rest" });
        s += &format!("application: {}\n", crate::store::clean(&self.front));
        if !self.calls.is_empty() {
            s += &format!("call: {}\n", self.calls.join(", "))
        }
        if let Some(r) = &self.run {
            s += &format!("pictures: {:.1} per second, expected {:.0}, more help {} times, less {} times\n", r.rate, r.flow.target.unwrap_or(0.0), r.flow.raises, r.flow.lowers)
        }
        s += &format!("help: application {} %, desktop {} %, graphics {} MHz, short wake-up {}\n", h.top, h.shell, h.gpu, if h.wake { "yes" } else { "no" });
        s += &format!("warmth: {:.0} degrees, limit level {}\n", self.warmth.read(), self.hot);
        s += &format!("battery: {:.0} %, {}, {:.0} mW, {:.1} degrees\n", b.percent, if b.discharging { "discharging" } else { "not discharging" }, b.milliwatts, b.temp);
        s += &format!("sensors: pictures {}, activity {}\n", self.pictures.is_some(), !self.activity.is_empty());
        s += "learned (application, kind, processor step, graphics step, pictures per second):\n";
        for e in &self.store.entries {
            s += &format!("  {} {} {} {} {}\n", e.app, e.kind, e.cpu, e.gpu, e.rate)
        }
        s
    }
}
