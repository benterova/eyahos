// SPDX-License-Identifier: GPL-3.0-only

use crate::calls::{Active, Tracker};
use crate::config::{self, Config};
use crate::memory::Memory;
use crate::sound;
use crate::streams::Stream;
use crate::toplevels::{Activate, Handle, Shared};
use crate::volume::{self, Volume};
use crate::windows::{self, Window};
use crate::{fl, process};
use cosmic::app::{Core, Task};
use cosmic::iced::platform_specific::shell::wayland::commands::popup::{destroy_popup, get_popup};
use cosmic::iced::{self, Rectangle, Subscription, task, window};
use cosmic::{Element, widget};
use freedesktop_desktop_entry as fde;
use futures::StreamExt;
use futures::channel::mpsc;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime};

const APPEAR: Duration = Duration::from_millis(240);
const FRAME: Duration = Duration::from_millis(16);

/// What is known about an application that records. Kept as long as its call.
struct Info {
    names: Vec<String>,
    app_name: String,
    window: Option<Handle>,
    /// The window looked like a call when it was chosen. Then it stays, even if its title changes later.
    certain: bool,
    label: String,
}

pub struct App {
    pub core: Core,
    pub tracker: Tracker,
    pub volume: Option<Volume>,
    config: Config,
    calls: HashMap<String, Info>,
    /// The application behind each stream.
    owners: HashMap<u32, String>,
    sound: Option<sound::Control>,
    windows: Arc<Shared>,
    activate: Activate,
    speaker: Option<volume::Control>,
    popup: Option<window::Id>,
    /// Whether the window of the call was in front when the finger came down on the pill. Touching the panel closes the
    /// home screen, so on lifting the finger the window can be in front although it was hidden.
    in_front: bool,
    /// When the pill began to appear. Nothing while there is no call.
    appeared: Option<Instant>,
    wake: Option<task::Handle>,
}

#[derive(Clone, Debug)]
pub enum Message {
    Sound(sound::Event),
    WindowsChanged,
    /// A second of the timer, a frame of the animation, or the beginning or end of a call.
    Wake,
    Press,
    Tap(Rectangle),
    OpenPopup(Rectangle),
    PopupClosed(window::Id),
    Go(String),
    Mute(String, bool),
    VolumeEvent(volume::Event),
    Volume(u32),
    ToggleSpeaker,
}

impl App {
    pub fn label(&self, app: &str) -> String {
        self.calls
            .get(app)
            .map(|info| info.label.clone())
            .filter(|label| !label.is_empty())
            .unwrap_or_else(|| fl!("call"))
    }

    /// The window of a call, if it is still open.
    pub fn window(&self, app: &str) -> Option<(Handle, Window)> {
        let handle = self.calls.get(app)?.window.as_ref()?;
        let windows = self.windows.windows();
        windows.iter().find(|(known, _)| known == handle).cloned()
    }

    fn window_id(&self, app: &str) -> Option<String> {
        self.window(app).map(|(_, window)| window.id)
    }

    /// How much of the pill is visible, from 0 to 1.
    pub fn shown(&self, now: Instant) -> f32 {
        let Some(appeared) = self.appeared else {
            return 0.0;
        };
        let part = now.duration_since(appeared).as_secs_f32() / APPEAR.as_secs_f32();
        1.0 - (1.0 - part.min(1.0)).powi(3)
    }

    fn streams(&mut self, streams: Vec<Stream>) {
        if streams
            .iter()
            .any(|stream| !self.owners.contains_key(&stream.id))
        {
            self.config = Config::load();
        }
        self.owners
            .retain(|id, _| streams.iter().any(|stream| stream.id == *id));
        let mut active = Vec::new();
        for stream in streams {
            if !stream.counts(&self.config) {
                continue;
            }
            let app = match self.owners.get(&stream.id) {
                Some(app) => app.clone(),
                None => {
                    let app = self.identify(&stream);
                    tracing::info!("{app} records: {stream:?}");
                    self.owners.insert(stream.id, app.clone());
                    app
                }
            };
            active.push(Active {
                app,
                window: None,
                stream,
            });
        }
        self.match_windows();
        for active in &mut active {
            active.window = self.window_id(&active.app);
        }
        let open: Vec<String> = self
            .windows
            .windows()
            .iter()
            .map(|(_, window)| window.id.clone())
            .collect();
        for change in self.tracker.update(active, &open, Instant::now()) {
            self.set_mute(change);
        }
    }

    /// Finds out which application a stream belongs to, and returns the name that all its streams share.
    fn identify(&mut self, stream: &Stream) -> String {
        let mut names = Vec::new();
        if stream.portal_app.is_empty() {
            if let Some(pid) = stream.pid {
                names = process::names(Path::new("/proc"), pid);
            }
        } else {
            names.push(stream.portal_app.clone());
        }
        for name in [&stream.binary, &stream.app_name] {
            if !name.is_empty() && !names.contains(name) {
                names.push(name.clone());
            }
        }
        let app = names
            .first()
            .map_or_else(|| stream.node_name.clone(), |name| name.to_lowercase());
        self.calls.entry(app.clone()).or_insert_with(|| Info {
            names,
            app_name: String::new(),
            window: None,
            certain: false,
            label: String::new(),
        });
        app
    }

    /// Chooses the window and the name of each call again.
    fn match_windows(&mut self) {
        if self.calls.is_empty() {
            return;
        }
        let (handles, windows): (Vec<_>, Vec<_>) = self.windows.windows().iter().cloned().unzip();
        for info in self.calls.values_mut() {
            let kept = info
                .window
                .as_ref()
                .and_then(|window| handles.iter().position(|handle| handle == window));
            let best = windows::choose(&info.names, &windows);
            let certain = |index: usize| {
                best == Some(index) && windows::looks_like_call(&windows[index].title)
            };
            let choice = match kept {
                Some(kept) if info.certain || !best.is_some_and(certain) => Some(kept),
                _ => best,
            };
            info.certain = choice.is_some_and(certain) || (info.certain && choice == kept);
            info.window = choice.map(|index| handles[index].clone());
            let window = choice.map(|index| &windows[index]);

            if info.app_name.is_empty() {
                info.app_name = app_name(window, &info.names);
            }
            // Another tab in front does not change what the call is.
            let label = windows::label(&info.app_name, window);
            if info.label.is_empty()
                || window.is_some_and(|window| windows::looks_like_call(&window.title))
            {
                info.label = label;
            }
        }
    }

    fn set_mute(&self, change: sound::SetMute) {
        if let Some(sound) = &self.sound {
            _ = sound.send(change);
        }
    }

    /// Brings everything up to date after a change and sets the alarm for the next one.
    fn settle(&mut self) -> Task<Message> {
        let now = Instant::now();
        self.tracker.advance(&self.config, now);
        if let Some(muted) = self.tracker.memory.save(now, clock()) {
            config::save_muted(muted);
        }
        let tracker = &self.tracker;
        self.calls
            .retain(|app, _| tracker.all().any(|call| call.app == *app));
        self.windows
            .interested
            .store(!self.calls.is_empty(), Ordering::Relaxed);

        let mut tasks = Vec::new();
        let on = self.tracker.on().next().is_some();
        if on && self.appeared.is_none() {
            tracing::debug!("a call is on");
            self.appeared = Some(now);
        } else if !on && self.appeared.is_some() {
            tracing::debug!("no call any more");
            self.appeared = None;
            tasks.push(self.close_popup());
        }

        if let Some(wake) = self.wake.take() {
            wake.abort();
        }
        if let Some(next) = self.next_wake(now) {
            let wait = next.saturating_duration_since(now);
            let (task, handle) = Task::perform(tokio::time::sleep(wait), |()| {
                cosmic::Action::App(Message::Wake)
            })
            .abortable();
            self.wake = Some(handle);
            tasks.push(task);
        }
        Task::batch(tasks)
    }

    fn next_wake(&self, now: Instant) -> Option<Instant> {
        let mut next = self.tracker.deadline(&self.config);
        let mut earlier = |at: Instant| next = Some(next.map_or(at, |next| next.min(at)));
        if let Some(call) = self.tracker.on().next() {
            // The next full second of the shown timer. A little later, so that it has certainly changed.
            let seconds = now.duration_since(call.since).as_secs() + 1;
            earlier(call.since + Duration::from_secs(seconds) + Duration::from_millis(5));
        }
        if self
            .appeared
            .is_some_and(|appeared| now < appeared + APPEAR)
        {
            earlier(now + FRAME);
        }
        next
    }

    fn close_popup(&mut self) -> Task<Message> {
        self.volume = None;
        self.speaker = None;
        self.popup.take().map_or_else(Task::none, destroy_popup)
    }

    fn open_popup(&mut self, pill: Rectangle) -> Task<Message> {
        if self.popup.is_some() {
            return self.close_popup();
        }
        let id = window::Id::unique();
        self.popup = Some(id);
        let main = self.core.main_window_id().unwrap_or(window::Id::RESERVED);
        let mut settings = self
            .core
            .applet
            .get_popup_settings(main, id, None, None, None);
        settings.positioner.anchor_rect = Rectangle {
            x: pill.x as i32,
            y: pill.y as i32,
            width: pill.width as i32,
            height: pill.height as i32,
        };
        get_popup(settings)
    }

    fn go(&mut self, app: &str) -> Task<Message> {
        if let Some((handle, _)) = self.window(app) {
            _ = self.activate.send(handle);
        }
        self.close_popup()
    }

    fn set_speaker(&self, request: volume::Request) {
        if let Some(speaker) = &self.speaker {
            _ = speaker.send(Some(request));
        }
    }
}

/// Seconds since 1970.
fn clock() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

/// The name from the desktop file. The files are only read when a call begins, and not kept.
fn app_name(window: Option<&Window>, names: &[String]) -> String {
    let locales = fde::get_languages_from_env();
    let entries: Vec<_> = fde::Iter::new(fde::default_paths())
        .filter_map(|path| fde::DesktopEntry::from_path(path, Some(&locales)).ok())
        .collect();
    window
        .map(|window| &window.app_id)
        .into_iter()
        .chain(names.first())
        .filter(|id| !id.is_empty())
        .find_map(|id| {
            fde::find_app_by_id(&entries, fde::unicase::Ascii::new(id))
                .and_then(|entry| entry.name(&locales))
                .map(|name| name.into_owned())
        })
        .or_else(|| {
            let name = names.first()?;
            let mut chars = name.chars();
            Some(chars.next()?.to_uppercase().chain(chars).collect())
        })
        .unwrap_or_default()
}

impl cosmic::Application for App {
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = ();
    type Message = Message;
    const APP_ID: &'static str = config::APP_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(core: Core, _flags: ()) -> (Self, Task<Message>) {
        let (sound_events, sound) = mpsc::unbounded();
        _ = std::thread::Builder::new()
            .name("sound".into())
            .spawn(move || sound::run(sound_events));
        let shared = Arc::<Shared>::default();
        let (changed, changes) = mpsc::unbounded();
        let activate = crate::toplevels::start(shared.clone(), changed);

        let app = Self {
            core,
            tracker: Tracker::new(Memory::load(config::load_muted(), Instant::now(), clock())),
            volume: None,
            config: Config::default(),
            calls: HashMap::new(),
            owners: HashMap::new(),
            sound: None,
            windows: shared,
            activate,
            speaker: None,
            popup: None,
            in_front: false,
            appeared: None,
            wake: None,
        };
        let events = Task::run(sound.map(Message::Sound), cosmic::Action::App);
        let windows = Task::run(
            changes.map(|()| Message::WindowsChanged),
            cosmic::Action::App,
        );
        (app, Task::batch([events, windows]))
    }

    fn on_close_requested(&self, id: window::Id) -> Option<Message> {
        Some(Message::PopupClosed(id))
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Sound(sound::Event::Ready(control)) => {
                self.sound = Some(control);
                return Task::none();
            }
            Message::Sound(sound::Event::Streams(streams)) => {
                self.streams(streams);
            }
            Message::WindowsChanged => {
                self.match_windows();
                return Task::none();
            }
            Message::Wake => {}
            Message::Press => {
                let app = self.tracker.on().next().map(|call| call.app.clone());
                self.in_front = app
                    .and_then(|app| self.window(&app))
                    .is_some_and(|(_, window)| window.activated);
                return Task::none();
            }
            Message::Tap(pill) => {
                let Some(app) = self.tracker.on().next().map(|call| call.app.clone()) else {
                    return Task::none();
                };
                if self.popup.is_none() && !self.in_front && self.window(&app).is_some() {
                    return self.go(&app);
                }
                return self.open_popup(pill);
            }
            Message::OpenPopup(pill) => return self.open_popup(pill),
            Message::PopupClosed(id) => {
                if self.popup == Some(id) {
                    self.popup = None;
                    return self.close_popup();
                }
                return Task::none();
            }
            Message::Go(app) => return self.go(&app),
            Message::Mute(app, muted) => {
                let window = self.window_id(&app);
                let now = Instant::now();
                for change in self.tracker.set_muted(&app, window, muted, now) {
                    self.set_mute(change);
                }
            }
            Message::VolumeEvent(volume::Event::Ready(control)) => {
                self.speaker = Some(control);
                return Task::none();
            }
            Message::VolumeEvent(volume::Event::Changed(volume)) => {
                self.volume = volume;
                return Task::none();
            }
            Message::Volume(level) => {
                if let Some(volume) = &mut self.volume {
                    volume.level = level;
                }
                self.set_speaker(volume::Request::Set(level));
                return Task::none();
            }
            Message::ToggleSpeaker => {
                self.set_speaker(volume::Request::ToggleMute);
                return Task::none();
            }
        }
        self.settle()
    }

    fn subscription(&self) -> Subscription<Message> {
        if self.popup.is_some() {
            volume::follow().map(Message::VolumeEvent)
        } else {
            Subscription::none()
        }
    }

    fn view(&self) -> Element<'_, Message> {
        let content = match self.tracker.on().next() {
            Some(call) => self.pill(call),
            // One transparent pixel. The minimize applet asks the panel to take it out instead, but then the panel
            // sends no frame callbacks, the toolkit waits for the last one, and the pill of the next call never shows.
            None => widget::Space::new().into(),
        };
        self.core.applet.autosize_window(content).into()
    }

    fn view_window(&self, id: window::Id) -> Element<'_, Message> {
        if self.popup == Some(id) {
            self.popup()
        } else {
            widget::Space::new().into()
        }
    }

    fn style(&self) -> Option<iced::theme::Style> {
        Some(cosmic::applet::style())
    }
}
