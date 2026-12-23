// SPDX-License-Identifier: GPL-3.0-only

//! Plays the files of a book as one long recording. A thread decodes in advance, and sleeps while nothing plays.

use super::decode::Decoder;
use super::output::{Output, Shared};
use super::stretch::Stretch;
use rtrb::Producer;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::{Duration, Instant};

/// After this time without playing, the connection to the sound server is closed.
const CLOSE_OUTPUT: Duration = Duration::from_secs(60);
pub const MIN_SPEED: f32 = 0.5;
pub const MAX_SPEED: f32 = 3.0;
pub const MAX_BOOST: f32 = 12.0;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct Part {
    pub path: PathBuf,
    /// Milliseconds
    pub duration: u64,
}

/// The file at a time of the book, and the time in that file
#[must_use]
pub fn locate(parts: &[Part], time: u64) -> (usize, u64) {
    let mut rest = time;
    for (at, part) in parts.iter().enumerate() {
        if rest < part.duration || at + 1 == parts.len() {
            return (at, rest.min(part.duration));
        }
        rest -= part.duration;
    }
    (0, 0)
}

#[must_use]
pub fn start_of(parts: &[Part], index: usize) -> u64 {
    parts.iter().take(index).map(|part| part.duration).sum()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The last file was played to its end
    Ended,
    /// A fade was completed, and nothing plays now
    Faded,
    /// A file was left out
    Skipped(PathBuf),
    /// Nothing plays, for this reason
    Failed(Failure),
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum Failure {
    /// The file is not there. The memory card may have been taken out.
    Missing(PathBuf),
    Damaged(PathBuf),
    NoOutput,
}

enum Request {
    Load(Arc<[Part]>, u64),
    Play,
    Pause,
    /// Get quiet over some seconds, then pause
    Fade(f32),
    /// A fade is not wanted after all
    Loud,
    Seek(u64),
    Speed(f32),
    Boost(f32),
    Unload,
}

/// From here on, the output belongs to this time of the book.
#[derive(Clone, Copy, Debug)]
struct Mark {
    frame: u64,
    time: f64,
    speed: f64,
}

#[derive(Debug, Default)]
struct Clock {
    output: Option<Arc<Shared>>,
    marks: VecDeque<Mark>,
    /// Used while no output exists
    time: f64,
}

impl Clock {
    /// Milliseconds
    fn now(&mut self) -> f64 {
        if let Some(output) = &self.output {
            let read = output.read();
            while self.marks.get(1).is_some_and(|mark| mark.frame <= read) {
                self.marks.pop_front();
            }
            if let Some(mark) = self.marks.front() {
                let frames = read.saturating_sub(mark.frame) as f64;
                self.time = mark.time + frames * mark.speed * 1000.0 / f64::from(output.rate);
            }
        }
        self.time
    }
}

#[derive(Clone)]
pub struct Engine {
    requests: mpsc::Sender<Request>,
    clock: Arc<Mutex<Clock>>,
}

fn lock(clock: &Mutex<Clock>) -> MutexGuard<'_, Clock> {
    clock.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Engine {
    pub fn start(events: impl Fn(Event) + Send + 'static) -> std::io::Result<Self> {
        let (requests, receiver) = mpsc::channel();
        let clock = Arc::new(Mutex::new(Clock::default()));
        let worker = Worker {
            requests: receiver,
            events: Box::new(events),
            clock: clock.clone(),
            parts: Arc::from([]),
            index: 0,
            decoder: None,
            stretch: None,
            output: None,
            queue: None,
            written: 0,
            playing: false,
            ended: false,
            fading: None,
            speed: 1.0,
            boost: 0.0,
            buffer: Vec::new(),
            failures: 0,
        };
        std::thread::Builder::new().name("decoder".into()).spawn(move || worker.run())?;
        Ok(Self { requests, clock })
    }

    /// Milliseconds from the start of the book
    #[must_use]
    pub fn position(&self) -> u64 {
        lock(&self.clock).now().max(0.0) as u64
    }

    fn send(&self, request: Request) {
        if self.requests.send(request).is_err() {
            tracing::error!("the decoder is gone");
        }
    }

    pub fn load(&self, parts: Arc<[Part]>, at: u64) {
        self.send(Request::Load(parts, at));
    }

    pub fn play(&self) {
        self.send(Request::Play);
    }

    pub fn pause(&self) {
        self.send(Request::Pause);
    }

    pub fn fade(&self, seconds: f32) {
        self.send(Request::Fade(seconds));
    }

    pub fn loud(&self) {
        self.send(Request::Loud);
    }

    pub fn seek(&self, time: u64) {
        self.send(Request::Seek(time));
    }

    pub fn speed(&self, speed: f32) {
        self.send(Request::Speed(speed));
    }

    /// Decibels
    pub fn boost(&self, boost: f32) {
        self.send(Request::Boost(boost));
    }

    pub fn unload(&self) {
        self.send(Request::Unload);
    }
}

struct Worker {
    requests: mpsc::Receiver<Request>,
    events: Box<dyn Fn(Event) + Send>,
    clock: Arc<Mutex<Clock>>,
    parts: Arc<[Part]>,
    index: usize,
    decoder: Option<Decoder>,
    stretch: Option<Stretch>,
    output: Option<Output>,
    queue: Option<Producer<f32>>,
    /// Frames put into the queue
    written: u64,
    playing: bool,
    /// All files are decoded, and the queue runs empty
    ended: bool,
    fading: Option<Instant>,
    speed: f32,
    boost: f32,
    buffer: Vec<f32>,
    failures: u32,
}

impl Worker {
    fn run(mut self) {
        loop {
            let request = if self.playing {
                let wait = self.work();
                self.requests.recv_timeout(wait)
            } else if self.output.is_some() {
                self.requests.recv_timeout(CLOSE_OUTPUT)
            } else {
                self.requests.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected)
            };
            match request {
                Ok(request) => self.handle(request),
                Err(mpsc::RecvTimeoutError::Timeout) if !self.playing => {
                    self.close_output();
                    let now = self.now();
                    self.go_to(now);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn now(&self) -> u64 {
        lock(&self.clock).now().max(0.0) as u64
    }

    fn close_output(&mut self) {
        let mut clock = lock(&self.clock);
        clock.now();
        clock.output = None;
        clock.marks.clear();
        drop(clock);
        self.queue = None;
        self.output = None;
        self.decoder = None;
        self.written = 0;
    }

    fn handle(&mut self, request: Request) {
        match request {
            Request::Load(parts, at) => {
                self.silence();
                self.parts = parts;
                self.go_to(at);
            }
            Request::Play => {
                self.fading = None;
                if !self.playing && !self.parts.is_empty() {
                    self.playing = true;
                    self.failures = 0;
                    if self.ended {
                        let now = self.now();
                        self.go_to(now);
                    }
                    if let Some(output) = &self.output {
                        output.shared.set_gain(1.0, None);
                        output.set_active(true);
                    }
                }
            }
            Request::Pause => self.silence(),
            Request::Fade(seconds) => {
                if let Some(output) = self.output.as_ref().filter(|_| self.playing) {
                    output.shared.set_gain(0.0, Some(seconds));
                    self.fading = Some(Instant::now() + Duration::from_secs_f32(seconds + 0.2));
                }
            }
            Request::Loud => {
                if self.fading.take().is_some()
                    && let Some(output) = &self.output
                {
                    output.shared.set_gain(1.0, Some(0.3));
                }
            }
            Request::Seek(time) => self.go_to(time),
            Request::Speed(speed) => {
                self.speed = speed.clamp(MIN_SPEED, MAX_SPEED);
                let now = self.now();
                self.go_to(now);
            }
            Request::Boost(boost) => {
                self.boost = boost.clamp(0.0, MAX_BOOST);
                let now = self.now();
                self.go_to(now);
            }
            Request::Unload => {
                self.silence();
                self.parts = Arc::from([]);
                self.close_output();
                lock(&self.clock).time = 0.0;
            }
        }
    }

    /// Pauses without a click.
    fn silence(&mut self) {
        self.fading = None;
        if std::mem::take(&mut self.playing)
            && let Some(output) = &self.output
        {
            output.shared.set_gain(0.0, None);
            for _ in 0..30 {
                if output.shared.quiet() || output.shared.failed() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            output.set_active(false);
        }
    }

    /// What is in the queue is dropped, and decoding goes on at another time.
    fn go_to(&mut self, time: u64) {
        let total = start_of(&self.parts, self.parts.len());
        let time = time.min(total);
        self.decoder = None;
        self.stretch = None;
        self.ended = false;
        self.index = locate(&self.parts, time).0;
        let mut clock = lock(&self.clock);
        clock.time = time as f64;
        clock.marks.clear();
        if let Some(output) = &self.output {
            output.shared.skip_to(self.written);
            clock.marks.push_back(Mark { frame: self.written, time: time as f64, speed: self.speed.into() });
        }
    }

    fn fail(&mut self, failure: Failure) {
        self.silence();
        (self.events)(Event::Failed(failure));
    }

    /// Fills the queue. Returns how long to sleep.
    fn work(&mut self) -> Duration {
        if self.fading.is_some_and(|end| Instant::now() >= end) {
            self.silence();
            (self.events)(Event::Faded);
            return Duration::ZERO;
        }
        if self.output.as_ref().is_some_and(|output| output.shared.failed()) {
            // PipeWire may have been restarted.
            self.close_output();
            let now = self.now();
            self.go_to(now);
            self.failures += 1;
            if self.failures > 4 {
                self.fail(Failure::NoOutput);
                return Duration::ZERO;
            }
            return Duration::from_millis(500);
        }
        let limit = self.fading.map_or(Duration::MAX, |end| end.saturating_duration_since(Instant::now()));
        if self.ended {
            let left = self.output.as_ref().map_or(0.0, |output| self.written.saturating_sub(output.shared.read()) as f64 / f64::from(output.shared.rate));
            if left > 0.0 {
                return Duration::from_secs_f64(left + 0.02).min(limit);
            }
            self.silence();
            (self.events)(Event::Ended);
            return Duration::ZERO;
        }
        // A parser that panics on a damaged file must not end the program.
        match catch_unwind(AssertUnwindSafe(|| self.decode())) {
            Ok(Ok(wait)) => wait.min(limit),
            Ok(Err(failure)) => {
                self.give_up_file(failure);
                Duration::ZERO
            }
            Err(_) => {
                let path = self.parts.get(self.index).map(|part| part.path.clone()).unwrap_or_default();
                self.give_up_file(Failure::Damaged(path));
                Duration::ZERO
            }
        }
    }

    /// One damaged file is left out, and the book goes on with the next one.
    fn give_up_file(&mut self, failure: Failure) {
        self.decoder = None;
        self.stretch = None;
        match failure {
            Failure::Damaged(path) if self.index + 1 < self.parts.len() => {
                (self.events)(Event::Skipped(path));
                self.next_file();
            }
            failure => self.fail(failure),
        }
    }

    fn next_file(&mut self) {
        self.decoder = None;
        self.index += 1;
        self.ended = self.index >= self.parts.len();
        // The time in the queue goes on, but the length of the file may not have been what its header said.
        if !self.ended {
            let time = start_of(&self.parts, self.index) as f64;
            self.mark(time);
        }
    }

    fn mark(&self, time: f64) {
        let mut clock = lock(&self.clock);
        clock.marks.push_back(Mark { frame: self.written, time, speed: self.speed.into() });
        if self.output.is_none() {
            clock.time = time;
        }
    }

    /// Decodes until the queue is full.
    fn decode(&mut self) -> Result<Duration, Failure> {
        let Some(part) = self.parts.get(self.index).cloned() else {
            self.ended = true;
            return Ok(Duration::ZERO);
        };
        let base = start_of(&self.parts, self.index) as f64;
        if self.decoder.is_none() {
            // The time to go on from: behind the queue if the last file ended, or where the user went.
            let pending = lock(&self.clock).marks.back().map(|mark| mark.time);
            let time = pending.unwrap_or_else(|| lock(&self.clock).now());
            let at = (time - base).clamp(0.0, part.duration as f64) / 1000.0;
            let decoder = Decoder::open(&part.path, at).map_err(|err| {
                tracing::warn!("cannot play {}: {err}", part.path.display());
                if part.path.exists() { Failure::Damaged(part.path.clone()) } else { Failure::Missing(part.path.clone()) }
            })?;
            let (rate, channels) = (decoder.rate, decoder.channels.min(2));
            let fits = self.output.as_ref().is_some_and(|output| (output.shared.rate, output.shared.channels) == (rate, channels));
            if !fits {
                // Let the end of the last file play before the output changes.
                if let Some(output) = &self.output {
                    let left = self.written.saturating_sub(output.shared.read()) as f64 / f64::from(output.shared.rate);
                    if left > 0.0 {
                        return Ok(Duration::from_secs_f64(left + 0.02));
                    }
                }
                self.close_output();
                self.open_output(rate, channels, base + at * 1000.0);
            }
            let is_new = self.stretch.is_none() || !fits;
            if (self.speed - 1.0).abs() < 0.01 {
                self.stretch = None;
            } else if is_new {
                self.stretch = Some(Stretch::new(rate, channels, self.speed.into()));
            }
            self.decoder = Some(decoder);
        }

        let (Some(output), Some(queue), Some(decoder)) = (&self.output, &mut self.queue, &mut self.decoder) else {
            return Err(Failure::NoOutput);
        };
        let channels = output.shared.channels;
        let gain = 10_f32.powf(self.boost / 20.0);
        let capacity = queue.buffer().capacity();
        // One packet of FLAC at three times less than the usual speed is the most that comes at once.
        let mut mixed = Vec::new();
        loop {
            if self.buffer.is_empty() {
                let from = decoder.channels;
                let Some((samples, _)) = decoder.next().map_err(|err| {
                    tracing::warn!("{}: {err}", part.path.display());
                    Failure::Damaged(part.path.clone())
                })?
                else {
                    if self.index + 1 >= self.parts.len()
                        && let Some(stretch) = &mut self.stretch
                    {
                        stretch.finish(&mut self.buffer);
                        for sample in &mut self.buffer {
                            *sample = loud(*sample, gain);
                        }
                        let count = self.buffer.len().min(queue.slots()) / channels * channels;
                        push(queue, &self.buffer[..count]);
                        self.written += (count / channels) as u64;
                        self.buffer.clear();
                    }
                    self.next_file();
                    return Ok(Duration::ZERO);
                };
                let samples = if from == channels {
                    samples
                } else {
                    downmix(samples, from, channels, &mut mixed);
                    &mixed
                };
                match &mut self.stretch {
                    Some(stretch) => stretch.push(samples, &mut self.buffer),
                    None => self.buffer.extend_from_slice(samples),
                }
                if gain > 1.0 {
                    for sample in &mut self.buffer {
                        *sample = loud(*sample, gain);
                    }
                }
            }
            let count = self.buffer.len().min(queue.slots()) / channels * channels;
            push(queue, &self.buffer[..count]);
            self.written += (count / channels) as u64;
            self.buffer.drain(..count);
            if !self.buffer.is_empty() {
                if output.shared.skipping() {
                    // The old content is thrown away as soon as the output asks for more.
                    return Ok(Duration::from_millis(5));
                }
                self.failures = 0;
                // Full. Sleep until three quarters are played.
                let seconds = capacity as f64 / channels as f64 / f64::from(output.shared.rate);
                return Ok(Duration::from_secs_f64(seconds * 0.7));
            }
        }
    }

    fn open_output(&mut self, rate: u32, channels: usize, time: f64) {
        let (output, queue) = Output::new(rate, channels);
        output.set_active(true);
        let mut clock = lock(&self.clock);
        clock.marks.clear();
        clock.marks.push_back(Mark { frame: 0, time, speed: self.speed.into() });
        clock.output = Some(output.shared.clone());
        self.written = 0;
        self.output = Some(output);
        self.queue = Some(queue);
    }
}

fn push(queue: &mut Producer<f32>, samples: &[f32]) {
    if let Ok(chunk) = queue.write_chunk_uninit(samples.len()) {
        chunk.fill_from_iter(samples.iter().copied());
    }
}

/// Amplifies, and bends what would be too loud instead of cutting it off.
fn loud(sample: f32, gain: f32) -> f32 {
    const KNEE: f32 = 0.7;
    let value = sample * gain;
    let above = value.abs() - KNEE;
    if gain <= 1.0 || above <= 0.0 {
        return value;
    }
    let room = 1.0 - KNEE;
    (KNEE + room * above / (above + room)).copysign(value)
}

/// More than two channels become two: the front pair, and the others a little quieter on both sides.
fn downmix(samples: &[f32], from: usize, to: usize, mixed: &mut Vec<f32>) {
    mixed.clear();
    for frame in samples.chunks_exact(from.max(1)) {
        let rest = frame.iter().skip(2).sum::<f32>() * 0.5;
        let left = frame.first().copied().unwrap_or_default();
        let right = frame.get(1).copied().unwrap_or(left);
        if to == 1 {
            mixed.push((left + right) * 0.5 + rest);
        } else {
            mixed.extend([left + rest, right + rest]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(lengths: &[u64]) -> Vec<Part> {
        lengths.iter().map(|duration| Part { path: PathBuf::new(), duration: *duration }).collect()
    }

    #[test]
    fn places_in_files() {
        let parts = parts(&[1000, 2000, 500]);
        assert_eq!(locate(&parts, 0), (0, 0));
        assert_eq!(locate(&parts, 999), (0, 999));
        assert_eq!(locate(&parts, 1000), (1, 0));
        assert_eq!(locate(&parts, 3400), (2, 400));
        assert_eq!(locate(&parts, 9999), (2, 500));
        assert_eq!(locate(&[], 5), (0, 0));
        assert_eq!(start_of(&parts, 2), 3000);
    }

    #[test]
    fn the_clock_follows_the_output() {
        let shared = Arc::new(Shared::new(1000, 1));
        let mark = |frame, time, speed| Mark { frame, time, speed };
        let marks = [mark(0, 5000.0, 1.0), mark(400, 5400.0, 2.0), mark(900, 60_000.0, 1.0)].into();
        let mut clock = Clock { output: Some(shared.clone()), marks, time: 0.0 };
        assert_eq!(clock.now() as u64, 5000);
        shared.skip_to(400);
        assert_eq!(clock.now() as u64, 5400);
        shared.skip_to(500);
        assert_eq!(clock.now() as u64, 5600);
        shared.skip_to(950);
        assert_eq!(clock.now() as u64, 60_050);
    }

    #[test]
    fn a_boost_stays_in_range() {
        assert_eq!(loud(0.5, 1.0), 0.5);
        assert!((loud(0.1, 2.0) - 0.2).abs() < 1e-6);
        let gain = 4.0;
        let mut last = -1.0;
        for step in -100..=100 {
            let value = loud(step as f32 / 100.0, gain);
            assert!(value > last && value.abs() < 1.0);
            last = value;
        }
    }

    #[test]
    fn channels_are_mixed() {
        let mut mixed = Vec::new();
        downmix(&[0.1, 0.2, 0.2, 0.0], 4, 2, &mut mixed);
        assert_eq!(mixed, [0.2, 0.3]);
        downmix(&[0.5], 1, 2, &mut mixed);
        assert_eq!(mixed, [0.5, 0.5]);
    }
}
