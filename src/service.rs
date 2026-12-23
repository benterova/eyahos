// SPDX-License-Identifier: GPL-3.0-only

//! The player without a window: it plays, saves where the user is, answers the media controls of the desktop, and keeps
//! the tablet awake as long as something plays, and no longer.

use crate::audio::engine::{Engine, Event, Failure, MAX_BOOST, MAX_SPEED, MIN_SPEED, Part};
use crate::covers;
use crate::library::{Book, Library};
use crate::media::Chapter;
use crate::paths::{self, APP_ID, Dirs};
use crate::progress::Progress;
use crate::protocol::{BUS_NAME, Command, PATH, Sleep, State, chapter_at, chapter_range, chapter_title, now_ms};
use crate::settings::Settings;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use zbus::object_server::SignalEmitter;
use zbus::{ObjectPath, OwnedFd, Variant};

const SAVE: Duration = Duration::from_secs(15);
/// The program ends when nothing was played for so long. The place is saved, and the next command starts it again.
const IDLE: Duration = Duration::from_secs(30 * 60);
const FADE: Duration = Duration::from_secs(15);
const FADE_CHAPTER: Duration = Duration::from_secs(5);
const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
const MPRIS_NAME: &str = "org.mpris.MediaPlayer2.audiobooks";

enum Input {
    Command(Command),
    Engine(Event),
}

/// What the interfaces on the bus show
#[derive(Clone, Debug, Default)]
struct Shown {
    state: State,
    title: String,
    author: String,
    chapter: String,
    /// Start and end of the chapter
    range: (u64, u64),
    index: usize,
    count: usize,
    art: String,
}

type Shared = Arc<Mutex<Shown>>;

fn shown(shared: &Shared) -> Shown {
    shared.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

struct Own {
    shared: Shared,
    inputs: UnboundedSender<Input>,
}

#[zbus::interface(name = "io.github.cosmic_ext.Audiobooks.Player")]
impl Own {
    #[zbus(name = "Do")]
    fn run(&self, command: &str) -> zbus::fdo::Result<()> {
        let command = serde_json::from_str(command).map_err(|err| zbus::fdo::Error::InvalidArgs(err.to_string()))?;
        let _ = self.inputs.send(Input::Command(command));
        Ok(())
    }

    fn state(&self) -> String {
        serde_json::to_string(&shown(&self.shared).state).unwrap_or_default()
    }

    #[zbus(signal)]
    async fn changed(emitter: &SignalEmitter<'_>, state: &str) -> zbus::Result<()>;
}

struct Root {
    inputs: UnboundedSender<Input>,
}

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {
        raise();
    }

    fn quit(&self) {
        let _ = self.inputs.send(Input::Command(Command::Stop));
    }

    #[zbus(property)]
    fn can_quit(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn identity(&self) -> &str {
        "Audiobooks"
    }

    #[zbus(property)]
    fn desktop_entry(&self) -> &str {
        APP_ID
    }

    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }
}

/// Opens the window, or brings it to the front. It must not end together with this program.
fn raise() {
    let program = std::env::current_exe().ok().map(|path| path.with_file_name("audiobooks")).filter(|path| path.exists()).unwrap_or_else(|| "audiobooks".into());
    std::thread::spawn(move || {
        let unit = std::process::Command::new("systemd-run").args(["--user", "--collect", "--quiet", "--"]).arg(&program).status();
        if !unit.is_ok_and(|status| status.success())
            && let Err(err) = std::process::Command::new(&program).status()
        {
            tracing::error!("cannot open the window: {err}");
        }
    });
}

struct Mpris {
    shared: Shared,
    inputs: UnboundedSender<Input>,
}

impl Mpris {
    fn send(&self, command: Command) {
        let _ = self.inputs.send(Input::Command(command));
    }
}

fn track(shown: &Shown) -> String {
    if shown.state.book.is_empty() {
        return "/org/mpris/MediaPlayer2/TrackList/NoTrack".into();
    }
    format!("/io/github/cosmic_ext/Audiobooks/book_{}/{}", shown.state.book, shown.index)
}

/// Positions are those in the chapter. A bar for a whole book would jump by minutes under a finger.
#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Mpris {
    fn next(&self) {
        self.send(Command::NextChapter);
    }

    fn previous(&self) {
        self.send(Command::PreviousChapter);
    }

    fn pause(&self) {
        self.send(Command::Pause);
    }

    fn play_pause(&self) {
        self.send(Command::Toggle);
    }

    fn stop(&self) {
        self.send(Command::Stop);
    }

    fn play(&self) {
        self.send(Command::Play);
    }

    fn seek(&self, offset: i64) {
        self.send(Command::Skip(offset / 1000));
    }

    fn set_position(&self, id: ObjectPath<'_>, position: i64) {
        let shown = shown(&self.shared);
        let length = (shown.range.1 - shown.range.0) as i64;
        if id.as_str() == track(&shown) && (0..=length).contains(&(position / 1000)) {
            self.send(Command::Seek(shown.range.0 + (position / 1000) as u64));
        }
    }

    fn open_uri(&self, _uri: &str) -> zbus::fdo::Result<()> {
        Err(zbus::fdo::Error::NotSupported("Books are opened in the window.".into()))
    }

    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> &str {
        let state = shown(&self.shared).state;
        match (state.playing, state.book.is_empty()) {
            (true, _) => "Playing",
            (false, false) => "Paused",
            (false, true) => "Stopped",
        }
    }

    #[zbus(property)]
    fn rate(&self) -> f64 {
        shown(&self.shared).state.speed.into()
    }

    #[zbus(property)]
    fn set_rate(&self, rate: f64) {
        if rate == 0.0 {
            self.send(Command::Pause);
        } else if rate.is_finite() {
            self.send(Command::Speed(rate as f32));
        }
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<&str, Variant<'_>> {
        let shown = shown(&self.shared);
        let mut map = HashMap::new();
        if let Ok(id) = ObjectPath::try_from(track(&shown)) {
            map.insert("mpris:trackid", Variant::from(id));
        }
        if !shown.state.book.is_empty() {
            map.insert("mpris:length", Variant::from(((shown.range.1 - shown.range.0) * 1000) as i64));
            map.insert("xesam:title", Variant::from(shown.title));
            map.insert("xesam:album", Variant::from(shown.chapter));
            map.insert("xesam:trackNumber", Variant::from(shown.index as i32 + 1));
            if !shown.author.is_empty() {
                map.insert("xesam:artist", Variant::from(vec![shown.author]));
            }
            if !shown.art.is_empty() {
                map.insert("mpris:artUrl", Variant::from(shown.art));
            }
        }
        map
    }

    #[zbus(property)]
    fn volume(&self) -> f64 {
        1.0
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        let shown = shown(&self.shared);
        let position = shown.state.position_at(now_ms()).clamp(shown.range.0, shown.range.1);
        ((position - shown.range.0) * 1000) as i64
    }

    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        MIN_SPEED.into()
    }

    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        MAX_SPEED.into()
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        let shown = shown(&self.shared);
        shown.index + 1 < shown.count
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        !shown(&self.shared).state.book.is_empty()
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        !shown(&self.shared).state.book.is_empty()
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        !shown(&self.shared).state.book.is_empty()
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        !shown(&self.shared).state.book.is_empty()
    }

    #[zbus(property(emits_changed_signal = "const"))]
    fn can_control(&self) -> bool {
        true
    }
}

/// How far to go back after a pause of some seconds
#[must_use]
pub fn rewind_after(pause: u64) -> u64 {
    match pause {
        0..10 => 0,
        10..120 => 3_000,
        120..3600 => 8_000,
        3600..86_400 => 15_000,
        _ => 25_000,
    }
}

struct Loaded {
    book: Book,
    parts: Arc<[Part]>,
    chapters: Vec<Chapter>,
    progress: Progress,
    art: String,
}

struct Player {
    dirs: Dirs,
    engine: Engine,
    loaded: Option<Loaded>,
    playing: bool,
    /// Where the user went a moment ago. The engine needs some time to get there.
    asked: Option<(u64, Instant)>,
    saved: Instant,
    /// When something was played or asked for the last time
    used: Instant,
    sleep: Option<Sleep>,
    /// Time left on the sleep timer, and since when it runs
    left: Duration,
    since: Option<Instant>,
    fading: bool,
    trouble: Option<Failure>,
    ended: bool,
}

impl Player {
    fn position(&self) -> u64 {
        match self.asked {
            Some((position, when)) if when.elapsed() < Duration::from_millis(400) => position,
            _ => self.engine.position(),
        }
    }

    fn duration(&self) -> u64 {
        self.loaded.as_ref().map_or(0, |loaded| loaded.progress.duration)
    }

    fn chapter(&self) -> (usize, u64, u64) {
        let Some(loaded) = &self.loaded else { return (0, 0, 0) };
        let index = chapter_at(&loaded.chapters, self.position());
        let (start, end) = chapter_range(&loaded.chapters, index, loaded.progress.duration);
        (index, start, end)
    }

    fn sleep_left(&self) -> Duration {
        let speed = self.loaded.as_ref().map_or(1.0, |loaded| loaded.progress.speed);
        match self.sleep {
            Some(Sleep::Minutes(_)) => self.left.saturating_sub(self.since.map_or(Duration::ZERO, |since| since.elapsed())),
            Some(Sleep::Chapter) => Duration::from_millis((self.chapter().2.saturating_sub(self.position()) as f32 / speed) as u64),
            None => Duration::ZERO,
        }
    }

    fn save(&mut self) {
        self.saved = Instant::now();
        let position = self.position();
        if let Some(loaded) = &mut self.loaded {
            loaded.progress.set_position(&loaded.parts, position);
            if let Err(err) = loaded.progress.save(&self.dirs, &loaded.book.id) {
                tracing::error!("the position could not be saved: {err}");
            }
        }
    }

    fn load(&mut self, id: &str) {
        let library = Library::load(&self.dirs);
        let Some(book) = library.book(id).cloned() else {
            tracing::warn!("there is no book {id}");
            return;
        };
        if self.loaded.is_some() {
            self.pause();
        }
        let parts: Arc<[Part]> = library.parts(&book).into();
        let mut progress = Progress::load(&self.dirs, id).unwrap_or_default();
        progress.position = progress.position_in(&parts);
        progress.duration = book.duration;
        let art = covers::place(&self.dirs, &book).large;
        let art = if art.exists() { file_url(&art) } else { String::new() };
        self.trouble = None;
        self.engine.load(parts.clone(), progress.position);
        self.engine.speed(progress.speed);
        self.engine.boost(progress.boost);
        self.asked = Some((progress.position, Instant::now()));
        self.loaded = Some(Loaded { chapters: library.chapters(&book), book, parts, progress, art });
    }

    /// Takes new names or a new cover without a break in the sound. Returns false if the files are not the same.
    fn refresh(&mut self) -> bool {
        let library = Library::load(&self.dirs);
        let Some(loaded) = &mut self.loaded else { return true };
        let Some(book) = library.book(&loaded.book.id).filter(|book| library.parts(book)[..] == loaded.parts[..]) else { return false };
        let art = covers::place(&self.dirs, book).large;
        loaded.art = if art.exists() { file_url(&art) } else { String::new() };
        loaded.book = book.clone();
        true
    }

    fn play(&mut self) {
        let rewind = Settings::load(&self.dirs).rewind;
        let position = self.position();
        let Some(loaded) = &mut self.loaded else { return };
        if self.playing {
            return;
        }
        let progress = &mut loaded.progress;
        let mut target = position;
        if progress.finished || position + 1000 >= progress.duration {
            progress.finished = false;
            target = 0;
        } else if rewind && progress.updated > 0 {
            let start = chapter_range(&loaded.chapters, chapter_at(&loaded.chapters, position), progress.duration).0;
            // Not back into the last chapter
            target = position.saturating_sub(rewind_after(paths::now().saturating_sub(progress.updated))).max(start);
        }
        if target != position {
            self.engine.seek(target);
            self.asked = Some((target, Instant::now()));
        }
        self.trouble = None;
        self.ended = false;
        self.engine.play();
        self.playing = true;
        self.since = Some(Instant::now());
        self.save();
    }

    fn pause(&mut self) {
        if !self.playing {
            return;
        }
        self.left = self.sleep_left();
        self.engine.pause();
        self.stopped();
    }

    /// The engine has stopped or will in a moment.
    fn stopped(&mut self) {
        self.playing = false;
        self.fading = false;
        self.since = None;
        self.used = Instant::now();
        self.save();
    }

    fn seek(&mut self, position: u64) {
        let position = position.min(self.duration());
        if self.loaded.is_none() {
            return;
        }
        self.engine.seek(position);
        self.asked = Some((position, Instant::now()));
        if let Some(loaded) = &mut self.loaded {
            loaded.progress.finished = false;
        }
        self.wake();
        self.save();
    }

    /// The user is awake: a fade that has begun is taken back.
    fn wake(&mut self) {
        if std::mem::take(&mut self.fading) {
            self.engine.loud();
            if let Some(Sleep::Minutes(minutes)) = self.sleep {
                self.start_sleep(minutes);
            }
        }
    }

    fn start_sleep(&mut self, minutes: u32) {
        self.left = Duration::from_secs(u64::from(minutes.clamp(1, 24 * 60)) * 60);
        self.since = self.playing.then(Instant::now);
    }

    /// Returns false when the program is to end.
    fn handle(&mut self, command: Command) -> bool {
        self.used = Instant::now();
        match command {
            Command::Load { book, play } => {
                if self.loaded.as_ref().is_none_or(|loaded| loaded.book.id != book) {
                    self.load(&book);
                }
                if play && self.loaded.as_ref().is_some_and(|loaded| loaded.book.id == book) {
                    self.play();
                }
            }
            Command::Reload if self.refresh() => {}
            Command::Reload => {
                if let Some(id) = self.loaded.as_ref().map(|loaded| loaded.book.id.clone()) {
                    let was_playing = self.playing;
                    self.save();
                    self.pause();
                    self.load(&id);
                    if was_playing {
                        self.play();
                    }
                }
            }
            Command::Play => self.play(),
            Command::Pause => self.pause(),
            Command::Toggle => {
                if self.playing {
                    self.pause();
                } else {
                    self.play();
                }
            }
            Command::Stop => {
                if self.playing {
                    self.pause();
                } else {
                    self.save();
                }
                self.engine.unload();
                self.loaded = None;
                return false;
            }
            Command::Seek(position) => self.seek(position),
            Command::Skip(by) => self.seek(self.position().saturating_add_signed(by)),
            Command::NextChapter => {
                let (_, _, end) = self.chapter();
                if end < self.duration() {
                    self.seek(end);
                }
            }
            Command::PreviousChapter => {
                let (index, start, _) = self.chapter();
                let again = self.position().saturating_sub(start) > 4000 || index == 0;
                let before = self.loaded.as_ref().and_then(|loaded| loaded.chapters.get(index.saturating_sub(1))).map_or(0, |chapter| chapter.start);
                self.seek(if again { start } else { before });
            }
            Command::Speed(speed) if speed.is_finite() => {
                let speed = (speed.clamp(MIN_SPEED, MAX_SPEED) * 20.0).round() / 20.0;
                let position = self.position();
                if let Some(loaded) = &mut self.loaded {
                    loaded.progress.speed = speed;
                    self.engine.speed(speed);
                    self.asked = Some((position, Instant::now()));
                    self.save();
                }
            }
            Command::Boost(boost) if boost.is_finite() => {
                let position = self.position();
                if let Some(loaded) = &mut self.loaded {
                    loaded.progress.boost = boost.clamp(0.0, MAX_BOOST);
                    self.engine.boost(loaded.progress.boost);
                    self.asked = Some((position, Instant::now()));
                    self.save();
                }
            }
            Command::Speed(_) | Command::Boost(_) => {}
            Command::Sleep(sleep) => {
                if std::mem::take(&mut self.fading) {
                    self.engine.loud();
                }
                self.sleep = sleep;
                if let Some(Sleep::Minutes(minutes)) = sleep {
                    self.start_sleep(minutes);
                }
            }
            Command::Finished(finished) => {
                if finished {
                    self.pause();
                }
                if let Some(loaded) = &mut self.loaded {
                    loaded.progress.finished = finished;
                    self.save();
                }
            }
        }
        true
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Ended => {
                if let Some(loaded) = &mut self.loaded {
                    loaded.progress.finished = true;
                }
                self.sleep = None;
                self.ended = true;
                self.asked = Some((self.duration(), Instant::now()));
                self.stopped();
            }
            Event::Faded => {
                if self.sleep == Some(Sleep::Chapter)
                    && let Some(loaded) = &self.loaded
                {
                    // The fade ends a moment before or after the chapter. Go on exactly where the next one begins.
                    let position = self.position();
                    let near = loaded.chapters.iter().map(|chapter| chapter.start).min_by_key(|start| start.abs_diff(position));
                    if let Some(start) = near.filter(|start| start.abs_diff(position) < 3000) {
                        self.engine.seek(start);
                        self.asked = Some((start, Instant::now()));
                    }
                }
                self.sleep = None;
                self.stopped();
            }
            Event::Skipped(path) => tracing::warn!("{} was left out", path.display()),
            Event::Failed(failure) => {
                self.trouble = Some(failure);
                self.stopped();
            }
        }
    }

    /// Does what is due, and returns when to look again. While nothing plays, that is only the end of the program.
    fn tick(&mut self) -> Duration {
        if !self.playing {
            return IDLE.saturating_sub(self.used.elapsed());
        }
        if self.saved.elapsed() >= SAVE {
            self.save();
        }
        let mut next = SAVE.saturating_sub(self.saved.elapsed());
        let speed = self.loaded.as_ref().map_or(1.0, |loaded| loaded.progress.speed);
        // The desktop is told when another chapter begins.
        let to_end = self.chapter().2.saturating_sub(self.position()) as f32 / speed;
        next = next.min(Duration::from_millis(to_end as u64 + 30));
        if self.sleep.is_some() && !self.fading {
            let fade = if self.sleep == Some(Sleep::Chapter) { FADE_CHAPTER } else { FADE };
            let left = self.sleep_left();
            if left <= fade {
                self.engine.fade(left.max(Duration::from_millis(300)).as_secs_f32());
                self.fading = true;
            } else {
                next = next.min(left - fade);
            }
        }
        next.max(Duration::from_millis(20))
    }

    fn show(&self) -> Shown {
        let Some(loaded) = &self.loaded else { return Shown::default() };
        let (index, start, end) = self.chapter();
        let state = State {
            book: loaded.book.id.clone(),
            playing: self.playing,
            position: self.position(),
            duration: loaded.progress.duration,
            speed: loaded.progress.speed,
            boost: loaded.progress.boost,
            finished: loaded.progress.finished,
            sleep: self.sleep,
            sleep_left: if self.playing { self.sleep_left().as_millis() as u64 } else { self.left.as_millis() as u64 },
            trouble: self.trouble.clone(),
            at: now_ms(),
        };
        Shown {
            state,
            title: loaded.book.title().to_owned(),
            author: loaded.book.author().to_owned(),
            chapter: chapter_title(&loaded.chapters, index),
            range: (start, end),
            index,
            count: loaded.chapters.len(),
            art: loaded.art.clone(),
        }
    }
}

fn file_url(path: &std::path::Path) -> String {
    let mut url = String::from("file://");
    for byte in path.as_os_str().as_encoded_bytes() {
        match byte {
            b'/' | b'-' | b'_' | b'.' | b'~' | b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' => url.push(char::from(*byte)),
            byte => url.push_str(&format!("%{byte:02X}")),
        }
    }
    url
}

#[zbus::proxy(interface = "org.freedesktop.login1.Manager", default_service = "org.freedesktop.login1", default_path = "/org/freedesktop/login1")]
trait Logind {
    fn inhibit(&self, what: &str, who: &str, why: &str, mode: &str) -> zbus::Result<OwnedFd>;
}

/// Keeps the tablet from sleeping. It ends when the file is closed, also after a crash.
async fn stay_awake() -> zbus::Result<OwnedFd> {
    let system = zbus::Connection::system().await?;
    // The screen may go off. Only the sleep of the whole tablet would stop the sound.
    LogindProxy::new(&system).await?.inhibit("sleep", "Audiobooks", "An audiobook is playing", "block").await
}

/// Runs until the user stops it, or nothing was played for a while.
pub async fn run(dirs: Dirs) -> Result<(), Box<dyn std::error::Error>> {
    let (inputs, mut receiver) = unbounded_channel();
    let events = inputs.clone();
    let engine = Engine::start(move |event| {
        let _ = events.send(Input::Engine(event));
    })?;
    let shared = Shared::default();
    let mut player = Player {
        dirs,
        engine,
        loaded: None,
        playing: false,
        asked: None,
        saved: Instant::now(),
        used: Instant::now(),
        sleep: None,
        left: Duration::ZERO,
        since: None,
        fading: false,
        trouble: None,
        ended: false,
    };
    let connection = zbus::connection::Builder::session()
        .serve_at(PATH, Own { shared: shared.clone(), inputs: inputs.clone() })
        .serve_at(MPRIS_PATH, Root { inputs: inputs.clone() })
        .serve_at(MPRIS_PATH, Mpris { shared: shared.clone(), inputs })
        .name(BUS_NAME)
        .build()
        .await?;
    let result = serve(&mut player, &mut receiver, &shared, &connection).await;
    // Whatever ends the program, the place is kept.
    if player.loaded.is_some() {
        player.engine.pause();
        player.save();
    }
    connection.graceful_shutdown().await;
    result
}

async fn serve(player: &mut Player, receiver: &mut UnboundedReceiver<Input>, shared: &Shared, connection: &zbus::Connection) -> Result<(), Box<dyn std::error::Error>> {
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
    let mut inhibitor: Option<OwnedFd> = None;
    let mut goes_on = true;
    let mut has_name = false;
    loop {
        let wait = player.tick();
        publish(player, shared, connection).await;
        // The desktop shows a player as soon as it has a name, so there is none without a book.
        if has_name != player.loaded.is_some() {
            has_name = !has_name;
            let result = if has_name { connection.request_name(MPRIS_NAME).await } else { connection.release_name(MPRIS_NAME).await.map(drop) };
            if let Err(err) = result {
                tracing::warn!("the media controls are not available: {err}");
            }
        }
        if player.playing && inhibitor.is_none() {
            inhibitor = stay_awake().await.inspect_err(|err| tracing::warn!("the tablet may fall asleep: {err}")).ok();
        } else if !player.playing {
            inhibitor = None;
        }
        if !goes_on || (!player.playing && wait.is_zero()) {
            return Ok(());
        }
        tokio::select! {
            input = receiver.recv() => match input {
                Some(Input::Command(command)) => goes_on = player.handle(command),
                Some(Input::Engine(event)) => player.event(event),
                None => return Ok(()),
            },
            () = tokio::time::sleep(wait) => {}
            _ = terminate.recv() => return Ok(()),
            _ = interrupt.recv() => return Ok(()),
        }
    }
}

/// Tells the window and the desktop what has changed.
async fn publish(player: &Player, shared: &Shared, connection: &zbus::Connection) {
    let new = player.show();
    let old = std::mem::replace(&mut *shared.lock().unwrap_or_else(PoisonError::into_inner), new.clone());
    let moved = old.state.differs(&new.state);
    let result: zbus::Result<()> = async {
        if moved {
            let own = connection.object_server().interface::<_, Own>(PATH).await?;
            Own::changed(own.signal_emitter(), &serde_json::to_string(&new.state).unwrap_or_default()).await?;
        }
        let interface = connection.object_server().interface::<_, Mpris>(MPRIS_PATH).await?;
        let (mpris, emitter) = (interface.get().await, interface.signal_emitter());
        let is_new = old.state.book != new.state.book;
        if is_new || (&old.title, &old.author, old.index, old.range, &old.art) != (&new.title, &new.author, new.index, new.range, &new.art) {
            mpris.metadata_changed(emitter).await?;
            mpris.can_go_next_changed(emitter).await?;
        }
        if is_new {
            mpris.can_go_previous_changed(emitter).await?;
            mpris.can_play_changed(emitter).await?;
            mpris.can_pause_changed(emitter).await?;
            mpris.can_seek_changed(emitter).await?;
        }
        if old.state.speed != new.state.speed {
            mpris.rate_changed(emitter).await?;
        }
        if is_new || old.state.playing != new.state.playing {
            mpris.playback_status_changed(emitter).await?;
        }
        if moved {
            Mpris::seeked(emitter, mpris.position()).await?;
        }
        Ok(())
    }
    .await;
    if let Err(err) = result {
        tracing::warn!("cannot tell the desktop: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longer_pauses_go_back_further() {
        let values = [0, 9, 30, 600, 7200, 1_000_000].map(rewind_after);
        assert!(values.is_sorted());
        assert_eq!(values[0], 0);
        assert_eq!(values[5], 25_000);
    }

    #[test]
    fn paths_as_addresses() {
        assert_eq!(file_url("/a b/ü.jpg".as_ref()), "file:///a%20b/%C3%BC.jpg");
    }
}
