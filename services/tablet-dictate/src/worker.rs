//! The process that holds the model. It takes the sound from the spool and says what it heard. It is the large one, so it is
//! the one that ends when something goes wrong; the next one goes on after the last piece of text.
//!
//! Lines it gets: "begin NUMBER" (at the mark in the spool), "to N" (samples that are there), "end N", "drop". It says
//! "piece FROM DONE CONTEXT TEXT", "live TEXT" and "over", each after the number of the dictation.
use crate::{
    engine::{BLOCK, Engine, Mark, Output, RATE, ends_sentence},
    sherpa::Sherpa,
    spool,
};
use std::{
    io::{BufRead, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub fn root() -> PathBuf {
    std::env::var_os("DICTATE_ROOT").map_or_else(|| "/opt/parakeet".into(), PathBuf::from)
}

pub fn model() -> String {
    std::env::var("DICTATE_MODEL").unwrap_or_else(|_| "small".into())
}

fn number(name: &str, default: i32) -> i32 {
    std::env::var(name).ok().and_then(|text| text.parse().ok()).unwrap_or(default)
}

/// Ask the scheduler for a fast core. The threads of the library take this over, and it ends with the process.
fn hurry() {
    #[repr(C)]
    struct Attr {
        size: u32,
        policy: u32,
        flags: u64,
        nice: i32,
        priority: u32,
        runtime: u64,
        deadline: u64,
        period: u64,
        util_min: u32,
        util_max: u32,
    }
    const KEEP_POLICY: u64 = 0x08;
    const KEEP_PARAMS: u64 = 0x10;
    const UTIL_MIN: u64 = 0x20;
    let attr = Attr {
        size: size_of::<Attr>() as u32,
        policy: 0,
        flags: KEEP_POLICY | KEEP_PARAMS | UTIL_MIN,
        nice: 0,
        priority: 0,
        runtime: 0,
        deadline: 0,
        period: 0,
        // Of 1024. A slow core of this tablet reaches 440, so this asks for a fast one.
        util_min: number("DICTATE_CLAMP", 640) as u32,
        util_max: 0,
    };
    // SAFETY: the structure has the size that it tells. Failing changes nothing.
    unsafe { libc::syscall(libc::SYS_sched_setattr, 0, &raw const attr, 0) };
}

fn load() -> Result<Sherpa, String> {
    hurry();
    Sherpa::load(&root(), &model(), number("DICTATE_THREADS", 2))
}

/// The state of one dictation
struct Job {
    number: u64,
    engine: Engine,
    /// Place of the next sample
    at: u64,
}

impl Job {
    fn new(dir: &Path, number: u64) -> Self {
        let text = spool::text(dir);
        let over = text.pieces.last().is_none_or(|piece| ends_sentence(piece));
        Self { number, engine: Engine::new(text.mark, over), at: text.mark.from }
    }
}

fn say(line: &str) {
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
        // Nobody listens any more
        std::process::exit(0);
    }
}

fn tell(number: u64, output: &Output) {
    for piece in &output.pieces {
        let Mark { from, done, context } = piece.mark;
        say(&format!("{number} piece {from} {done} {context} {}", spool::one_line(&piece.text)));
    }
    if let Some(live) = &output.live {
        say(&format!("{number} live {}", spool::one_line(live)));
    }
}

pub fn run() -> Result<(), String> {
    let dir = spool::dir();
    let (sender, lines) = mpsc::channel();
    thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                return;
            }
        }
        // Also in the middle of the work
        std::process::exit(0);
    });
    let mut model = load()?;
    let mut job: Option<Job> = None;
    let (mut to, mut end) = (0, None);
    let mut block = [0.0; BLOCK];
    loop {
        let ready = job.as_ref().is_some_and(|job| job.at + BLOCK as u64 <= to || end.is_some());
        let line = if ready { lines.try_recv().ok() } else { Some(lines.recv().map_err(|e| e.to_string())?) };
        if let Some(line) = line {
            match line.split_once(' ').unwrap_or((&line, "")) {
                ("begin", number) => (job, to, end) = (Some(Job::new(&dir, number.parse().unwrap_or(0))), 0, None),
                ("to", n) => to = n.parse().unwrap_or(to),
                ("end", n) => {
                    to = n.parse().unwrap_or(to);
                    end = Some(to);
                }
                _ => job = None,
            }
            continue;
        }
        let Some(now) = &mut job else { continue };
        if now.at + BLOCK as u64 <= to {
            spool::read(&dir, now.at, &mut block).map_err(|e| format!("cannot read the sound: {e}"))?;
            now.at += BLOCK as u64;
            let behind = end.is_some() || to - now.at > RATE as u64 * 3 / 2;
            let start = Instant::now();
            let output = now.engine.feed(&mut model, &block, behind);
            if output.live.is_some() {
                // At most a fifth of the time
                now.engine.set_live_every(start.elapsed().as_secs_f32() * 5.0);
            }
            tell(now.number, &output);
        } else {
            let rest = to.saturating_sub(now.at) as usize;
            block.fill(0.0);
            if rest > 0 {
                spool::read(&dir, now.at, &mut block[..rest]).map_err(|e| format!("cannot read the sound: {e}"))?;
                tell(now.number, &now.engine.feed(&mut model, &block, true));
            }
            tell(now.number, &now.engine.finish(&mut model));
            say(&format!("{} over", now.number));
            job = None;
        }
    }
}

/// Samples of a WAV file with one channel, 16 bits and 16 kHz
fn wav(path: &Path) -> Result<Vec<f32>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let bad = || format!("{}: only WAV files with one channel, 16 bits and 16000 Hz work", path.display());
    let u32_at = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if bytes.get(..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return Err(bad());
    }
    let (mut at, mut fits) = (12, false);
    while let (Some(name), Some(size)) = (bytes.get(at..at + 4), u32_at(at + 4)) {
        let body = at + 8;
        if name == b"fmt " {
            fits = bytes.get(body + 2..body + 4) == Some(&[1, 0])
                && u32_at(body + 4) == Some(RATE as u32)
                && bytes.get(body + 14..body + 16) == Some(&[16, 0]);
        } else if name == b"data" {
            let end = body.saturating_add(size as usize).min(bytes.len());
            let samples = bytes[body..end].chunks_exact(2).map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0);
            return if fits { Ok(samples.collect()) } else { Err(bad()) };
        }
        at = body.saturating_add(size as usize).saturating_add(size as usize % 2);
    }
    Err(bad())
}

/// The text of a file. With `times`, what it took is printed as well.
pub fn file(path: &Path, times: bool) -> Result<(), String> {
    let sound = wav(path)?;
    let start = Instant::now();
    let mut model = load()?;
    let loaded = start.elapsed();
    let mut engine = Engine::new(Mark::default(), true);
    let mut text: Vec<String> = Vec::new();
    let live = std::env::var_os("DICTATE_LIVE").is_some();
    let mut longest = Duration::ZERO;
    for chunk in sound.chunks(BLOCK) {
        let mut block = [0.0; BLOCK];
        block[..chunk.len()].copy_from_slice(chunk);
        let now = Instant::now();
        let output = engine.feed(&mut model, &block, !live);
        longest = longest.max(now.elapsed());
        text.extend(output.pieces.into_iter().map(|piece| piece.text));
    }
    let now = Instant::now();
    text.extend(engine.finish(&mut model).pieces.into_iter().map(|piece| piece.text));
    if times {
        // SAFETY: a structure of numbers, filled by the call
        let usage = unsafe {
            let mut usage = std::mem::zeroed::<libc::rusage>();
            libc::getrusage(libc::RUSAGE_SELF, &mut usage);
            usage
        };
        eprintln!(
            "sound {:.1} s, loading {:.2} s, recognition {:.2} s, longest step {:.2} s, after the end {:.2} s, processor {} s, memory {} MB, {} pieces",
            sound.len() as f32 / RATE as f32,
            loaded.as_secs_f32(),
            (start.elapsed() - loaded).as_secs_f32(),
            longest.as_secs_f32(),
            now.elapsed().as_secs_f32(),
            usage.ru_utime.tv_sec + usage.ru_stime.tv_sec,
            usage.ru_maxrss / 1024,
            text.len()
        );
    }
    println!("{}", text.join(" "));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_the_right_wav_files() {
        let path = std::env::temp_dir().join(format!("dictate-wav-{}", std::process::id()));
        let mut bytes = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0LIST\x03\0\0\0abc\0data\x04\0\0\0\0\x40\0\xc0".to_vec();
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(wav(&path).unwrap(), [0.5, -0.5]);
        bytes[22] = 2;
        std::fs::write(&path, &bytes).unwrap();
        assert!(wav(&path).is_err());
        std::fs::write(&path, &bytes[..30]).unwrap();
        assert!(wav(&path).is_err());
        std::fs::remove_file(&path).unwrap();
    }
}
