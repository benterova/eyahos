//! Records into the spool. `pw-record` takes the sound from PipeWire and does nothing else. It does that in its main thread, so
//! this one is started with a real-time priority, below those of PipeWire, or a busy tablet would lose sound. Between it and
//! the spool is a pipe for 32 seconds, so nothing is lost when this process has to wait.
//!
//! With a headset there are two of them. The headset needs a second or two until its microphone works, so the built-in one
//! records from the start, and `Mix` changes over when the headset delivers. The built-in one goes on beside it. If the
//! headset fails, what it has missed is taken from there.
use crate::{
    audio::{self, Microphones},
    media::Media,
    spool::Writer,
};
use std::{
    collections::VecDeque,
    io::Read,
    os::{fd::AsRawFd, unix::process::CommandExt},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

/// What was said right before the stop is still on its way through PipeWire, and longer through the air from a headset
const TAIL: Duration = Duration::from_millis(150);
const TAIL_HEADSET: Duration = Duration::from_millis(350);
/// A recorder that ends or never starts is tried again for this long
const PATIENCE: Duration = Duration::from_secs(8);
/// Players of media get this long to become quiet before the microphone opens
const QUIET: Duration = Duration::from_millis(400);

/// Samples in a second
const RATE: usize = 16_000;
/// A headset that has begun to deliver crackles at first
const SETTLE: usize = RATE * 3 / 10;
/// It is changed over between two words, or after this long in any case
const NO_PAUSE: Duration = Duration::from_secs(5);
/// A headset that delivers nothing for so long has failed
const GONE: Duration = Duration::from_secs(2);
/// One that delivers only zeros may just keep noise away in a pause
const MUTE: Duration = Duration::from_secs(10);
/// It had this long to begin
const BEGIN: Duration = Duration::from_secs(12);

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    /// There is none, or it has failed
    No,
    Waiting,
    /// It delivers since then
    Ready(Instant),
    Used,
}

/// Decides which of two microphones goes into the spool. Gets the time from outside, for the tests.
struct Mix {
    state: State,
    begin: Instant,
    /// Samples of the headset since the first that is not zero
    settled: usize,
    /// The last time it delivered anything, and anything else than zeros
    delivered: Instant,
    heard: Instant,
    /// The last seconds of the built-in microphone, in case the headset has missed them
    spare: VecDeque<i16>,
    /// Loudness in the last three tenths of a second, and the highest so far
    recent: VecDeque<f32>,
    loudest: f32,
}

fn loudness(sound: &[i16]) -> f32 {
    let sum: f32 = sound.iter().map(|sample| f32::from(*sample).powi(2)).sum();
    (sum / sound.len().max(1) as f32).sqrt()
}

impl Mix {
    fn new(headset: bool, now: Instant) -> Self {
        let state = if headset { State::Waiting } else { State::No };
        Self { state, begin: now, settled: 0, delivered: now, heard: now, spare: VecDeque::new(), recent: VecDeque::new(), loudest: 0.0 }
    }

    /// Sound of the built-in microphone. Returns what goes into the spool.
    fn built_in(&mut self, sound: &[i16], now: Instant) -> Vec<i16> {
        if self.state == State::No {
            return sound.to_vec();
        }
        self.recent.push_back(loudness(sound));
        if self.recent.len() * sound.len() > SETTLE {
            self.recent.pop_front();
        }
        let level = self.recent.iter().copied().fold(0.0, f32::max);
        self.loudest = self.loudest.max(level);
        if self.state != State::Used {
            if self.state == State::Waiting && now - self.begin > BEGIN {
                self.fail(now);
            }
            if let State::Ready(since) = self.state
                && (level < 150.0 || level < self.loudest / 5.0 || now - since > NO_PAUSE)
            {
                eprintln!("the headset's microphone is used after {} ms", (now - self.begin).as_millis());
                self.state = State::Used;
            }
            return sound.to_vec();
        }
        self.spare.extend(sound);
        let most = MUTE.as_secs() as usize * RATE + RATE;
        if self.spare.len() > most {
            self.spare.drain(..self.spare.len() - most);
        }
        if now - self.delivered > GONE || now - self.heard > MUTE { self.fail(now) } else { Vec::new() }
    }

    /// Sound of the headset. Returns what goes into the spool.
    fn headset(&mut self, sound: &[i16], now: Instant) -> Vec<i16> {
        self.delivered = now;
        let any = sound.iter().any(|sample| *sample != 0);
        if any {
            self.heard = now;
        }
        match self.state {
            State::Waiting => {
                if self.settled > 0 || any {
                    self.settled += sound.len();
                }
                if self.settled >= SETTLE {
                    self.state = State::Ready(now);
                }
                Vec::new()
            }
            State::Used => sound.to_vec(),
            State::No | State::Ready(_) => Vec::new(),
        }
    }

    /// Go on with the built-in microphone. Returns what it has heard since the headset fell silent.
    fn fail(&mut self, now: Instant) -> Vec<i16> {
        if self.state == State::No {
            return Vec::new();
        }
        eprintln!("the headset's microphone delivers nothing, the built-in one goes on");
        let used = self.state == State::Used;
        self.state = State::No;
        let missed = ((now - self.heard).as_secs_f32() * RATE as f32) as usize;
        let from = self.spare.len().saturating_sub(missed);
        let missed = if used { self.spare.drain(from..).collect() } else { Vec::new() };
        self.spare = VecDeque::new();
        missed
    }
}

type Running = Arc<Mutex<Option<Child>>>;

struct Shared {
    mix: Mutex<(Mix, Writer)>,
    stopped: AtomicBool,
    /// The recorders of the built-in microphone and of the headset
    children: [Running; 2],
    sound: Box<dyn Fn(Option<u64>) + Send + Sync>,
}

pub struct Capture {
    thread: thread::JoinHandle<()>,
    shared: Arc<Shared>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn record(source: Option<&str>) -> std::io::Result<Child> {
    let program = std::env::var_os("DICTATE_RECORD").unwrap_or_else(|| "pw-record".into());
    let mut command = Command::new(program);
    command.args(["--rate", "16000", "--channels", "1", "--format", "s16", "--raw", "--latency", "40ms"]);
    let mut properties = r#""application.name": "Voice typing", "node.name": "tablet-dictate""#.to_string();
    if let Some(source) = source {
        command.arg("--target").arg(source);
        // Without that source it must not take another one
        properties += r#", "node.dont-fallback": true"#;
    }
    command.arg("--properties").arg(format!("{{ {properties} }}"));
    // SAFETY: only calls that are allowed between fork and exec. Without the permission it stays an ordinary process.
    unsafe {
        command.pre_exec(|| {
            let priority = libc::sched_param { sched_priority: 10 };
            libc::sched_setscheduler(0, libc::SCHED_RR | libc::SCHED_RESET_ON_FORK, &priority);
            Ok(())
        });
    }
    command.arg("-").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
}

fn interrupt(child: &Running) {
    if let Some(child) = lock(child).as_ref() {
        // SAFETY: only a signal, and the child is not waited for while the lock is held
        unsafe { libc::kill(child.id() as i32, libc::SIGINT) };
    }
}

fn kill(child: &Running) {
    if let Some(child) = lock(child).as_mut() {
        _ = child.kill();
    }
}

fn hurry() {
    // SAFETY: numbers only. Without the permission it stays as it is.
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, -11) };
}

/// Which microphones to use. For tests they are given.
fn microphones() -> Microphones {
    let given = |name| std::env::var(name).ok();
    match given("DICTATE_SOURCE") {
        Some(source) => Microphones { built_in: Some(source), headset: given("DICTATE_HEADSET") },
        None => audio::microphones(),
    }
}

impl Shared {
    /// Run one recorder to its end. Returns whether it has delivered anything.
    fn run(&self, source: Option<&str>, headset: bool) -> bool {
        let running = &self.children[usize::from(headset)];
        let mut pipe = match record(source) {
            Ok(mut new) => {
                let pipe = new.stdout.take();
                *lock(running) = Some(new);
                pipe
            }
            Err(err) => {
                eprintln!("cannot record: {err}");
                None
            }
        };
        if self.stopped.load(Ordering::SeqCst) {
            // The stop came too early for it
            kill(running);
        }
        let mut any = false;
        if let Some(pipe) = &mut pipe {
            // SAFETY: a valid descriptor. A smaller pipe works too.
            unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETPIPE_SZ, 1 << 20) };
            let mut bytes = [0; 3200];
            let mut odd = 0;
            while let Ok(count @ 1..) = pipe.read(&mut bytes[odd..]) {
                let count = odd + count;
                odd = count % 2;
                any = true;
                let sound: Vec<i16> = bytes[..count - odd].chunks_exact(2).map(|two| i16::from_le_bytes([two[0], two[1]])).collect();
                bytes[0] = bytes[count - odd..].first().copied().unwrap_or(0);
                let mut mix = lock(&self.mix);
                let now = Instant::now();
                let before = mix.0.state;
                let keep = if headset { mix.0.headset(&sound, now) } else { mix.0.built_in(&sound, now) };
                self.keep(&mut mix.1, &keep);
                let after = mix.0.state;
                drop(mix);
                match after {
                    State::No if headset => break,
                    State::No if before != State::No => kill(&self.children[1]),
                    State::Ready(_) if before == State::Waiting && std::env::var_os("DICTATE_SOURCE").is_none() && !audio::headset_is_wide() => break,
                    _ => {}
                }
            }
        }
        let ended = lock(running).take();
        if let Some(mut ended) = ended {
            _ = ended.kill();
            _ = ended.wait();
        }
        any
    }

    fn keep(&self, writer: &mut Writer, sound: &[i16]) {
        if sound.is_empty() {
            return;
        }
        let bytes: Vec<u8> = sound.iter().flat_map(|sample| sample.to_le_bytes()).collect();
        match writer.write(&bytes) {
            Ok(()) => (self.sound)(Some(writer.total)),
            Err(err) => eprintln!("cannot keep the sound: {err}"),
        }
    }

    fn headset(&self, source: &str) {
        hurry();
        self.run(Some(source), true);
        if !self.stopped.load(Ordering::SeqCst) {
            let mut mix = lock(&self.mix);
            let missed = mix.0.fail(Instant::now());
            self.keep(&mut mix.1, &missed);
        }
    }

    fn built_in(&self, source: Option<&str>) {
        let mut heard = Instant::now();
        while !self.stopped.load(Ordering::SeqCst) && heard.elapsed() < PATIENCE {
            if self.run(source, false) || lock(&self.mix).0.state == State::Used {
                heard = Instant::now();
            }
            if !self.stopped.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

impl Capture {
    /// `sound` gets the number of samples so far, and `None` at the end
    pub fn start(dir: &Path, total: u64, media: Media, sound: impl Fn(Option<u64>) + Send + Sync + 'static) -> Self {
        let mix = Mutex::new((Mix::new(false, Instant::now()), Writer::new(dir, total)));
        let shared = Arc::new(Shared { mix, stopped: AtomicBool::new(false), children: Default::default(), sound: Box::new(sound) });
        let shared_too = shared.clone();
        let thread = thread::spawn(move || {
            let shared = shared_too;
            hurry();
            let (done, quiet) = mpsc::channel();
            let pausing = media.clone();
            thread::spawn(move || {
                pausing.pause();
                _ = done.send(());
            });
            let Microphones { built_in, headset } = microphones();
            _ = quiet.recv_timeout(QUIET);
            thread::scope(|scope| {
                let second = headset.as_ref().map(|source| {
                    lock(&shared.mix).0 = Mix::new(true, Instant::now());
                    scope.spawn(|| shared.headset(source))
                });
                shared.built_in(built_in.as_deref());
                if second.is_some() {
                    // Without the built-in one nothing notices when the headset fails
                    shared.stopped.store(true, Ordering::SeqCst);
                    interrupt(&shared.children[1]);
                }
            });
            media.go_on();
            (shared.sound)(None);
        });
        Self { thread, shared }
    }

    /// End it soon. The rest of the sound still comes.
    pub fn stop(&self) {
        let shared = self.shared.clone();
        let headset = lock(&shared.mix).0.state == State::Used;
        thread::spawn(move || {
            thread::sleep(if headset { TAIL_HEADSET } else { TAIL });
            shared.stopped.store(true, Ordering::SeqCst);
            shared.children.iter().for_each(interrupt);
            // It may hang, for example when PipeWire does
            thread::sleep(Duration::from_millis(700));
            shared.children.iter().for_each(kill);
        });
    }

    /// End it now. After this, nothing is written any more.
    pub fn abort(self) {
        self.shared.stopped.store(true, Ordering::SeqCst);
        self.shared.children.iter().for_each(kill);
        _ = self.thread.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PART: usize = 640;

    /// Plays 40 ms after 40 ms. `headset` says what the headset delivers then: a value, or nothing. Returns what is kept.
    fn play(mix: &mut Mix, start: Instant, parts: std::ops::Range<u32>, built_in: impl Fn(u32) -> i16, headset: impl Fn(u32) -> Option<i16>) -> Vec<i16> {
        let mut kept = Vec::new();
        for k in parts {
            let now = start + Duration::from_millis(40) * k;
            if let Some(value) = headset(k) {
                kept.extend(mix.headset(&[value; PART], now));
            }
            kept.extend(mix.built_in(&[built_in(k); PART], now));
        }
        kept
    }

    #[test]
    fn changes_over_in_a_pause() {
        let start = Instant::now();
        let mut mix = Mix::new(true, start);
        // Speech with a pause at 3 s. The headset delivers zeros at first and begins at 1.6 s.
        let speech = |k| if (75..90).contains(&k) { 20 } else { 3000 };
        let kept = play(&mut mix, start, 0..250, speech, |k| Some(if k < 40 { 0 } else { 1000 }));
        assert_eq!(kept.len(), 250 * PART);
        let change = kept.iter().position(|sample| *sample == 1000).unwrap() / PART;
        assert!((75..90).contains(&change), "{change}");
        assert!(kept[change * PART..].iter().all(|sample| *sample == 1000));
    }

    #[test]
    fn changes_over_without_a_pause() {
        let start = Instant::now();
        let mut mix = Mix::new(true, start);
        let kept = play(&mut mix, start, 0..250, |_| 3000, |_| Some(1000));
        assert_eq!(kept.len(), 250 * PART);
        assert!(kept.ends_with(&[1000; 100]));
    }

    #[test]
    fn a_headset_that_delivers_nothing_is_not_used() {
        for value in [None, Some(0)] {
            let start = Instant::now();
            let mut mix = Mix::new(true, start);
            let kept = play(&mut mix, start, 0..500, |_| 3000, |_| value);
            assert!(kept.len() == 500 * PART && kept.iter().all(|sample| *sample == 3000));
            assert_eq!(mix.state, State::No);
        }
    }

    #[test]
    fn nothing_is_missed_when_it_fails() {
        // It ends, or it delivers zeros
        for value in [None, Some(0)] {
            let start = Instant::now();
            let mut mix = Mix::new(true, start);
            let kept = play(&mut mix, start, 0..900, |k| if k < 25 { 20 } else { 3000 }, |k| if k < 400 { Some(1000) } else { value });
            let after = kept.iter().rposition(|sample| *sample == 1000).unwrap();
            // Everything that was said from there on, to a few hundredths of a second
            let missing = (900 - 400) * PART as i64 - kept[after + 1..].iter().filter(|sample| **sample == 3000).count() as i64;
            assert!(missing.abs() <= 2 * PART as i64, "{missing}");
        }
    }
}
