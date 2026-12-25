//! The decisions, without any access to the system, so that tests can run them against simulated screens.
//!
//! One `Flow` looks after one stretch of steady animation, for example a video. It gets the number of pictures per second
//! that reached the screen and answers with the help it wants to give. It raises one thing at a time and keeps it only if
//! more pictures arrive, and later it tries to do with less.

/// Lowest speed of the processor for the application in front, in percent, and of the graphics processor in MHz.
pub const CPU: [u64; 5] = [0, 30, 45, 60, 80];
/// These are real rates: until `gta9pwifi_gpuclk` corrected the clock, the chip ran at half of what the kernel said.
pub const GPU: [u64; 5] = [0, 390, 490, 650, 840];

/// Pictures per second that videos and animations have. Anything in between is either late or irregular by nature.
const RATES: [f64; 9] = [24.0, 25.0, 30.0, 48.0, 50.0, 60.0, 72.0, 90.0, 120.0];
/// A stretch at or below this rate gets no wake-up limit: there is enough time between the pictures.
const SLOW: f64 = 40.0;
/// This part of the pictures has to arrive. More cannot be told from the start and end of a window.
const GOOD: f64 = 0.988;
/// Below this rate it is not an animation that has to be kept smooth.
pub const MIN_RATE: f64 = 15.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Step {
    pub cpu: usize,
    pub gpu: usize,
    pub wake: bool,
}

/// The most that is allowed at the moment, from the temperature, the battery and the mode.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Caps {
    pub cpu: usize,
    pub gpu: usize,
}
impl Caps {
    pub const FULL: Caps = Caps { cpu: CPU.len() - 1, gpu: GPU.len() - 1 };
    fn hold(self, s: Step) -> Step {
        Step { cpu: s.cpu.min(self.cpu), gpu: s.gpu.min(self.gpu), ..s }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Axis {
    Gpu,
    Cpu,
    /// Both at once, for a rate that wanders so much that a small gain could not be seen.
    Both,
}

#[derive(Clone, PartialEq, Debug)]
enum State {
    Hold,
    /// More help was given a moment ago. `before`: the rate and the step without it. `failed`: the other axis did not help.
    Raised { axis: Axis, before: f64, from: Step, failed: bool },
    /// Less help was given a moment ago.
    Lowered { from: Step },
}

/// One look at the screen.
#[derive(Clone, Copy, Debug)]
pub struct Seen {
    /// Pictures per second in the last `secs` seconds.
    pub rate: f64,
    pub secs: f64,
    /// Clock of the graphics processor in MHz by its own choice, or 0 when unknown. A floor below it would change nothing.
    pub gpu_mhz: f64,
}

pub struct Flow {
    pub step: Step,
    /// The rate that this content has when nothing is late, as far as known.
    pub target: Option<f64>,
    state: State,
    refresh: f64,
    clock: f64,
    gpu_mhz: f64,
    /// No raise, or no try with less, before this time. The waits double after each miss, which ends every swing.
    raise_at: f64,
    lower_at: f64,
    raise_wait: f64,
    lower_wait: f64,
    /// How much the rate varies by itself from window to window.
    spread: f64,
    /// Rates seen in the present state.
    seen: Vec<f64>,
    /// Smoothed rate over about 10 seconds: finds the few late pictures that one window hides.
    slowly: Option<f64>,
    faster: u32,
    slower: u32,
    late: bool,
    pub raises: u32,
    pub lowers: u32,
}

fn standard(f: f64, refresh: f64) -> Option<f64> {
    RATES.iter().copied().chain([refresh]).filter(|r| *r <= refresh + 0.5).find(|r| (f - r).abs() <= (r * 0.02).max(0.6))
}

/// A usual rate that is hardly ever a faster one with late pictures. 60 can look like 48 or 50 when it is late.
fn sure(f: f64, refresh: f64) -> Option<f64> {
    standard(f, refresh).filter(|r| ![48.0, 50.0, 72.0].contains(r))
}

fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len().max(1) as f64
}

impl Flow {
    pub fn new(start: Step, target: Option<f64>, refresh: f64) -> Self {
        Flow {
            step: Step { wake: true, ..start }, target, state: State::Hold, refresh, clock: 0.0, gpu_mhz: 0.0, raise_at: 0.0, lower_at: 20.0, raise_wait: 30.0, lower_wait: 60.0,
            spread: 0.0, seen: vec![], slowly: None, faster: 0, slower: 0, late: false, raises: 0, lowers: 0,
        }
    }

    /// Takes one look and returns the step for the next window.
    pub fn window(&mut self, w: Seen, caps: Caps) -> Step {
        // A sensor that says nonsense changes nothing.
        if !w.rate.is_finite() || !(0.0..=self.refresh * 1.2).contains(&w.rate) || !w.secs.is_finite() || w.secs <= 0.0 {
            return caps.hold(self.step);
        }
        self.clock += w.secs;
        self.gpu_mhz = if w.gpu_mhz.is_finite() { w.gpu_mhz } else { 0.0 };
        let held = caps.hold(self.step);
        if held != self.step {
            self.enter(held, State::Hold);
            self.lower_at = self.lower_at.max(self.clock + 20.0);
            return self.step;
        }
        match self.state.clone() {
            State::Hold => self.hold(w.rate, caps),
            State::Raised { axis, before, from, failed } => self.judge_raise(w.rate, axis, before, from, failed, caps),
            State::Lowered { from } => self.judge_lower(w.rate, from),
        }
        self.step
    }

    fn enter(&mut self, step: Step, state: State) {
        self.step = step;
        self.state = state;
        self.seen.clear();
        self.slowly = None;
        self.faster = 0;
        self.slower = 0;
        self.late = false;
    }

    fn set_target(&mut self, r: f64) {
        self.target = Some(r);
        self.spread = 0.0;
        let s = self.step;
        self.enter(s, State::Hold);
    }

    fn below(&self, rate: f64, part: f64) -> bool {
        self.target.is_some_and(|t| rate < t * part - self.spread)
    }

    fn hold(&mut self, rate: f64, caps: Caps) {
        if rate > SLOW && !self.step.wake {
            // Fast again: first the cheapest help, then a look at the rate that comes with it.
            self.target = None;
            self.raise_at = self.clock;
            return self.enter(Step { wake: true, ..self.step }, State::Hold);
        }
        let exact = sure(rate, self.refresh);
        let Some(target) = self.target else {
            if let Some(r) = exact {
                return self.set_target(r);
            }
            // Between two usual rates: late, or irregular by nature. Only a try can tell.
            self.seen.push(rate);
            if self.seen.len() < 3 {
                return;
            }
            let m = mean(&self.seen);
            if let Some(r) = sure(m, self.refresh) {
                return self.set_target(r);
            }
            self.spread = self.seen.iter().fold(0.0, |a: f64, v| a.max((v - m).abs())) * 1.5;
            return if self.spread > m * 0.06 { self.raise(m, Axis::Both, self.step, false, caps) } else { self.raise(m, self.first_axis(), self.step, false, caps) };
        };
        if rate > target * 1.03 + self.spread {
            self.faster += 1;
            if self.faster >= 2 {
                self.target = None;
                self.spread = 0.0;
                self.enter(self.step, State::Hold);
                if let Some(r) = exact { self.set_target(r) }
            }
            return;
        }
        self.faster = 0;
        // Half the rate or less, and a usual one: something else is playing now.
        if let Some(r) = exact.filter(|r| *r <= target * 0.55) {
            self.slower += 1;
            if self.slower >= 3 { self.set_target(r) }
            return;
        }
        self.slower = 0;
        let old = self.slowly.unwrap_or(rate);
        self.slowly = Some(old + (rate - old) * 0.25);
        self.seen.push(rate);
        if self.seen.len() > 5 {
            self.seen.remove(0);
        }
        let was = self.late;
        self.late = self.below(rate, 0.97);
        let creeping = self.seen.len() >= 5 && self.below(self.slowly.unwrap_or(rate), GOOD);
        if self.below(rate, 0.9) || (self.late && was) || creeping {
            self.late = true;
            if self.clock >= self.raise_at {
                // After a sudden drop the smoothed rate still remembers better times.
                let m = if creeping && !self.below(rate, 0.97) { self.slowly.unwrap_or(rate) } else { rate };
                self.raise(m, self.first_axis(), self.step, false, caps)
            }
            return;
        }
        if self.late || self.clock < self.lower_at {
            return;
        }
        let mut s = self.step;
        if s.gpu > 0 {
            // The graphics floor first: it holds the clock all the time, the processor's only while something runs.
            s.gpu -= 1
        } else if s.cpu > 0 {
            s.cpu -= 1
        } else if target <= SLOW && s.wake {
            s.wake = false
        } else {
            return;
        }
        self.lowers += 1;
        self.enter(s, State::Lowered { from: self.step })
    }

    /// A graphics processor that runs fast by itself is not what makes the pictures late.
    fn first_axis(&self) -> Axis {
        if self.gpu_mhz >= GPU[1] as f64 { Axis::Cpu } else { Axis::Gpu }
    }

    /// The next step on an axis, over the floors that the clock is above anyway.
    fn next(&self, axis: Axis, caps: Caps) -> Option<Step> {
        let mut s = self.step;
        if axis != Axis::Gpu && s.cpu < caps.cpu {
            s.cpu += if axis == Axis::Both { 2 } else { 1 }
        }
        if axis != Axis::Cpu {
            let up = (s.gpu + 1..=caps.gpu).find(|g| GPU[*g] as f64 > self.gpu_mhz);
            s.gpu = up.unwrap_or(s.gpu)
        }
        let s = caps.hold(s);
        (s != self.step).then_some(s)
    }

    fn raise(&mut self, rate: f64, axis: Axis, from: Step, failed: bool, caps: Caps) {
        if !self.step.wake {
            // The cheapest help first. It has no trial of its own: it stays for as long as this rate is late.
            return self.enter(Step { wake: true, ..self.step }, State::Hold);
        }
        match self.next(axis, caps) {
            Some(s) => {
                self.raises += 1;
                self.enter(s, State::Raised { axis, before: rate, from, failed })
            }
            None => self.other(rate, axis, from, failed, caps),
        }
    }

    fn other(&mut self, rate: f64, axis: Axis, from: Step, failed: bool, caps: Caps) {
        match axis {
            Axis::Gpu if !failed => self.raise(rate, Axis::Cpu, from, true, caps),
            Axis::Cpu if !failed => self.raise(rate, Axis::Gpu, from, true, caps),
            _ => self.give_up(rate, from, caps),
        }
    }

    fn judge_raise(&mut self, rate: f64, axis: Axis, before: f64, from: Step, failed: bool, caps: Caps) {
        self.seen.push(rate);
        // A small gain, or a rate that wanders, needs a longer look than a large one.
        let near = self.target.is_some_and(|t| before > t * 0.94);
        if self.seen.len() < 3 && (near || self.spread > 0.0) {
            return;
        }
        let m = mean(&self.seen);
        let good = match self.target {
            Some(t) => m >= t * GOOD && m > before + 0.3,
            None => sure(m, self.refresh).is_some() && m > before,
        };
        if good {
            let r = sure(m, self.refresh).filter(|r| self.target.is_none_or(|t| *r > t)).or(self.target).unwrap_or(m);
            self.set_target(r);
            self.lower_at = self.clock + 20.0;
            return;
        }
        if m >= before + (before * 0.03).max(1.0).max(self.spread) {
            if axis == Axis::Both {
                // Better, and uneven as before. The tries with less take away again what is not needed.
                self.target = Some(m);
                self.lower_at = self.clock + 20.0;
                return self.enter(self.step, State::Hold);
            }
            // Better, but not good yet: more of the same.
            return self.raise(m, axis, self.step, false, caps);
        }
        self.enter(from, State::Hold);
        self.other(m.max(before), axis, from, failed, caps)
    }

    fn judge_lower(&mut self, rate: f64, from: Step) {
        self.seen.push(rate);
        let bad = self.below(rate, 0.93);
        if !bad && self.seen.len() < 3 {
            return;
        }
        if bad || self.below(mean(&self.seen), GOOD) {
            self.enter(from, State::Hold);
            self.lower_at = self.clock + self.lower_wait;
            self.lower_wait = (self.lower_wait * 2.0).min(1800.0);
        } else {
            self.enter(self.step, State::Hold);
            self.lower_at = self.clock + 20.0;
        }
    }

    /// Nothing helped, so this is the rate that the content has. The next try waits longer each time.
    fn give_up(&mut self, rate: f64, from: Step, caps: Caps) {
        // While the help is limited, for example by heat, the rate says nothing about the content.
        if caps == Caps::FULL || self.target.is_none() {
            self.target = Some(standard(rate, self.refresh).unwrap_or(rate));
        }
        self.enter(from, State::Hold);
        self.raise_at = self.clock + self.raise_wait;
        self.raise_wait = (self.raise_wait * 2.0).min(1800.0);
        self.lower_at = self.lower_at.max(self.clock + 20.0);
    }

    /// Worth remembering: not in the middle of a try, and after some time without late pictures.
    pub fn settled(&self) -> bool {
        self.state == State::Hold && self.clock >= 10.0 && !self.late && self.target.is_some()
    }
}

/// Backs off long before the kernel does at 90 degrees. `was`: the answer before, for the 5 degrees of hysteresis.
pub fn heat(cpu_c: f64, battery_c: f64, was: u8) -> u8 {
    // A sensor that gives nonsense counts as warm, not as cold.
    let c = if (-30.0..=150.0).contains(&cpu_c) { cpu_c } else { 70.0 };
    let b = if (-30.0..=90.0).contains(&battery_c) { battery_c } else { 25.0 };
    let level = |m: f64| if c >= 78.0 - m || b >= 45.0 - m / 2.0 { 2 } else if c >= 68.0 - m || b >= 41.0 - m / 2.0 { 1 } else { 0 };
    if level(0.0) >= was { level(0.0) } else { level(5.0).min(was) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A screen with content of a natural rate that needs some help to get there.
    struct Plant {
        natural: f64,
        cpu: usize,
        gpu: usize,
        /// Part of the pictures that are late for each missing step.
        bite: f64,
        noise: f64,
        seed: u64,
    }
    impl Plant {
        fn new(natural: f64, cpu: usize, gpu: usize) -> Self {
            Plant { natural, cpu, gpu, bite: 0.07, noise: 0.4, seed: 7 }
        }
        fn rate(&mut self, s: Step) -> f64 {
            self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let n = ((self.seed >> 33) as f64 / (1u64 << 31) as f64 * 2.0 - 1.0) * self.noise;
            let lack = self.cpu.saturating_sub(s.cpu) + self.gpu.saturating_sub(s.gpu);
            let wake = if s.wake || self.natural <= 30.0 { 1.0 } else { 0.8 };
            (self.natural * (1.0 - self.bite * lack as f64).max(0.3) * wake + n).max(0.0)
        }
        /// Runs for some windows of 2 seconds and returns the part of the windows with late pictures, and the changes.
        fn run(&mut self, f: &mut Flow, n: usize, caps: Caps) -> (f64, usize) {
            let (mut late, mut changes) = (0, 0);
            for _ in 0..n {
                let r = self.rate(f.step);
                late += (r < self.natural * 0.96) as usize;
                let old = f.step;
                changes += (f.window(at(r), caps) != old) as usize;
            }
            (late as f64 / n as f64, changes)
        }
    }
    fn at(rate: f64) -> Seen {
        Seen { rate, secs: 2.0, gpu_mhz: 300.0 }
    }
    /// The step outside of a try.
    fn kept(f: &Flow) -> Step {
        match &f.state {
            State::Hold => f.step,
            State::Raised { from, .. } | State::Lowered { from } => *from,
        }
    }
    const START: Step = Step { cpu: 0, gpu: 0, wake: true };

    #[test]
    fn content_that_is_fine_gets_nothing() {
        for r in [24.0, 30.0, 60.0, 90.0] {
            let mut f = Flow::new(START, None, 90.0);
            Plant::new(r, 0, 0).run(&mut f, 300, Caps::FULL);
            assert_eq!((f.step.cpu, f.step.gpu, f.step.wake), (0, 0, r > SLOW), "{r}");
            assert_eq!(f.raises, 0);
        }
    }
    #[test]
    fn step_response() {
        // Every need is found within 20 seconds, with nothing above it.
        for (c, g) in [(0, 1), (0, 2), (1, 0), (2, 0), (0, 4), (3, 0)] {
            let mut f = Flow::new(START, Some(60.0), 90.0);
            let mut p = Plant::new(60.0, c, g);
            p.run(&mut f, 10, Caps::FULL);
            assert_eq!((f.step.cpu, f.step.gpu), (c, g));
        }
    }
    #[test]
    fn no_swinging() {
        let mut f = Flow::new(START, None, 90.0);
        let mut p = Plant::new(60.0, 1, 1);
        p.run(&mut f, 30, Caps::FULL);
        // One hour: the tries with less become rare.
        let (late, changes) = p.run(&mut f, 1800, Caps::FULL);
        assert!(late < 0.01, "{late}");
        assert!(changes <= 30, "{changes}");
    }
    #[test]
    fn irregular_content_is_left_alone() {
        // 41 pictures per second that no help changes.
        let mut f = Flow::new(START, None, 90.0);
        let mut p = Plant::new(41.0, 0, 0);
        p.noise = 3.0;
        p.run(&mut f, 1800, Caps::FULL);
        assert_eq!((f.step.cpu, f.step.gpu), (0, 0));
        assert!(f.raises < 60, "{}", f.raises);
    }
    #[test]
    fn a_few_late_pictures_are_found() {
        // Software decoding on YouTube: 3 of 100 late without help for the processor, and a graphics clock that is high anyway.
        let mut f = Flow::new(START, Some(60.0), 90.0);
        let mut p = Plant::new(60.0, 1, 0);
        p.bite = 0.03;
        for _ in 0..25 {
            let r = p.rate(f.step);
            f.window(Seen { gpu_mhz: 700.0, ..at(r) }, Caps::FULL);
        }
        assert_eq!((kept(&f).cpu, kept(&f).gpu), (1, 0));
        // And a start with too much ends at the same place.
        let mut f = Flow::new(Step { cpu: 2, gpu: 0, wake: true }, Some(60.0), 90.0);
        p.run(&mut f, 25, Caps::FULL);
        assert_eq!((kept(&f).cpu, kept(&f).gpu), (1, 0));
    }
    #[test]
    fn uneven_and_late() {
        // It wanders by 8 pictures and needs help on both sides.
        let mut f = Flow::new(START, None, 90.0);
        let mut p = Plant::new(56.0, 2, 1);
        p.noise = 4.0;
        p.run(&mut f, 12, Caps::FULL);
        assert!(f.step.cpu >= 1 && f.step.gpu >= 1, "{:?}", f.step);
    }
    #[test]
    fn late_pictures_that_look_like_another_rate() {
        // 60 that arrives as 50 at first.
        let mut f = Flow::new(START, None, 90.0);
        let mut p = Plant::new(60.0, 0, 2);
        p.noise = 0.2;
        assert!((49.0..52.5).contains(&p.rate(START)));
        p.run(&mut f, 9, Caps::FULL);
        assert_eq!((f.target, f.step.gpu), (Some(60.0), 2));
        // And real 50 stays 50 without help.
        let mut f = Flow::new(START, None, 90.0);
        Plant::new(50.0, 0, 0).run(&mut f, 30, Caps::FULL);
        assert_eq!((f.target, f.step.cpu, f.step.gpu), (Some(50.0), 0, 0));
    }
    #[test]
    fn follows_a_change_of_load() {
        let mut f = Flow::new(START, None, 90.0);
        let mut p = Plant::new(60.0, 0, 0);
        p.run(&mut f, 20, Caps::FULL);
        p.gpu = 2;
        p.run(&mut f, 12, Caps::FULL);
        assert_eq!(kept(&f).gpu, 2);
        p.gpu = 0;
        p.run(&mut f, 200, Caps::FULL);
        assert_eq!(kept(&f).gpu, 0);
    }
    #[test]
    fn another_video() {
        let mut f = Flow::new(START, None, 90.0);
        Plant::new(60.0, 0, 0).run(&mut f, 20, Caps::FULL);
        Plant::new(30.0, 0, 0).run(&mut f, 20, Caps::FULL);
        assert_eq!((f.target, f.raises, f.step), (Some(30.0), 0, Step::default()));
        Plant::new(60.0, 0, 0).run(&mut f, 20, Caps::FULL);
        assert_eq!((f.target, f.step.wake), (Some(60.0), true));
    }
    #[test]
    fn broken_sensors() {
        let mut f = Flow::new(START, Some(60.0), 90.0);
        for r in [f64::NAN, -5.0, 1e9, f64::INFINITY] {
            assert_eq!(f.window(at(r), Caps::FULL), START);
        }
        assert_eq!(f.window(Seen { secs: 0.0, ..at(60.0) }, Caps::FULL), START);
        // Random numbers never leave the allowed range.
        let mut seed = 1u64;
        for _ in 0..100_000 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let s = f.window(at((seed >> 40) as f64 / 1e5), Caps { cpu: 2, gpu: 1 });
            assert!(s.cpu <= 2 && s.gpu <= 1);
        }
    }
    #[test]
    fn caps_win() {
        let mut f = Flow::new(Step { cpu: 4, gpu: 4, wake: true }, Some(60.0), 90.0);
        let s = Plant::new(60.0, 4, 4).run(&mut f, 50, Caps { cpu: 0, gpu: 0 });
        assert_eq!((f.step.cpu, f.step.gpu), (0, 0));
        assert!(s.1 <= 2, "{}", s.1);
        assert_eq!(f.target, Some(60.0));
    }
    #[test]
    fn heat_has_hysteresis() {
        assert_eq!((heat(50.0, 30.0, 0), heat(69.0, 30.0, 0), heat(65.0, 30.0, 1), heat(62.0, 30.0, 1), heat(80.0, 30.0, 0)), (0, 1, 1, 0, 2));
        assert_eq!((heat(f64::NAN, 30.0, 0), heat(75.0, 30.0, 2), heat(40.0, 42.0, 0)), (1, 2, 1));
    }
}
