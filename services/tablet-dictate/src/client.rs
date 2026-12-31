//! The commands that talk to the service
use crate::{daemon::socket, spool};
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::{net::UnixStream, process::CommandExt},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

fn connect() -> Option<UnixStream> {
    if let Ok(stream) = UnixStream::connect(socket()) {
        return Some(stream);
    }
    // Without systemd's socket
    let program = std::env::current_exe().ok()?;
    let service = Command::new(program).arg("serve").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn();
    if let Ok(mut service) = service {
        thread::spawn(move || service.wait());
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        thread::sleep(Duration::from_millis(15));
        if let Ok(stream) = UnixStream::connect(socket()) {
            return Some(stream);
        }
    }
    None
}

/// Send one command and return what `done` makes of the answers. Fails when the service is gone.
fn ask<T>(command: &str, mut done: impl FnMut(&str, &mut UnixStream) -> Option<T>) -> Option<T> {
    let mut stream = connect()?;
    writeln!(stream, "{command}").ok()?;
    let lines = BufReader::new(stream.try_clone().ok()?).lines();
    lines.map_while(Result::ok).find_map(|line| done(&line, &mut stream))
}

pub fn start() -> bool {
    ask("start alone", |line, _| match line {
        "started" => Some(true),
        _ if line.starts_with("end") => Some(false),
        _ => None,
    })
    .unwrap_or(false)
}

pub fn cancel() -> bool {
    ask("cancel", |line, _| line.starts_with("end").then_some(())).is_some()
}

/// Stop the recording. `None` if there was none, otherwise its text.
pub fn stop() -> Option<String> {
    let mut pieces: Vec<String> = Vec::new();
    let mut heard = false;
    // Once more after a crash of the service
    for _ in 0..3 {
        let how = ask(if heard { "resume 0" } else { "stop" }, |line, stream| {
            heard = true;
            if let Some((_, piece)) = line.strip_prefix("final ").and_then(|rest| rest.split_once(' ')) {
                pieces.push(piece.to_string());
            }
            let how = line.strip_prefix("end ")?;
            _ = writeln!(stream, "got {}", pieces.len());
            Some(how.to_string())
        });
        match how.as_deref() {
            Some("nothing" | "busy") => return None,
            Some(_) => return Some(pieces.join(" ")),
            None => pieces.clear(),
        }
    }
    None
}

/// Connect a program, the keyboard, to the service through standard input and output. It gets the lines of the service and
/// answers with "stop", "cancel" and "got N". The end of the input stops the recording and keeps the text. When the service
/// crashes, this goes on with the next one, and the program does not notice.
pub fn talk(left: bool) {
    let stream: Arc<Mutex<Option<UnixStream>>> = Arc::default();
    let mut arrived = 0;
    let stopped = Arc::new(Mutex::new(false));
    let say = |line: &str| {
        let mut out = std::io::stdout().lock();
        // The end of the input tells when nobody reads any more
        _ = writeln!(out, "{line}").and_then(|()| out.flush());
    };
    let input = (stream.clone(), stopped.clone());
    let mut first = true;
    for attempt in 0..5 {
        if attempt > 0 {
            thread::sleep(Duration::from_millis(100 * attempt));
        }
        let Some(mut now) = connect() else { continue };
        let Ok(reader) = now.try_clone() else { continue };
        let command = match (first, left) {
            (true, false) => "start".to_string(),
            // It must not start to record again
            (true, true) => "left".to_string(),
            (false, _) => format!("resume {arrived}"),
        };
        if writeln!(now, "{command}").is_err() {
            continue;
        }
        {
            let mut shared = stream.lock().unwrap_or_else(|e| e.into_inner());
            // It was stopped while there was no service
            if *stopped.lock().unwrap_or_else(|e| e.into_inner()) {
                _ = writeln!(now, "stop");
            }
            *shared = Some(now);
        }
        if first {
            let (stream, stopped) = input.clone();
            thread::spawn(move || {
                for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                    let mut stream = stream.lock().unwrap_or_else(|e| e.into_inner());
                    if line == "stop" {
                        *stopped.lock().unwrap_or_else(|e| e.into_inner()) = true;
                    }
                    if let Some(stream) = &mut *stream {
                        _ = writeln!(stream, "{line}");
                    }
                }
                std::process::exit(0);
            });
        }
        first = false;
        for line in BufReader::new(reader).lines().map_while(Result::ok) {
            if line.starts_with("final ") {
                arrived += 1;
            }
            say(&line);
            if line.starts_with("end ") {
                // Until the program has said what it got
                loop {
                    thread::park();
                }
            }
        }
        *stream.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
    say("end failed");
}

/// Whether a dictation is left that nobody has fetched
pub fn is_left() -> bool {
    let dir = spool::dir();
    dir.join("text").exists() || spool::was_recording(&dir)
}
