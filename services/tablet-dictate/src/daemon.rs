//! The service: one dictation at a time, for one client. systemd starts it when somebody connects, and it ends itself when
//! nobody has dictated for a while.
//!
//! Lines from a client: "start" (for the keyboard: the recording ends when the client goes away), "start alone", "stop",
//! "cancel", "resume N" (N pieces have arrived), "left" (text
//! that a client before has left), "got N" (N pieces are typed). Lines to it: "started", "final N TEXT" (N
//! counts from 1), "live TEXT", "end ok|silent|cancelled|busy|microphone|failed|nothing".
use crate::{capture::Capture, media::Media, spool};
use std::{
    io::{BufRead, BufReader, Write},
    os::{
        fd::{FromRawFd, OwnedFd},
        unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
    },
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};

/// Nobody has spoken for so long: the recording was forgotten
const FORGOTTEN: Duration = Duration::from_secs(600);
/// Times that the model may fail at the same place
const TRIES: u32 = 3;

pub fn socket() -> PathBuf {
    spool::runtime().join("tablet-dictate.sock")
}

enum Event {
    Client(u64, UnixStream),
    Line(u64, String),
    Gone(u64),
    /// From the recording with this number
    Sound(u64, Option<u64>),
    Said(u64, String),
    WorkerGone(u64),
}

struct Worker {
    id: u64,
    child: Child,
    input: ChildStdin,
}

impl Drop for Worker {
    fn drop(&mut self) {
        _ = self.child.kill();
        _ = self.child.wait();
    }
}

#[derive(Default)]
struct Session {
    capture: Option<Capture>,
    /// Number of the recording
    id: u64,
    /// Number of the dictation, which the lines from the model carry
    number: u64,
    client: Option<u64>,
    /// Goes on without a client
    alone: bool,
    stopping: bool,
    /// The recording is over
    complete: bool,
    /// Samples
    total: u64,
    pieces: Vec<String>,
    live: String,
    /// How it has ended
    over: Option<&'static str>,
    tries: u32,
    active: Option<Instant>,
}

struct Daemon {
    dir: PathBuf,
    media: Media,
    events: Sender<Event>,
    clients: Vec<(u64, UnixStream)>,
    worker: Option<Worker>,
    session: Option<Session>,
    ids: u64,
}

impl Daemon {
    fn next(&mut self) -> u64 {
        self.ids += 1;
        self.ids
    }

    fn send(&mut self, client: Option<u64>, line: &str) {
        if let Some((_, stream)) = self.clients.iter_mut().find(|(id, _)| Some(*id) == client) {
            // A client that does not read is not worth waiting for: it can ask again
            if writeln!(stream, "{line}").is_err() {
                _ = stream.shutdown(std::net::Shutdown::Both);
            }
        }
    }

    fn say(&mut self, line: &str) {
        let client = self.session.as_ref().and_then(|session| session.client);
        self.send(client, line);
    }

    /// Tell the process with the model, which is started if there is none
    fn order(&mut self, line: &str) {
        if self.worker.is_none() {
            let id = self.next();
            match self.start_worker(id) {
                Ok(worker) => self.worker = Some(worker),
                Err(err) => {
                    eprintln!("cannot start: {err}");
                    _ = self.events.send(Event::WorkerGone(0));
                    return;
                }
            }
            if self.session.as_ref().is_some_and(|session| session.over.is_none()) && !line.starts_with("begin") {
                self.catch_up();
                return;
            }
        }
        if let Some(worker) = &mut self.worker {
            // If it is gone, its end is about to be reported
            _ = writeln!(worker.input, "{line}");
        }
    }

    fn begin(&mut self) {
        let number = self.session.as_ref().map_or(0, |session| session.number);
        self.order(&format!("begin {number}"));
    }

    /// Tell a new process everything
    fn catch_up(&mut self) {
        self.begin();
        if let Some(session) = &self.session {
            let order = format!("{} {}", if session.complete { "end" } else { "to" }, session.total);
            self.order(&order);
        }
    }

    fn start_worker(&self, id: u64) -> std::io::Result<Worker> {
        let mut child = Command::new(std::env::current_exe()?).arg("worker").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else { unreachable!("both are piped") };
        let events = self.events.clone();
        thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                _ = events.send(Event::Said(id, line));
            }
            _ = events.send(Event::WorkerGone(id));
        });
        Ok(Worker { id, child, input })
    }

    fn record(&mut self, total: u64) {
        let (id, events) = (self.next(), self.events.clone());
        spool::set_recording(&self.dir, true);
        let capture = Capture::start(&self.dir, total, self.media.clone(), move |total| _ = events.send(Event::Sound(id, total)));
        if let Some(session) = &mut self.session {
            (session.capture, session.id, session.active) = (Some(capture), id, Some(Instant::now()));
        }
    }

    fn stop(&mut self) {
        if let Some(session) = &mut self.session
            && !session.stopping
        {
            session.stopping = true;
            if let Some(capture) = &session.capture {
                capture.stop();
            }
        }
    }

    /// Forget the dictation with everything that belongs to it
    fn drop_session(&mut self) {
        if let Some(session) = self.session.take() {
            if let Some(capture) = session.capture {
                capture.abort();
            }
            if session.over.is_none() && self.worker.is_some() {
                self.order("drop");
            }
        }
        spool::wipe(&self.dir);
    }

    fn over(&mut self, how: &'static str) {
        spool::set_recording(&self.dir, false);
        if let Some(session) = &mut self.session {
            session.over = Some(how);
            session.active = Some(Instant::now());
        }
        self.say(&format!("end {how}"));
        // Nothing to fetch
        if self.session.as_ref().is_some_and(|session| session.pieces.is_empty()) {
            self.drop_session();
        }
    }

    /// Send the pieces after the first `from` and how it stands
    fn repeat(&mut self, from: usize) {
        let Some(session) = &self.session else { return };
        let mut lines: Vec<String> =
            session.pieces.iter().enumerate().skip(from).map(|(index, piece)| format!("final {} {piece}", index + 1)).collect();
        match session.over {
            Some(how) => lines.push(format!("end {how}")),
            None if !session.live.is_empty() => lines.push(format!("live {}", session.live)),
            None => {}
        }
        for line in lines {
            self.say(&line);
        }
    }

    fn client_said(&mut self, client: u64, line: &str) {
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        let mine = self.session.as_ref().is_some_and(|session| session.client == Some(client));
        match word {
            "start" => {
                if self.session.as_ref().is_some_and(|session| session.over.is_none()) {
                    self.send(Some(client), "end busy");
                    return;
                }
                self.drop_session();
                if let Err(err) = spool::prepare(&self.dir) {
                    eprintln!("cannot use {}: {err}", self.dir.display());
                    self.send(Some(client), "end failed");
                    return;
                }
                spool::wipe(&self.dir);
                let number = self.next();
                self.session = Some(Session { client: Some(client), alone: rest == "alone", number, ..Session::default() });
                self.record(0);
                self.begin();
            }
            // The text of a client that has ended. It leaves a recording alone that somebody started without the keyboard.
            "left" if self.session.as_ref().is_some_and(|session| session.alone && !session.stopping) => {
                self.send(Some(client), "end nothing");
            }
            "stop" | "resume" | "left" => {
                if self.session.is_none() {
                    self.restore(word == "resume");
                }
                match &mut self.session {
                    // Somebody else has it
                    Some(session) if session.client.is_some() && !mine => self.send(Some(client), "end busy"),
                    Some(session) => {
                        session.client = Some(client);
                        if !mine {
                            if word == "resume" {
                                session.alone = false;
                            }
                            self.repeat(rest.parse().unwrap_or(0));
                        }
                        if word != "resume" {
                            self.stop();
                        }
                    }
                    None => self.send(Some(client), "end nothing"),
                }
            }
            "cancel" => {
                if mine || self.session.as_ref().is_none_or(|session| session.client.is_none()) {
                    self.drop_session();
                }
                self.send(Some(client), "end cancelled");
            }
            "got" if mine => {
                let all = |session: &Session| session.over.is_some() && rest.parse().is_ok_and(|n: usize| n >= session.pieces.len());
                if self.session.as_ref().is_some_and(all) {
                    self.drop_session();
                }
            }
            _ => {}
        }
    }

    /// Go on with what a service that ended has left, and with its recording if that is wanted
    fn restore(&mut self, record: bool) {
        let text = spool::text(&self.dir);
        let total = spool::total(&self.dir);
        let left = spool::was_recording(&self.dir);
        let recording = left && record;
        if !left && text.pieces.is_empty() && total == 0 {
            return;
        }
        let number = self.next();
        self.session = Some(Session { number, total, complete: !recording, stopping: !recording, pieces: text.pieces, ..Session::default() });
        if recording {
            self.record(total);
        }
        self.catch_up();
    }

    fn worker_said(&mut self, line: &str) {
        let Some((number, line)) = line.split_once(' ') else { return };
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        // The rest of a dictation that was cancelled is not for the next one
        let current = |session: &&mut Session| session.over.is_none() && number.parse() == Ok(session.number);
        let Some(session) = self.session.as_mut().filter(current) else { return };
        match word {
            "piece" => {
                let Some((mark, piece)) = spool::parse_piece(rest) else { return };
                if let Err(err) = spool::keep(&self.dir, piece, mark) {
                    eprintln!("cannot keep the text: {err}");
                }
                spool::forget(&self.dir, mark.from);
                session.pieces.push(piece.to_string());
                session.tries = 0;
                session.active = Some(Instant::now());
                let line = format!("final {} {piece}", session.pieces.len());
                self.say(&line);
            }
            "live" => {
                session.live = rest.to_string();
                session.active = Some(Instant::now());
                self.say(line);
            }
            "over" => {
                let how = if session.pieces.is_empty() { "silent" } else { "ok" };
                self.over(how);
            }
            _ => {}
        }
    }

    fn worker_gone(&mut self) {
        self.worker = None;
        let Some(session) = self.session.as_mut().filter(|session| session.over.is_none()) else { return };
        session.tries += 1;
        eprintln!("the process with the model has ended, {} in a row", session.tries);
        if session.tries >= TRIES {
            if let Some(capture) = session.capture.take() {
                capture.abort();
            }
            self.over("failed");
        } else {
            self.catch_up();
        }
    }

    fn sound(&mut self, id: u64, total: Option<u64>) {
        let Some(session) = self.session.as_mut().filter(|session| session.id == id && !session.complete) else { return };
        if let Some(total) = total {
            let first = session.total == 0;
            session.total = total;
            if session.over.is_none() {
                if first {
                    self.say("started");
                }
                self.order(&format!("to {total}"));
            }
            let forgotten = |session: &Session| session.active.is_some_and(|active| active.elapsed() > FORGOTTEN);
            if self.session.as_ref().is_some_and(forgotten) {
                self.stop();
            }
            return;
        }
        session.complete = true;
        session.capture = None;
        spool::set_recording(&self.dir, false);
        if session.over.is_some() {
        } else if session.total == 0 && !session.stopping {
            self.over("microphone");
            if self.worker.is_some() {
                self.order("drop");
            }
        } else {
            let order = format!("end {}", session.total);
            self.order(&order);
        }
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Client(id, stream) => self.clients.push((id, stream)),
            Event::Line(id, line) => self.client_said(id, &line),
            Event::Gone(id) => {
                self.clients.retain(|(client, _)| *client != id);
                if let Some(session) = self.session.as_mut().filter(|session| session.client == Some(id)) {
                    session.client = None;
                    if !session.alone {
                        // Nobody shows any more that it listens. What was said is kept.
                        self.stop();
                    }
                }
            }
            Event::Sound(id, total) => self.sound(id, total),
            Event::Said(id, line) if self.worker.as_ref().is_some_and(|worker| worker.id == id) => self.worker_said(&line),
            Event::WorkerGone(id) if id == 0 || self.worker.as_ref().is_some_and(|worker| worker.id == id) => self.worker_gone(),
            Event::Said(..) | Event::WorkerGone(_) => {}
        }
    }
}

fn listener() -> std::io::Result<UnixListener> {
    let given = std::env::var("LISTEN_PID").is_ok_and(|pid| pid == std::process::id().to_string())
        && std::env::var("LISTEN_FDS").is_ok_and(|count| count == "1");
    if given {
        // SAFETY: systemd gives the socket as descriptor 3, and nothing else uses it
        return Ok(UnixListener::from(unsafe { OwnedFd::from_raw_fd(3) }));
    }
    let path = socket();
    if UnixStream::connect(&path).is_ok() {
        return Err(std::io::Error::other("it runs already"));
    }
    _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

pub fn run() -> Result<(), String> {
    let listener = listener().map_err(|e| format!("cannot listen: {e}"))?;
    let keep = std::env::var("DICTATE_KEEP").ok().and_then(|text| text.parse().ok()).unwrap_or(180);
    let keep = Duration::from_secs(keep);
    let (events, inbox) = mpsc::channel();
    let accepted = events.clone();
    thread::spawn(move || {
        for (id, stream) in (1 << 32..).zip(listener.incoming().map_while(Result::ok)) {
            let Ok(reader) = stream.try_clone() else { continue };
            // Longer than any piece of text takes. Without it, a stopped client would stop the service.
            _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
            let events = accepted.clone();
            _ = events.send(Event::Client(id, stream));
            thread::spawn(move || {
                for line in BufReader::new(reader).lines().map_while(Result::ok) {
                    _ = events.send(Event::Line(id, line));
                }
                _ = events.send(Event::Gone(id));
            });
        }
    });
    let media = Media::new(&spool::dir());
    media.after_crash();
    let mut daemon = Daemon { dir: spool::dir(), media, events, clients: Vec::new(), worker: None, session: None, ids: 0 };
    let mut used = Instant::now();
    loop {
        let busy = daemon.session.as_ref().is_some_and(|session| session.over.is_none());
        let event = if busy {
            inbox.recv_timeout(Duration::from_secs(30))
        } else {
            inbox.recv_timeout((used + keep).saturating_duration_since(Instant::now()))
        };
        match event {
            Ok(event) => {
                if busy || matches!(event, Event::Line(..)) {
                    used = Instant::now();
                }
                daemon.handle(event);
            }
            Err(RecvTimeoutError::Timeout) if busy => {}
            // The text that nobody has fetched stays in the spool
            Err(_) => return Ok(()),
        }
    }
}
