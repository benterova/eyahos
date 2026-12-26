// SPDX-License-Identifier: GPL-3.0-only

//! The state behind the media card: the players, their covers, and the windows they play in.

use crate::apps::{self, App};
use crate::cover;
use crate::media::{Media, Players, Source};
use crate::mpris::{self, Command, Event};
use crate::player::Memory;
use crate::windows::Windows;
use cosmic::app::Task;
use cosmic::iced::widget::image::Handle;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::spawn_blocking;

/// How long to wait for the window of a player that was asked to show it.
const RAISE_LIMIT: Duration = Duration::from_millis(1500);
/// How long a player that starts waits for its cover before its card comes.
const COVER_LIMIT: Duration = Duration::from_millis(400);
/// Longer than a card needs to leave.
const LEAVE_TIME: Duration = Duration::from_millis(1200);

#[derive(Debug, Clone)]
pub enum Message {
    Player(Event),
    Apps(Vec<Arc<App>>),
    Windows(Option<Windows>),
    /// The cover of a player was read, with its number.
    Cover(String, u64, Option<Handle>),
    Toggle,
    Next,
    Previous,
    /// The heart: like the track, or not any more.
    Like,
    /// The finger moves the position, in seconds.
    Drag(u32),
    Dropped,
    /// The finger begins to pull the card aside.
    Grab,
    /// Show this player.
    Show(String),
    /// The next player waited long enough for its cover.
    Ready,
    /// The card of a player that is gone left the screen.
    Left(u64),
    /// A window may have come after a call to the player. Wait until this time.
    Raised(String, Instant),
}

/// Where a tap on the card leads.
pub enum Way {
    /// There is nothing to go to.
    None,
    Done(Task<Message>),
    Start(Arc<App>),
}

#[derive(Default)]
enum Follow {
    #[default]
    No,
    Starting,
    Yes(Windows),
    /// The compositor does not tell.
    Never,
}

struct Cover {
    path: PathBuf,
    /// Some players write every cover to the same file, so the path alone does not tell them apart.
    title: String,
    number: u64,
    handle: Option<Handle>,
    loading: bool,
}

/// What was on the card when its player went away, for the moment in which the next card replaces it.
pub struct Leaving {
    pub media: Media,
    cover: Option<Handle>,
    app: Option<Arc<App>>,
    number: u64,
}

#[derive(Default)]
pub struct Deck {
    pub players: Players,
    is_open: bool,
    questions: Option<UnboundedSender<String>>,
    bus: Option<zbus::Connection>,
    /// `None` until they are read. That happens when a player comes.
    apps: Option<Vec<Arc<App>>>,
    windows: Follow,
    memories: HashMap<String, Memory>,
    /// The application of each player.
    sources: HashMap<String, Arc<App>>,
    covers: HashMap<String, Cover>,
    cover_count: u64,
    leaving: Option<Leaving>,
    /// The position under the finger, in seconds.
    pub dragged: Option<u32>,
}

impl Deck {
    pub fn set_bus(&mut self, bus: Option<zbus::Connection>) {
        self.bus = bus;
    }

    /// The shade opens: how far are the players?
    pub fn open(&mut self) {
        self.is_open = true;
        for media in self.players.iter() {
            self.ask(&media.player);
        }
    }

    fn ask(&self, player: &str) {
        if let Some(questions) = &self.questions {
            _ = questions.send(player.to_owned());
        }
    }

    pub fn close(&mut self) {
        self.is_open = false;
        self.players.forget_choice();
        self.dragged = None;
        self.leaving = None;
        if self.players.is_empty() {
            // Nothing left to look for. The ids of the windows are not valid in another connection.
            self.windows = Follow::No;
            self.memories.clear();
            self.apps = None;
        }
    }

    /// Whether the position on the card moves by itself.
    pub fn moves(&self) -> bool {
        self.dragged.is_none()
            && self
                .players
                .current()
                .is_some_and(|media| media.playing && media.progress(Instant::now()).is_some())
    }

    pub fn cover(&self, media: &Media) -> Option<&Handle> {
        if let Some(leaving) = self.left(media) {
            return leaving.cover.as_ref();
        }
        self.covers.get(&media.player)?.handle.as_ref()
    }

    /// Whether the cover of this player will be there in a moment.
    pub fn awaits_cover(&self, media: &Media) -> bool {
        self.left(media).is_none()
            && self
                .covers
                .get(&media.player)
                .is_some_and(|cover| cover.loading && cover.handle.is_none())
    }

    pub fn app(&self, media: &Media) -> Option<&App> {
        if let Some(leaving) = self.left(media) {
            return leaving.app.as_deref();
        }
        self.sources.get(&media.player).map(|app| &**app)
    }

    /// The card of a player that is not there any more, while it leaves.
    pub fn leaving(&self) -> Option<&Media> {
        self.leaving.as_ref().map(|leaving| &leaving.media)
    }

    fn left(&self, media: &Media) -> Option<&Leaving> {
        let leaving = self.leaving.as_ref()?;
        (leaving.media.player == media.player).then_some(leaving)
    }

    /// What is on the card now, in case that it goes.
    fn face(&self) -> Option<Leaving> {
        let media = self.players.current().filter(|_| self.is_open)?;
        Some(Leaving {
            cover: self.cover(media).cloned(),
            app: self.sources.get(&media.player).cloned(),
            media: media.clone(),
            number: 0,
        })
    }

    /// Prepares the way from one card to another that was not the wish of the user.
    fn follow(&mut self, before: Leaving) -> Task<Message> {
        let is_shown = |player: &str| self.players.shown().any(|media| media.player == player);
        if let Some(leaving) = &self.leaving
            && is_shown(&leaving.media.player)
        {
            self.leaving = None;
        }
        let Some(after) = self.players.current() else {
            return Task::none();
        };
        if after.player == before.media.player {
            return Task::none();
        }
        self.dragged = None;
        if !is_shown(&before.media.player) {
            self.cover_count += 1;
            let number = self.cover_count;
            self.leaving = Some(Leaving { number, ..before });
            return later(LEAVE_TIME, Message::Left(number));
        }
        if self.awaits_cover(after) {
            self.players.keep(Some(before.media.player));
            return later(COVER_LIMIT, Message::Ready);
        }
        Task::none()
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let now = Instant::now();
        match message {
            Message::Player(event) => {
                let before = self.face();
                let task = self.event(event, now);
                let follow = before.map_or_else(Task::none, |before| self.follow(before));
                return Task::batch([task, follow]);
            }
            Message::Apps(apps) => {
                self.apps = Some(apps);
                self.find_all();
            }
            Message::Windows(windows) => {
                self.windows = windows.map_or(Follow::Never, Follow::Yes);
                self.find_all();
            }
            Message::Cover(player, number, handle) => {
                // It may belong to another track by now.
                if let Some(cover) = self.covers.get_mut(&player)
                    && cover.number == number
                {
                    cover.handle = handle;
                    cover.loading = false;
                    // The one that waited for it may come now.
                    self.players.keep(None);
                }
            }
            Message::Toggle => {
                self.players.use_current(|media| media.toggle(now));
                self.control(Command::PlayPause);
            }
            Message::Next => {
                self.players.use_current(|_| ());
                self.control(Command::Next);
            }
            Message::Previous => {
                self.players.use_current(|_| ());
                self.control(Command::Previous);
            }
            Message::Like => {
                let like = self.players.use_current(|media| media.like(now));
                if let Some((track, like)) = like.flatten() {
                    self.control(Command::Like(track, like));
                }
            }
            Message::Drag(second) => {
                self.dragged = Some(second);
                self.players.use_current(|_| ());
            }
            Message::Dropped => {
                if let Some(second) = self.dragged.take()
                    && let Some(seek) = self.players.use_current(|media| media.seek(second, now))
                {
                    self.control(Command::Seek(seek));
                }
            }
            // This also brings the position on the other cards up to date before they show.
            Message::Grab => _ = self.players.use_current(|_| ()),
            Message::Show(player) => {
                self.dragged = None;
                self.players.choose(player);
            }
            Message::Ready => self.players.keep(None),
            Message::Left(number) => {
                if self
                    .leaving
                    .as_ref()
                    .is_some_and(|left| left.number == number)
                {
                    self.leaving = None;
                }
            }
            Message::Raised(player, until) => {
                if let Follow::Yes(windows) = &self.windows
                    && let Some(media) = self.players.get(&player).cloned()
                {
                    let windows = windows.clone();
                    match self.find(&media, false) {
                        Some(window) => _ = windows.activate(window),
                        None if now < until => return wait(windows, player, until),
                        None => {}
                    }
                }
            }
        }
        Task::none()
    }

    /// Goes to what plays.
    pub fn show_player(&mut self) -> Way {
        let Some(media) = self.players.current().cloned() else {
            return Way::None;
        };
        // The one used last may have changed, or a title.
        let window = self.find(&media, false);
        match (&self.windows, window) {
            (Follow::Yes(windows), Some(window)) if windows.activate(window) => {
                Way::Done(Task::none())
            }
            _ if media.can_raise => {
                self.control(Command::Raise);
                Way::Done(match &self.windows {
                    Follow::Yes(windows) => {
                        let until = Instant::now() + RAISE_LIMIT;
                        wait(windows.clone(), media.player, until)
                    }
                    _ => Task::none(),
                })
            }
            _ => self
                .sources
                .get(&media.player)
                .cloned()
                .map_or(Way::None, Way::Start),
        }
    }

    fn control(&self, command: Command) {
        if let (Some(bus), Some(media)) = (&self.bus, self.players.current()) {
            let questions = self.questions.clone().filter(|_| command != Command::Raise);
            let player = media.player.clone();
            tokio::spawn(mpris::control(bus.clone(), player, command, questions));
        }
    }

    fn event(&mut self, event: Event, now: Instant) -> Task<Message> {
        let player = match event {
            Event::Ready(questions) => {
                self.questions = Some(questions);
                return Task::none();
            }
            Event::State(about, properties) => {
                let player = about.player.clone();
                if self.players.answered(*about, &properties, now) {
                    let prepare = self.prepare();
                    return Task::batch([prepare, self.changed(&player)]);
                }
                Some(player)
            }
            Event::Changed(owner, properties) => self.players.signal(&owner, now, |media, now| {
                media.apply(&properties, Source::Signal, now);
            }),
            Event::Moved(owner, position) => {
                self.players
                    .signal(&owner, now, |media, now| media.moved(position, now));
                None
            }
            Event::Gone(player) => {
                self.players.remove(&player);
                self.covers.remove(&player);
                self.sources.remove(&player);
                if let Some(memory) = self.memories.get_mut(&player) {
                    memory.update(None, &[], &[], None);
                }
                None
            }
            Event::Lost => {
                self.questions = None;
                self.players.clear();
                None
            }
        };
        player.map_or_else(Task::none, |player| self.changed(&player))
    }

    /// A new player needs the list of applications, which may have changed since the last one, and the windows.
    fn prepare(&mut self) -> Task<Message> {
        let apps = cosmic::task::future(async {
            Message::Apps(spawn_blocking(apps::load).await.unwrap_or_default())
        });
        if !matches!(self.windows, Follow::No) {
            return apps;
        }
        self.windows = Follow::Starting;
        let windows = cosmic::task::future(async {
            Message::Windows(spawn_blocking(Windows::follow).await.ok().flatten())
        });
        Task::batch([apps, windows])
    }

    fn changed(&mut self, player: &str) -> Task<Message> {
        let Some(media) = self.players.get(player).cloned() else {
            return Task::none();
        };
        self.find(&media, true);
        let Some(path) = media.art else {
            self.covers.remove(player);
            return Task::none();
        };
        let known = self.covers.get(player);
        if known.is_some_and(|known| known.path == path && known.title == media.title) {
            return Task::none();
        }
        self.cover_count += 1;
        let number = self.cover_count;
        let cover = Cover {
            path: path.clone(),
            title: media.title,
            number,
            // The old cover stays until the new one is there. It takes a few milliseconds.
            handle: known.and_then(|known| known.handle.clone()),
            loading: true,
        };
        self.covers.insert(player.to_owned(), cover);
        let player = player.to_owned();
        cosmic::task::future(async move {
            let cover = spawn_blocking(move || cover::load(&path)).await;
            Message::Cover(player, number, cover.ok().flatten())
        })
    }

    fn find_all(&mut self) {
        let all: Vec<_> = self.players.iter().cloned().collect();
        for media in &all {
            self.find(media, true);
        }
    }

    /// Finds the application and the window of a player by the rules of the home screen. `news` when it said something.
    fn find(&mut self, media: &Media, news: bool) -> Option<u32> {
        // Until both are known there is nothing to remember. Then this runs again.
        let apps = self.apps.as_ref()?;
        let tasks = match &self.windows {
            Follow::Yes(windows) => windows.tasks(),
            Follow::Never => crate::tasks::Tasks::new(),
            Follow::No | Follow::Starting => return None,
        };
        let active = tasks.active();
        let tasks = tasks.named(apps);
        let memory = self.memories.entry(media.player.clone()).or_default();
        if news {
            memory.update(Some(media), apps, &tasks.all, active);
        }
        let (app, window) = memory.find(media, apps, &tasks.all);
        match app {
            Some(app) => _ = self.sources.insert(media.player.clone(), app.clone()),
            None => _ = self.sources.remove(&media.player),
        }
        window
    }
}

fn later(time: Duration, message: Message) -> Task<Message> {
    cosmic::task::future(async move {
        tokio::time::sleep(time).await;
        message
    })
}

fn wait(windows: Windows, player: String, until: Instant) -> Task<Message> {
    cosmic::task::future(async move {
        _ = tokio::time::timeout_at(until.into(), windows.changed()).await;
        Message::Raised(player, until)
    })
}
