// SPDX-License-Identifier: GPL-3.0-only

//! The state of the home screen and what touch, mouse and keyboard do to it. Lengths are logical pixels.
//!
//! There are two surfaces. The home surface has the clock, the favourites, the alphabet and the list behind it. The
//! sheet has all applications and the search. It is drawn once and waits below the screen; opening it only moves it,
//! which costs no drawing at all.

use crate::anim::{Scroller, Spring, Velocity, rubber_band};
use crate::apps::{self, App};
use crate::canvas::Scene;
use crate::card::{AppCard, Part, Playing};
use crate::config::{self, HomeConfig};
use crate::fl;
use crate::icons::Symbol;
use crate::notices::{self, Notices};
use crate::order;
use crate::paint::{Resources, Theme};
use crate::player;
use crate::prefs::Prefs;
use crate::scrub::Strip;
use crate::services::{Battery, Command, Liked, Media, MediaCommand, Notice};
use crate::tasks::{self, Area, Tasks, Window};
use crate::sound::Level;
use crate::view;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const LONG_PRESS: Duration = Duration::from_millis(420);
/// Movement below this still counts as holding still.
const SLOP: f32 = 9.0;
/// The same for a button that does nothing but take taps. A stretched thumb rolls.
const BUTTON_SLOP: f32 = 24.0;
/// For this long after a tap on the heart, the tap counts more than what the player says.
const LIKE_ECHO: Duration = Duration::from_millis(1000);
/// Space around the middle of a finger that it covers.
const FINGER: f32 = 26.0;
/// How far a row is pulled aside until its menu is fully open.
pub const ROW_SWIPE: f32 = 110.0;
/// A player shows its window within this time, or it is started.
const RAISE_LIMIT: Duration = Duration::from_millis(1500);
const LAUNCH_LIMIT: Duration = Duration::from_secs(8);
/// Another tap within this time does not start the application again.
const START_LIMIT: Duration = Duration::from_secs(5);
/// Time in which the line below a starting application grows.
/// Cards about files and new applications leave after this time.
const CARD_LIFE: Duration = Duration::from_secs(15 * 60);
/// Height of a row in the list of all applications, and of a favourite.
pub const ROW: f32 = 62.0;
pub const FAVORITE: f32 = 68.0;
/// The clock and the favourites have their centre this far above that of the screen.
pub const RAISED: f32 = 18.0;
pub const CELL: f32 = 64.0;
pub const GRID_TOP: f32 = 104.0;
const SECTION_GAP: f32 = 14.0;
/// Height of the zone at the bottom where the gesture for the home screen starts.
const HOME_EDGE: f32 = 24.0;
/// Width of the zone at the sides where the compositor waits for swipes.
const EDGE_ZONE: f32 = 16.0;
/// Width and height of the button for the overview.
pub const RECENTS: f32 = 48.0;
pub const RECENTS_HEIGHT: f32 = 56.0;
/// Width of the zone at the edge that belongs to the alphabet.
pub const STRIP_ZONE: f32 = 52.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Host {
    Home,
    Sheet,
    /// The card of an application, over everything. Its places are counted from the corner of the screen.
    Card,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A favourite, by its place.
    Favorite(usize),
    /// An application in the list next to the alphabet.
    Listed(usize),
    /// An application on the sheet.
    Cell(usize),
    Alphabet,
    Media(MediaCommand),
    /// The heart on the card about media.
    Like,
    OpenPlayer,
    /// A button in the row of a favourite that plays something.
    RowMedia,
    Card(usize),
    CardButton(usize),
    CloseCard(usize),
    /// An open window.
    Task(u32),
    Notifications,
    /// The button for the overview of recent applications.
    Recents,
    /// The notifications of an application.
    Notice(String),
    CloseNotice(String),
    MenuItem(usize),
    /// The menu, but none of its entries.
    MenuBody,
    MenuField,
    /// Anything behind an open menu.
    Outside,
    Remove(usize),
    /// The handle of a favourite that is being arranged.
    Grip(usize),
    Done,
    SearchField,
    ClearSearch,
    SheetHeader,
    /// Something on the card of an application.
    Part(Part),
}

#[cfg_attr(test, derive(Clone))]
pub struct Hit {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub target: Target,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CardKind {
    NewApp(String),
    Download(PathBuf),
    Storage(PathBuf),
}

#[derive(Debug, Clone)]
pub struct Card {
    pub kind: CardKind,
    until: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuAction {
    Launch(String),
    NewWindow,
    Rename,
    Hide,
    Show,
    EditHome,
    Wallpaper,
    Settings,
    LeftHanded,
    ShowNotifications,
    ShowMedia,
    ShowWindows,
    ApplyName,
    Nothing,
}

pub struct MenuItem {
    pub label: String,
    pub symbol: Symbol,
    pub action: MenuAction,
    /// The state of a switch.
    pub on: Option<bool>,
}

pub struct Menu {
    pub host: Host,
    pub app: Option<Arc<App>>,
    pub items: Vec<MenuItem>,
    pub title: String,
    pub rename: Option<Field>,
    /// The row or the place that the menu belongs to: left, top, width and height.
    pub anchor: [f32; 4],
    /// 0 is closed, 1 is open.
    pub open: Spring,
}

/// A line of text that is being typed. The cursor is always at the end.
#[derive(Debug, Clone, Default)]
pub struct Field {
    pub text: String,
    /// Not final yet, from the input method.
    pub preedit: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    None,
    Search,
    Rename,
}

pub struct Scrub {
    pub host: Host,
    pub letter: usize,
    /// The finger left the alphabet and points at an application.
    pub inside: bool,
    pub row: Option<usize>,
    x: f32,
    y: f32,
}

pub struct Launching {
    pub id: String,
    pub at: Instant,
    pub lift: Spring,
    /// The window is there. Go back to the start view once it covers the screen.
    done: Option<Instant>,
}

/// How far something looks pressed. It follows the finger and does not jump back.
struct Feedback {
    host: Host,
    target: Target,
    strength: Spring,
}

impl Press {
    /// Whether the thing below the finger looks pressed: until the finger does something else than a tap.
    pub fn shows(&self) -> bool {
        matches!(self.mode, Mode::Pending | Mode::Menu)
    }

    pub fn slides(&self) -> bool {
        self.mode == Mode::Slider
    }

    pub fn pulls_card(&self) -> bool {
        self.mode == Mode::Pull
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Mode {
    /// Not decided yet: a tap, a long press or a movement.
    Pending,
    Scrub,
    /// Pulls the sheet up from the home view, or down by its header.
    Sheet {
        from: f32,
    },
    List {
        from: f32,
    },
    /// Scrolls the sheet. Past its top the whole sheet comes down.
    Grid {
        from: f32,
    },
    Row,
    /// Holding opened a menu, and the finger may slide onto one of its entries.
    Menu,
    Reorder {
        grab: f32,
    },
    /// Scrolls the row of open windows.
    Tasks {
        from: f32,
    },
    /// Pulls an open window up to close it.
    Task(u32),
    /// Pulls the notifications of an application aside.
    Notice(String),
    /// Changes the volume on the card of an application.
    Slider,
    /// Pulls that card down.
    Pull,
    /// Nothing more happens until the finger is lifted.
    Over,
}

pub struct Press {
    /// `None` is the mouse.
    finger: Option<i32>,
    pub host: Host,
    pub target: Option<Target>,
    start: (f32, f32),
    pub at: Instant,
    velocity: Velocity,
    mode: Mode,
}

/// What the program around the user interface has to do.
#[derive(Debug)]
pub enum Effect {
    Launch {
        app: Arc<App>,
        action: Option<String>,
    },
    Run(Vec<String>),
    Media(MediaCommand),
    /// Like this track, or not any more.
    Like(zbus::OwnedObjectPath, bool),
    /// Open the overview of the compositor.
    Recents,
    /// Return to an open window.
    Activate(u32),
    Close(u32),
    /// Dismiss notifications.
    Dismiss(Vec<u32>),
    /// Set the volume of a stream.
    Level(u32, Level),
    /// Find the processes of an application.
    Look(Arc<App>),
    /// End them.
    Kill(Arc<App>),
    /// Text input starts (true) or ends.
    TextInput(bool),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Key<'a> {
    Escape,
    Enter,
    Backspace,
    Up,
    Down,
    Left,
    Right,
    Text(&'a str),
}

pub struct State {
    /// Height of the panel, which is above the home surface. All places on that surface are counted from below it.
    pub inset: f32,
    /// Height of the dock below, 0 without one.
    pub below: f32,
    pub size: (f32, f32),
    pub sheet_size: (f32, f32),
    /// The time of the event or frame that is being handled.
    pub now: Instant,
    /// When the finger was where it is said to be. Several positions may arrive at once.
    pub touched: Instant,
    stepped: Instant,
    pub config: HomeConfig,
    handler: Option<cosmic_config::Config>,
    all: Vec<Arc<App>>,
    /// Without the hidden applications.
    pub apps: Vec<Arc<App>>,
    pub sections: Vec<(char, usize)>,
    pub favorites: Vec<Arc<App>>,
    /// Where each favourite is on its way to its place.
    pub places: HashMap<String, Spring>,
    pub clock_24h: bool,
    pub media: Option<Media>,
    /// The application that plays, and its window.
    player: (Option<Arc<App>>, Option<u32>),
    /// Remembers which window plays.
    source: player::Memory,
    /// The player was asked to show its window at this time.
    raised: Option<Instant>,
    unread: Vec<Notice>,
    pub notices: Notices,
    pub battery: Option<Battery>,
    pub cards: Vec<Card>,
    pub tasks: Tasks,
    /// When to go back to the start view, because a window is in front of it.
    reset: Option<Instant>,

    /// 0 shows the favourites, 1 the list of all applications in their place.
    pub list: Spring,
    pub scroll: Scroller,
    pub scrub: Option<Scrub>,
    /// Strength of the wave in the alphabet, and its place.
    pub wave: Spring,
    pub wave_y: f32,
    pub wave_host: Host,
    /// Top of the sheet. The height of the screen means closed.
    pub sheet: Spring,
    pub grid: Scroller,
    pub query: Field,
    pub results: Vec<Arc<App>>,
    pub focus: Focus,
    /// Chosen with the arrow keys.
    pub selected: Option<usize>,
    pub menu: Option<Menu>,
    pub card: Option<AppCard>,
    pub prefs: Prefs,
    pub playing: Playing,
    /// The row that is pulled aside, and how far.
    pub pulled: Option<(Target, Spring)>,
    pub editing: bool,
    /// The favourite that follows the finger, and where the finger wants its upper edge.
    pub dragged: Option<(String, f32)>,
    pub press: Option<Press>,
    feedback: Vec<Feedback>,
    /// How much of its place the card with what plays has, and what it shows while it goes.
    pub media_shown: Spring,
    last_media: Option<Media>,
    /// When the user last tapped the heart.
    liked_at: Option<Instant>,
    pub hover: Option<(Host, Target)>,
    pub launching: Option<Launching>,
    /// What was started a moment ago and has no window yet.
    starting: Vec<(String, Instant)>,
    pub hits: [Vec<Hit>; 3],
    pub effects: Vec<Effect>,
}

pub struct Ui {
    pub state: State,
    pub res: Resources,
}

impl Ui {
    pub fn new(res: Resources) -> Self {
        let handler = HomeConfig::handler();
        let config = HomeConfig::load(handler.as_ref());
        let mut state = State::new(config, handler);
        state.prefs = Prefs::load();
        state.set_apps(apps::load(&state.config));
        Self { state, res }
    }

    pub fn home_scene(&mut self) -> Scene {
        crate::view::home(&mut self.state, &mut self.res)
    }

    pub fn sheet_scene(&mut self) -> Scene {
        crate::view::sheet(&mut self.state, &mut self.res)
    }

    pub fn card_scene(&mut self) -> Scene {
        crate::card::scene(&mut self.state, &mut self.res)
    }

    /// Reads the settings and the theme again.
    pub fn reload_settings(&mut self) {
        self.state.clock_24h = config::clock_24h();
        self.res.set_theme(Theme::load());
        let config = HomeConfig::load(self.state.handler.as_ref());
        if config != self.state.config {
            self.state.config = config;
            self.state.set_apps(apps::load(&self.state.config));
        }
    }
}

/// Where things are on the home surface.
#[derive(Debug, Clone, Copy)]
pub struct Layout {
    pub portrait: bool,
    /// The alphabet is at the left edge.
    pub left: bool,
    /// Left and right end of the rows.
    pub rows: (f32, f32),
    /// Left end and width of the column with the clock.
    pub column: (f32, f32),
    pub strip: Strip,
}

impl Layout {
    /// 1 moves away from the edge with the alphabet if that is the left one, -1 if it is the right one.
    pub const fn inward(&self) -> f32 {
        if self.left { 1.0 } else { -1.0 }
    }
}

impl State {
    fn new(config: HomeConfig, handler: Option<cosmic_config::Config>) -> Self {
        Self {
            inset: 0.0,
            below: 0.0,
            size: (0.0, 0.0),
            sheet_size: (0.0, 0.0),
            now: Instant::now(),
            touched: Instant::now(),
            stepped: Instant::now(),
            config,
            handler,
            all: Vec::new(),
            apps: Vec::new(),
            sections: Vec::new(),
            favorites: Vec::new(),
            places: HashMap::new(),
            clock_24h: config::clock_24h(),
            media: None,
            player: (None, None),
            source: player::Memory::default(),
            raised: None,
            unread: Vec::new(),
            notices: Notices::new(),
            battery: None,
            cards: Vec::new(),
            tasks: Tasks::new(),
            reset: None,
            list: Spring::new(0.0, 26.0, 1.0),
            scroll: Scroller::new(),
            scrub: None,
            wave: Spring::new(0.0, 24.0, 0.68),
            wave_y: 0.0,
            wave_host: Host::Home,
            sheet: Spring::new(f32::MAX, 19.0, 1.0),
            grid: Scroller::new(),
            query: Field::default(),
            results: Vec::new(),
            focus: Focus::None,
            selected: None,
            menu: None,
            card: None,
            prefs: Prefs::default(),
            playing: Playing::default(),
            pulled: None,
            editing: false,
            dragged: None,
            press: None,
            feedback: Vec::new(),
            media_shown: Spring::new(0.0, 24.0, 1.0),
            last_media: None,
            liked_at: None,
            hover: None,
            launching: None,
            starting: Vec::new(),
            hits: [const { Vec::new() }; 3],
            effects: Vec::new(),
        }
    }

    pub fn layout(&self) -> Layout {
        let (w, h) = self.size;
        let portrait = h > w;
        let left = self.config.left_handed;
        let margin = if portrait { 60.0 } else { 72.0 };
        let near = STRIP_ZONE + 24.0;
        let rows = if portrait {
            if left {
                (near + 28.0, w - 40.0)
            } else {
                (margin, w - near)
            }
        } else {
            let width = (w * 0.31).clamp(300.0, 400.0);
            if left {
                (near + 28.0, near + 28.0 + width)
            } else {
                (w - near - width, w - near)
            }
        };
        let column = if portrait {
            (rows.0, rows.1 - rows.0)
        } else {
            let width = (w * 0.42).min(520.0);
            if left {
                (w - width - 32.0, width)
            } else {
                (margin, width)
            }
        };
        Layout {
            portrait,
            left,
            rows,
            column,
            strip: Strip::new(28.0, h - 36.0, self.sections.len(), 30.0),
        }
    }

    pub fn sheet_strip(&self) -> Strip {
        Strip::new(
            GRID_TOP,
            self.sheet_size.1 - 36.0,
            self.sections.len(),
            30.0,
        )
    }

    pub fn columns(&self) -> usize {
        if self.sheet_size.0 >= 1000.0 { 3 } else { 2 }
    }

    // Open windows

    /// Where the row of open windows is. In portrait there is no room for it, and by default there is none.
    pub fn task_area(&self) -> Option<Area> {
        let layout = self.layout();
        if layout.portrait || !self.config.show_windows {
            return None;
        }
        let (w, h) = self.size;
        let height = (h * 0.235).clamp(90.0, 200.0).round();
        let (left, right) = if layout.left {
            (layout.rows.1 + 44.0, w - 32.0)
        } else {
            (0.0, layout.rows.0 - 44.0)
        };
        Some(Area {
            left,
            right,
            start: layout.column.0,
            top: h - 44.0 - height,
            height,
        })
    }

    /// Whether this place belongs to the row of open windows.
    fn on_tasks(&self, x: f32, y: f32) -> bool {
        self.task_area().is_some_and(|area| {
            !self.tasks.all.is_empty()
                && (area.left..area.right).contains(&x)
                && y > area.top - tasks::LABEL
        })
    }

    /// Takes a window of which at most the title is new, while no title is on the screen. Browsers change theirs all
    /// the time, and then it only matters for finding the window of the player. Returns `None` for any other change,
    /// which is for `window_changed`, and otherwise whether the player now leads somewhere else.
    pub fn retitled(&mut self, window: &Window) -> Option<bool> {
        let active = self.tasks.active() == Some(window.id);
        if self.task_area().is_some() || window.active != active {
            return None;
        }
        let task = self.tasks.find(window.id)?;
        if task.app_id != window.app_id {
            return None;
        }
        if task.title == window.title {
            return Some(false);
        }
        let leads = |player: &(Option<Arc<App>>, Option<u32>)| {
            (player.0.as_ref().map(|app| app.id.clone()), player.1)
        };
        let before = leads(&self.player);
        let screen = self.size.0 / self.size.1.max(1.0);
        self.tasks.update(window.clone(), screen, self.now);
        self.find_player();
        Some(leads(&self.player) != before)
    }

    /// Returns whether the window became active or stopped being so.
    pub fn window_changed(&mut self, window: Window) -> bool {
        let screen = self.size.0 / self.size.1.max(1.0);
        let changed = self.tasks.update(window, screen, self.now);
        self.name_tasks();
        if changed {
            self.reset = self
                .tasks
                .covered()
                .then(|| self.now + Duration::from_millis(600));
        }
        changed
    }

    fn name_tasks(&mut self) {
        self.tasks.name_all(&self.all);
        self.notices.update(&self.unread, &self.all);
        // What has a window is not starting any more.
        let named = || self.tasks.all.iter().filter_map(|task| task.app.as_ref());
        self.starting
            .retain(|(id, _)| named().all(|app| app.id != *id));
        self.find_player();
    }

    pub fn set_media(&mut self, mut media: Option<Media>) {
        // The player may speak about the time before the tap. It is asked again when it had time to do it.
        if let (Some(new), Some(old), Some(at)) = (&mut media, &self.media, self.liked_at)
            && self.now.duration_since(at) < LIKE_ECHO
            && new.liked.is_some()
            && (&new.player, &new.track) == (&old.player, &old.track)
        {
            new.liked = old.liked;
        }
        let active = self.tasks.active();
        self.source
            .update(media.as_ref(), &self.all, &self.tasks.all, active);
        if let Some(gone) = self.media.take() {
            self.last_media = Some(gone);
        }
        self.media = media;
        self.find_player();
    }

    /// Turns the heart around. The player is told what the user saw, and which track it was about.
    fn like(&mut self) {
        let Some(media) = &mut self.media else { return };
        let like = match media.liked {
            Some(Liked::No) => true,
            Some(Liked::Yes) => false,
            Some(Liked::Unknown) | None => return,
        };
        if let Some(track) = media.track.clone() {
            media.liked = Some(if like { Liked::Yes } else { Liked::No });
            self.liked_at = Some(self.now);
            self.effects.push(Effect::Like(track, like));
        }
    }

    fn find_player(&mut self) {
        self.player = self.media.as_ref().map_or((None, None), |media| {
            let (app, window) = self.source.find(media, &self.all, &self.tasks.all);
            (app.cloned(), window)
        });
        // The window came after a call to the player, or it was found at last.
        if let Some(window) = self.player.1
            && self.raised.take().is_some()
        {
            self.effects.push(Effect::Activate(window));
        }
    }

    /// Goes to what plays.
    fn open_player(&mut self) {
        self.set_focus(Focus::None);
        // The one used last may have changed, or a title.
        self.find_player();
        let can_raise = self.media.as_ref().is_some_and(|media| media.can_raise);
        match &self.player {
            (_, Some(window)) => self.effects.push(Effect::Activate(*window)),
            _ if can_raise => {
                self.effects.push(Effect::Media(MediaCommand::Raise));
                self.raised = Some(self.now);
            }
            (Some(app), None) => self.open(app.clone()),
            (None, None) => {}
        }
    }

    /// The middle of the button for the overview, in a place that nothing else uses at any time.
    pub fn recents_place(&self) -> (f32, f32) {
        let layout = self.layout();
        let half = RECENTS / 2.0;
        // In portrait the corner below the alphabet is empty, next to the last favourite and close to the thumb. The
        // button ends where the compositor begins to look for swipes from the edge.
        let (x, y) = (EDGE_ZONE + half, self.size.1 - 44.0 - FAVORITE / 2.0);
        if layout.portrait && layout.strip.end() + 16.0 <= y - RECENTS_HEIGHT / 2.0 {
            return (if layout.left { x } else { self.size.0 - x }, y);
        }
        if layout.portrait {
            // The alphabet needs the corner. Beside the digits is what plays, so the button goes to the end of the
            // lines below them.
            let (left, width) = layout.column;
            let (top, digits) = view::clock_place(self);
            return (left + width - half, top + digits * view::DIGITS + 32.0);
        }
        // In landscape the alphabet needs the whole height. Beside the minutes there is always room, because what is
        // relevant now comes below the clock.
        let (left, width) = layout.column;
        let (top, digits) = view::clock_place(self);
        let end = left + width - half;
        let x = if layout.left {
            // Towards the edge and the thumb.
            end - 36.0
        } else {
            (left + view::clock_digits(self) * 1.75 + 48.0).min(end)
        };
        (x, top + digits * 1.65)
    }

    // Favourites

    /// Top of the first favourite and the distance between them.
    pub fn favorites_place(&self) -> (f32, f32) {
        let (_, h) = self.size;
        let mut count = self.favorites.len().max(1) as f32;
        let mut least = 52.0;
        if self.editing {
            // The button below the rows has to fit, too.
            count += 1.0;
            least = 48.0;
        }
        let portrait = self.layout().portrait;
        let room = if portrait {
            // Many rows get closer together before they cover the clock.
            h - 44.0 - view::clock_end(self) - 12.0
        } else {
            h - 48.0
        };
        let row = FAVORITE.min(room / count).max(least);
        let block = row * count;
        let top = if portrait {
            // Low, where the thumb is.
            h - 44.0 - block
        } else {
            (h - block) / 2.0 - RAISED
        };
        (top.max(20.0), row)
    }

    pub fn max_favorites(&self) -> usize {
        let height = if self.layout().portrait {
            self.size.1 * 0.56
        } else {
            self.size.1 - 40.0
        };
        ((height / 52.0) as usize).max(4)
    }

    /// Sends the favourites to their places.
    fn place_favorites(&mut self, jump: bool) {
        let (top, row) = self.favorites_place();
        let favorites = &self.favorites;
        self.places
            .retain(|id, _| favorites.iter().any(|app| app.id == *id));
        for (i, app) in self.favorites.iter().enumerate() {
            // This one is where the finger is.
            if self.dragged.as_ref().is_some_and(|(id, _)| *id == app.id) {
                continue;
            }
            let target = top + i as f32 * row;
            let place = self
                .places
                .entry(app.id.clone())
                .or_insert_with(|| Spring::new(target, 22.0, 0.86));
            place.target = target;
            if jump {
                place.hold(target);
            }
        }
    }

    // Applications

    fn set_apps(&mut self, all: Vec<Arc<App>>) {
        self.all = all;
        self.name_tasks();
        self.sort_out();
        self.place_favorites(false);
        if let Some((_, top)) = self.dragged {
            self.reorder(top);
        }
        self.find();
    }

    fn sort_out(&mut self) {
        self.apps = self
            .all
            .iter()
            .filter(|app| !self.config.is_hidden(&app.id))
            .cloned()
            .collect();
        self.sections = apps::sections(&self.apps);
        self.favorites = order::unique(&self.config.favorites)
            .iter()
            .filter_map(|id| self.all.iter().find(|app| app.id == *id))
            .cloned()
            .collect();
        let max = self.max_favorites();
        if self.size.0 > 0.0 {
            self.favorites.truncate(max);
        }
        self.measure();
    }

    /// Reads the installed applications again. New ones are offered for the home view.
    pub fn reload_apps(&mut self) {
        let known: Vec<String> = self.all.iter().map(|app| app.id.clone()).collect();
        self.set_apps(apps::load(&self.config));
        let new: Vec<_> = self
            .all
            .iter()
            .filter(|app| !known.contains(&app.id) && !self.config.is_favorite(&app.id))
            .map(|app| CardKind::NewApp(app.id.clone()))
            .collect();
        // Many at once come from an update of the system, not from the owner.
        if !known.is_empty() && new.len() <= 2 {
            for kind in new {
                self.add_card(kind);
            }
        }
        let all = &self.all;
        self.cards.retain(|card| match &card.kind {
            CardKind::NewApp(id) => all.iter().any(|app| app.id == *id),
            _ => true,
        });
    }

    pub fn app(&self, id: &str) -> Option<&Arc<App>> {
        self.all.iter().find(|app| app.id == id)
    }

    pub fn add_card(&mut self, kind: CardKind) {
        let same = |card: &Card| {
            matches!(
                (&card.kind, &kind),
                (CardKind::Download(_), CardKind::Download(_))
            ) || card.kind == kind
        };
        self.cards.retain(|card| !same(card));
        self.cards.push(Card {
            kind,
            until: self.now + CARD_LIFE,
        });
        // The newest two are enough.
        if self.cards.len() > 2 {
            self.cards.remove(0);
        }
    }

    pub fn unmounted(&mut self, path: &std::path::Path) {
        self.cards
            .retain(|card| !matches!(&card.kind, CardKind::Storage(at) if at == path));
    }

    pub fn set_notices(&mut self, notices: Vec<Notice>) {
        self.unread = notices;
        self.notices.update(&self.unread, &self.all);
    }

    /// How many rows with notifications there is room for.
    fn notice_limit(&self) -> usize {
        if !self.config.show_notifications {
            return 0;
        }
        let room = if self.layout().portrait {
            self.favorites_place().0 - view::clock_end(self) - 12.0
        } else {
            view::cards_end(self) - view::clock_size(self) - 20.0
        };
        let room = room - view::cards_height(self);
        // More would be a list to read, and there is a place for that.
        ((room / notices::ROW).max(0.0) as usize).min(3)
    }

    /// The unread notifications of an application, latest first.
    pub fn notices_of<'a>(&'a self, app: &'a App) -> impl Iterator<Item = &'a Notice> {
        let shown = self.config.show_notifications;
        self.unread
            .iter()
            .rev()
            .filter(move |notice| shown && notice.names.iter().any(|name| app.is_called(name)))
    }

    pub fn media_of(&self, app: &App) -> Option<&Media> {
        self.media.as_ref().filter(|media| {
            let player = self.player.0.as_ref();
            self.config.show_media
                && !media.title.is_empty()
                && player.is_some_and(|player| player.id == app.id)
        })
    }

    // Sizes

    pub fn resize(&mut self, host: Host, size: (f32, f32)) {
        self.abandon_drag();
        match host {
            Host::Home => {
                self.size = size;
                self.sort_out();
                self.place_favorites(true);
            }
            Host::Sheet => {
                let open = self.sheet_is_open();
                self.sheet_size = size;
                self.sheet.hold(if open { 0.0 } else { size.1 });
                self.measure();
            }
            Host::Card => return,
        }
        self.press = None;
        self.scrub = None;
        self.wave.hold(0.0);
        if self
            .menu
            .as_ref()
            .is_some_and(|menu| menu.host == host && menu.rename.is_none())
        {
            self.close_menu(true);
        }
    }

    fn measure(&mut self) {
        let list = self.list_top(self.apps.len());
        self.scroll.max = (list + 72.0 - self.size.1).max(0.0);
        let cells = self.cells().len().div_ceil(self.columns());
        let height = self.sheet_size.1 - GRID_TOP;
        self.grid.max = (cells as f32 * CELL + 44.0 - height).max(0.0);
        self.grid.pos = self.grid.pos.min(self.grid.max);
    }

    /// Top of an application in the list, without scrolling.
    pub fn list_top(&self, index: usize) -> f32 {
        let sections = self.sections.partition_point(|(_, first)| *first <= index);
        24.0 + index as f32 * ROW + sections.saturating_sub(1) as f32 * SECTION_GAP
    }

    pub fn section_range(&self, section: usize) -> std::ops::Range<usize> {
        let start = self.sections.get(section).map_or(0, |(_, first)| *first);
        let end = self
            .sections
            .get(section + 1)
            .map_or(self.apps.len(), |(_, first)| *first);
        start..end
    }

    /// What the sheet shows.
    pub fn cells(&self) -> &[Arc<App>] {
        if self.query.text.trim().is_empty() {
            &self.apps
        } else {
            &self.results
        }
    }

    fn find(&mut self) {
        self.results = apps::search(&self.all, &self.query.text);
        self.selected = None;
        self.measure();
    }

    // The sheet

    pub fn sheet_is_open(&self) -> bool {
        self.sheet.target < self.sheet_size.1
    }

    /// Whether any part of the sheet is on the screen.
    pub fn sheet_is_visible(&self) -> bool {
        self.sheet.pos < self.sheet_size.1 || self.sheet_is_open()
    }

    fn move_sheet(&mut self, open: bool, speed: f32) {
        if open && self.editing {
            self.stop_editing();
        }
        self.sheet.target = if open { 0.0 } else { self.sheet_size.1 };
        if speed != 0.0 {
            self.sheet.vel = speed.clamp(-6000.0, 6000.0);
        }
        if !open {
            self.set_focus(Focus::None);
        }
    }

    fn set_focus(&mut self, focus: Focus) {
        if focus != self.focus {
            self.focus = focus;
            self.query.preedit.clear();
            self.effects.push(Effect::TextInput(focus != Focus::None));
        }
    }

    /// Clears what belongs to the sheet once nobody sees it any more.
    fn sheet_closed(&mut self) {
        if !self.query.text.is_empty() {
            self.query = Field::default();
            self.find();
        }
        self.selected = None;
        self.grid.jump(0.0);
    }

    fn show_list(&mut self, open: bool) {
        self.list.target = f32::from(u8::from(open));
    }

    /// Back to the start view.
    pub fn go_home(&mut self, at_once: bool) {
        self.close_menu(at_once);
        self.close_card(at_once);
        self.show_list(false);
        self.move_sheet(false, 0.0);
        self.editing = false;
        self.abandon_drag();
        self.press = None;
        self.scrub = None;
        self.selected = None;
        self.wave.target = 0.0;
        self.place_favorites(at_once);
        if at_once {
            self.sheet.hold(self.sheet_size.1);
            self.list.hold(0.0);
            self.wave.hold(0.0);
            self.pulled = None;
            self.sheet_closed();
        }
    }

    pub fn command(&mut self, command: Command) {
        self.cancel();
        match command {
            Command::Home => self.go_home(false),
            Command::Apps | Command::Search => {
                self.close_menu(true);
                self.close_card(false);
                self.move_sheet(true, 0.0);
                if command == Command::Search {
                    self.set_focus(Focus::Search);
                }
            }
        }
    }

    // Time

    /// Advances all motion. Returns whether anything still moves.
    pub fn tick(&mut self, now: Instant) -> bool {
        // After a pause the first step is that of one frame.
        let dt = now.duration_since(self.stepped).as_secs_f32();
        let dt = if dt > 0.1 { 1.0 / 90.0 } else { dt };
        (self.now, self.stepped) = (now, now);

        if let Some(press) = &self.press
            && press.mode == Mode::Pending
            && press.host != Host::Card
            && now.duration_since(press.at) >= LONG_PRESS
        {
            self.long_press();
        }

        if let Some(area) = self.task_area() {
            self.tasks.set_area(area);
        }
        if self.reset.is_some_and(|at| now >= at) {
            self.reset = None;
            self.launching = None;
            self.go_home(true);
        }
        self.follow_scrub(dt);
        let was_visible = self.sheet.pos < self.sheet_size.1;
        let holds_sheet = self
            .press
            .as_ref()
            .is_some_and(|press| matches!(press.mode, Mode::Sheet { .. } | Mode::Grid { .. }));
        if !holds_sheet {
            self.sheet.step(dt, 0.5);
        }
        if was_visible && self.sheet.resting() && !self.sheet_is_open() {
            self.sheet_closed();
        }
        self.list.step(dt, 0.004);
        self.wave.step(dt, 0.004);
        self.scroll.step(dt);
        self.grid.step(dt);
        let mut moving = (!holds_sheet && !self.sheet.resting())
            || !self.list.resting()
            || !self.wave.resting()
            || self.scroll.moving()
            || self.grid.moving();
        moving |= self.tasks.step(dt, now);
        self.notices.limit = self.notice_limit();
        let held = self.press.as_ref().and_then(|press| match &press.mode {
            Mode::Notice(key) => Some(key.as_str()),
            _ => None,
        });
        moving |= self.notices.step(dt, held);
        moving |= self.step_feedback(dt);
        moving |= self.step_media(dt);
        for place in self.places.values_mut() {
            place.step(dt, 0.3);
            moving |= !place.resting();
        }
        moving |= self.step_card(dt, now);
        if let Some(menu) = &mut self.menu {
            menu.open.step(dt, 0.004);
            moving |= !menu.open.resting();
            if menu.open.resting() && menu.open.target == 0.0 && self.pulled.is_none() {
                self.menu = None;
            }
        }
        if self
            .press
            .as_ref()
            .is_none_or(|press| press.mode != Mode::Row)
            && let Some((_, pull)) = &mut self.pulled
        {
            pull.step(dt, 0.3);
            moving |= !pull.resting();
            if pull.resting() {
                self.pulled = None;
            }
        }
        if let Some(launching) = &mut self.launching {
            launching.lift.step(dt, 0.004);
            moving |= !launching.lift.resting();
            if launching.done.is_some_and(|done| now >= done) {
                self.launching = None;
                self.go_home(true);
            } else if now.duration_since(launching.at) >= LAUNCH_LIMIT {
                self.launching = None;
            }
        }
        self.cards.retain(|card| card.until > now);
        if self.raised.is_some_and(|at| now >= at + RAISE_LIMIT) {
            // It did not help. Starting it again may.
            self.raised = None;
            if let Some(app) = self.player.0.clone() {
                self.open(app);
            }
        }
        moving
    }

    /// When the next `tick` is needed although nothing moves.
    pub fn next_wake(&self) -> Option<Instant> {
        let press = self
            .press
            .as_ref()
            .filter(|press| press.mode == Mode::Pending && press.host != Host::Card)
            .map(|press| press.at + LONG_PRESS);
        let launching = self
            .launching
            .as_ref()
            .map(|launching| launching.done.unwrap_or(launching.at + LAUNCH_LIMIT));
        let cards = self.cards.iter().map(|card| card.until).min();
        let tasks = self.tasks.next_wake();
        let raised = self.raised.map(|at| at + RAISE_LIMIT);
        [press, launching, cards, tasks, raised, self.reset, self.card_wake()]
            .into_iter()
            .flatten()
            .min()
    }

    /// Moves the list or the grid to the letter under the finger.
    fn follow_scrub(&mut self, dt: f32) {
        let Some(scrub) = &self.scrub else { return };
        let range = self.section_range(scrub.letter);
        match scrub.host {
            Host::Home => {
                let first = self.list_top(range.start);
                let last = self.list_top(range.end.max(1) - 1) + ROW;
                let height = last - first;
                let (top, bottom) = (20.0, self.size.1 - 28.0);
                if height > bottom - top && scrub.inside {
                    // The section is longer than the screen: move on near the ends.
                    let speed = if scrub.y < top + 70.0 {
                        -500.0
                    } else if scrub.y > bottom - 70.0 {
                        500.0
                    } else {
                        0.0
                    };
                    let target = (self.scroll.pos + speed * dt).clamp(first - top, last - bottom);
                    if speed != 0.0 {
                        self.scroll.jump(target);
                    }
                    return;
                }
                // The first application is level with the finger if there is room below it.
                let level = self.layout().strip.center(scrub.letter) - ROW / 2.0;
                let level = level.min(bottom - height).max(top);
                self.scroll.glide_to(first - level);
            }
            Host::Sheet | Host::Card => {
                let row = (range.start / self.columns()) as f32 * CELL;
                self.grid.glide_to((row - CELL).clamp(0.0, self.grid.max));
            }
        }
    }

    // Feedback

    fn step_feedback(&mut self, dt: f32) -> bool {
        let pressed = self
            .press
            .as_ref()
            .filter(|press| press.shows())
            .and_then(|press| Some((press.host, press.target.clone()?)));
        for feedback in &mut self.feedback {
            feedback.strength.target = 0.0;
        }
        if let Some((host, target)) = pressed {
            let same = |f: &&mut Feedback| f.host == host && f.target == target;
            if let Some(feedback) = self.feedback.iter_mut().find(same) {
                feedback.strength.target = 1.0;
            } else {
                // Part of it is there with the first frame, so that a short tap shows, too.
                let mut strength = Spring::new(0.4, 36.0, 1.0);
                strength.target = 1.0;
                self.feedback.push(Feedback {
                    host,
                    target,
                    strength,
                });
            }
        }
        for feedback in &mut self.feedback {
            feedback.strength.step(dt, 0.01);
        }
        self.feedback
            .retain(|f| !(f.strength.resting() && f.strength.target == 0.0));
        self.feedback.iter().any(|f| !f.strength.resting())
    }

    /// How far something looks pressed, from 0 to 1.
    pub fn pressed(&self, host: Host, target: &Target) -> f32 {
        self.feedback
            .iter()
            .find(|f| f.host == host && f.target == *target)
            .map_or(0.0, |f| f.strength.pos.clamp(0.0, 1.0))
    }

    fn step_media(&mut self, dt: f32) -> bool {
        let shown = self.config.show_media && self.media.is_some();
        self.media_shown.target = f32::from(u8::from(shown));
        // Nobody sees the way there.
        if self.tasks.covered() {
            self.media_shown.hold(self.media_shown.target);
        }
        self.media_shown.step(dt, 0.004);
        if self.media_shown.resting() && !shown {
            self.last_media = None;
        }
        !self.media_shown.resting()
    }

    /// What the card about media shows, also while it goes away.
    pub fn shown_media(&self) -> Option<&Media> {
        let current = self.media.as_ref().filter(|_| self.config.show_media);
        current.or(self.last_media.as_ref())
    }

    /// Where the open windows have their icon on the home view, for the compositor: windows go there and come from
    /// there. Left, top, width and height on the surface.
    pub fn icon_places(&self) -> Vec<(u32, [i32; 4])> {
        let rect = |x: f32, y: f32, w: f32, h: f32| {
            [x, y + self.inset, w, h].map(|value| value.round() as i32)
        };
        if self.sheet_is_visible() || self.list.pos > 0.5 {
            return Vec::new();
        }
        let area = self.task_area();
        let (_, height) = self.favorites_place();
        let (left, _) = self.layout().rows;
        let mut places = Vec::new();
        for task in &self.tasks.all {
            let favorite = self
                .favorites
                .iter()
                .find(|app| self.tasks.of(app).any(|id| id == task.id));
            if let Some(place) = favorite.and_then(|app| self.places.get(&app.id)) {
                let size = (height * 0.68).round();
                let top = place.target + (height - size) / 2.0;
                places.push((task.id, rect(left, top, size, size)));
            } else if let Some(area) = &area {
                let (x, width) = self.tasks.span(task);
                if x + width > area.left && x < area.right {
                    places.push((task.id, rect(x, area.top, width, area.height)));
                }
            }
        }
        places
    }

    // Launching

    /// What a tap on an application does everywhere: go to its window, or start it if it has none.
    fn open(&mut self, app: Arc<App>) {
        let window = self.tasks.of(&app).next();
        if let Some(window) = window {
            self.set_focus(Focus::None);
            self.effects.push(Effect::Activate(window));
            return;
        }
        let now = self.now;
        self.starting
            .retain(|(_, at)| now.duration_since(*at) < START_LIMIT);
        if self.starting.iter().all(|(id, _)| *id != app.id) {
            self.starting.push((app.id.clone(), now));
            self.launch(app, None);
        }
    }

    /// Starts an application, or another window of it.
    fn launch(&mut self, app: Arc<App>, action: Option<String>) {
        let mut lift = Spring::new(0.0, 24.0, 0.42);
        // A push instead of a target: the icon jumps and lands where it was.
        lift.vel = 9.0;
        lift.target = 0.0;
        lift.pos = 0.02;
        self.launching = Some(Launching {
            id: app.id.clone(),
            at: self.now,
            lift,
            done: None,
        });
        self.set_focus(Focus::None);
        self.effects.push(Effect::Launch { app, action });
    }

    /// Some window opened.
    pub fn window_opened(&mut self) {
        if let Some(launching) = &mut self.launching {
            launching
                .done
                .get_or_insert(self.now + Duration::from_millis(600));
        }
    }

    // Menus

    pub fn save(&mut self) {
        if let Some(handler) = &self.handler {
            use cosmic_config::CosmicConfigEntry;
            if let Err(err) = self.config.write_entry(handler) {
                tracing::error!("cannot save the settings: {err}");
            }
        }
        self.sort_out();
        self.place_favorites(false);
        self.find();
    }

    fn target_app(&self, target: &Target) -> Option<Arc<App>> {
        match target {
            Target::Favorite(i) => self.favorites.get(*i),
            Target::Listed(i) => self.apps.get(*i),
            Target::Cell(i) => self.cells().get(*i),
            Target::Task(id) => self.tasks.find(*id).and_then(|task| task.app.as_ref()),
            _ => None,
        }
        .cloned()
    }

    pub fn all_apps(&self) -> &[Arc<App>] {
        &self.all
    }

    /// What the card of an application offers besides its settings.
    pub fn app_menu(&self, app: &Arc<App>) -> Vec<MenuItem> {
        let item = |label, symbol, action| MenuItem {
            label,
            symbol,
            action,
            on: None,
        };
        let mut items = Vec::new();
        if !app.single_window() {
            let action = MenuAction::NewWindow;
            items.push(item(fl!("new-window"), Symbol::NewWindow, action));
        }
        let new_window = app.new_window();
        let others = app
            .actions
            .iter()
            .filter(|action| Some(*action) != new_window)
            .take(4)
            .map(|action| {
                item(
                    action.name.clone(),
                    Symbol::Open,
                    MenuAction::Launch(action.id.clone()),
                )
            });
        items.extend(others);
        if self.config.is_hidden(&app.id) {
            items.push(item(fl!("show"), Symbol::Show, MenuAction::Show));
        }
        items.push(item(fl!("rename"), Symbol::Edit, MenuAction::Rename));
        if self.favorites.len() > 1 && self.favorites.iter().any(|f| f.id == app.id) {
            items.push(item(fl!("reorder"), Symbol::Grip, MenuAction::EditHome));
        }
        if !self.config.is_hidden(&app.id) {
            items.push(item(fl!("hide"), Symbol::Hide, MenuAction::Hide));
        }
        items
    }

    fn settings_menu(&self) -> Vec<MenuItem> {
        let item = |label, symbol, action, on| MenuItem {
            label,
            symbol,
            action,
            on: Some(on),
        };
        vec![
            item(
                fl!("left-handed"),
                Symbol::Hand,
                MenuAction::LeftHanded,
                self.config.left_handed,
            ),
            item(
                fl!("show-notifications"),
                Symbol::Bell,
                MenuAction::ShowNotifications,
                self.config.show_notifications,
            ),
            item(
                fl!("show-media"),
                Symbol::Note,
                MenuAction::ShowMedia,
                self.config.show_media,
            ),
            item(
                fl!("show-windows"),
                Symbol::Windows,
                MenuAction::ShowWindows,
                self.config.show_windows,
            ),
        ]
    }

    fn open_home_menu(&mut self, anchor: [f32; 4], settings: bool) {
        let item = |label, symbol, action| MenuItem {
            label,
            symbol,
            action,
            on: None,
        };
        let (title, items) = if settings {
            (fl!("settings"), self.settings_menu())
        } else {
            let items = vec![
                item(fl!("edit-home"), Symbol::Edit, MenuAction::EditHome),
                item(fl!("wallpaper"), Symbol::Wallpaper, MenuAction::Wallpaper),
                item(fl!("settings"), Symbol::Settings, MenuAction::Settings),
            ];
            (String::new(), items)
        };
        let mut open = Spring::new(0.0, 26.0, 0.9);
        open.target = 1.0;
        self.menu = Some(Menu {
            host: Host::Home,
            app: None,
            title,
            items,
            rename: None,
            anchor,
            open,
        });
    }

    pub fn pin(&mut self, id: &str) {
        self.config.pin(id);
        self.cards
            .retain(|card| card.kind != CardKind::NewApp(id.to_owned()));
    }

    pub fn close_menu(&mut self, at_once: bool) {
        if self.focus == Focus::Rename {
            self.set_focus(Focus::None);
        }
        if at_once {
            self.menu = None;
        } else if let Some(menu) = &mut self.menu {
            menu.open.target = 0.0;
        }
    }

    pub fn menu_action(&mut self, index: usize) {
        let Some(menu) = &mut self.menu else { return };
        let Some(action) = menu.items.get(index).map(|item| item.action.clone()) else {
            return;
        };
        let app = menu.app.clone();
        let anchor = menu.anchor;
        let id = app.as_ref().map(|app| app.id.clone()).unwrap_or_default();
        match action {
            MenuAction::Nothing => return,
            MenuAction::Launch(action) => {
                if let Some(app) = app {
                    self.launch(app, Some(action));
                }
            }
            MenuAction::NewWindow => {
                if let Some(app) = app {
                    let action = app.new_window().map(|action| action.id.clone());
                    self.launch(app, action);
                }
            }
            MenuAction::Hide => {
                self.config.hide(&id);
                self.save();
            }
            MenuAction::Show => {
                self.config.unhide(&id);
                self.save();
            }
            MenuAction::EditHome => {
                self.move_sheet(false, 0.0);
                self.show_list(false);
                self.editing = true;
                self.place_favorites(false);
            }
            MenuAction::Rename => {
                menu.rename = Some(Field {
                    text: app.map(|app| app.name.clone()).unwrap_or_default(),
                    preedit: String::new(),
                });
                menu.items = vec![MenuItem {
                    label: fl!("done"),
                    symbol: Symbol::Check,
                    action: MenuAction::ApplyName,
                    on: None,
                }];
                self.set_focus(Focus::Rename);
                return;
            }
            MenuAction::ApplyName => {
                let name = menu
                    .rename
                    .take()
                    .map(|field| field.text)
                    .unwrap_or_default();
                self.config.rename(&id, &name);
                self.save();
                // The original name is only in the desktop file.
                self.set_apps(apps::load(&self.config));
            }
            MenuAction::Wallpaper => {
                self.effects.push(Effect::Run(vec![
                    "cosmic-settings".into(),
                    "wallpaper".into(),
                ]));
            }
            MenuAction::Settings => {
                self.open_home_menu(anchor, true);
                return;
            }
            MenuAction::LeftHanded
            | MenuAction::ShowNotifications
            | MenuAction::ShowMedia
            | MenuAction::ShowWindows => {
                let value = match action {
                    MenuAction::LeftHanded => &mut self.config.left_handed,
                    MenuAction::ShowNotifications => &mut self.config.show_notifications,
                    MenuAction::ShowWindows => &mut self.config.show_windows,
                    _ => &mut self.config.show_media,
                };
                *value = !*value;
                self.save();
                self.place_favorites(true);
                let items = self.settings_menu();
                if let Some(menu) = &mut self.menu {
                    menu.items = items;
                }
                return;
            }
        }
        self.close_menu(false);
    }

    // Touch and mouse

    fn inset_of(&self, host: Host) -> f32 {
        if host == Host::Home { self.inset } else { 0.0 }
    }

    /// Which of the two surfaces takes text and keys. The compositor gives the focus to a home screen that insists.
    pub fn wants_keys(&self, host: Host) -> bool {
        match host {
            Host::Sheet => self.sheet_is_open(),
            Host::Home => self.focus == Focus::Rename && !self.sheet_is_open(),
            Host::Card => false,
        }
    }

    fn target_at(&self, host: Host, x: f32, y: f32) -> Option<Target> {
        if host == Host::Card {
            return self.card_hit(x, y);
        }
        self.hit(host, x, y).map(|hit| hit.target.clone())
    }

    fn hit(&self, host: Host, x: f32, y: f32) -> Option<&Hit> {
        self.hits[host as usize]
            .iter()
            .rev()
            .find(|hit| x >= hit.x && x < hit.x + hit.w && y >= hit.y && y < hit.y + hit.h)
    }

    pub fn down(&mut self, host: Host, finger: Option<i32>, x: f32, y: f32) {
        let y = y - self.inset_of(host);
        // One finger at a time, and the last one counts. The end of an earlier touch may never have arrived, for example
        // because the compositor took it for a gesture. Waiting for it would make the screen deaf.
        let dragging = self.dragged.is_some();
        if dragging {
            // The palm of the hand may touch the screen, too. The row stays where it was brought.
            self.drop_dragged();
        }
        self.cancel();
        let target = self.target_at(host, x, y);
        let mut mode = Mode::Pending;
        // A touch stops what is still rolling, and is no tap then.
        if self.scroll.vel.abs() > 60.0 && host == Host::Home {
            self.scroll.jump(self.scroll.pos);
            mode = Mode::List {
                from: self.scroll.pos,
            };
        } else if self.tasks.scroll.vel.abs() > 60.0 && host == Host::Home && self.on_tasks(x, y) {
            self.tasks.scroll.jump(self.tasks.scroll.pos);
            mode = Mode::Tasks {
                from: self.tasks.scroll.pos,
            };
        } else if self.grid.vel.abs() > 60.0 && host == Host::Sheet {
            self.grid.jump(self.grid.pos);
            mode = Mode::Grid {
                from: self.grid.pos,
            };
        } else if host == Host::Sheet && !self.sheet.resting() {
            // Catch the moving sheet.
            mode = Mode::Sheet {
                from: self.sheet.pos,
            };
            self.sheet.hold(self.sheet.pos);
        } else if target == Some(Target::Outside) {
            // This closes the menu and is good for nothing else, whatever the finger does then.
            self.close_menu(false);
            self.close_card(false);
            mode = Mode::Over;
        } else if target == Some(Target::Alphabet) && !self.sections.is_empty() {
            mode = Mode::Scrub;
            self.start_scrub(host, x, y);
        } else if let Some(Target::Grip(i)) = target
            && let Some(lifted) = self.lift(i, y)
        {
            // There is nothing else to do with a handle, so it does not wait for a movement.
            mode = lifted;
        } else if dragging {
            // Nor does it press anything.
            mode = Mode::Over;
        }
        let mut velocity = Velocity::default();
        velocity.push(self.touched, x, y);
        self.press = Some(Press {
            finger,
            host,
            target,
            start: (x, y),
            at: self.now,
            velocity,
            mode,
        });
        self.selected = None;
    }

    fn start_scrub(&mut self, host: Host, x: f32, y: f32) {
        if host == Host::Home {
            if self.list.target == 0.0 {
                // Begin near the letter instead of rolling through the whole list.
                let letter = self.layout().strip.letter_at(y);
                let first = self.list_top(self.section_range(letter).start);
                let level = self.layout().strip.center(letter) - ROW / 2.0;
                self.scroll.jump(first - level + 60.0);
            }
            self.show_list(true);
        }
        self.wave_host = host;
        self.wave.target = 1.0;
        self.scrub = Some(Scrub {
            host,
            letter: 0,
            inside: false,
            row: None,
            x,
            y,
        });
        self.move_scrub(x, y);
    }

    fn move_scrub(&mut self, x: f32, y: f32) {
        let layout = self.layout();
        let Some(host) = self.scrub.as_ref().map(|scrub| scrub.host) else {
            return;
        };
        let (strip, edge) = match host {
            Host::Home => (layout.strip, self.size.0),
            Host::Sheet | Host::Card => (self.sheet_strip(), self.sheet_size.0),
        };
        let distance = if layout.left { x } else { edge - x };
        let row = (host == Host::Home).then(|| self.listed_at(x, y)).flatten();
        let scrub = self.scrub.as_mut().unwrap();
        (scrub.x, scrub.y) = (x, y);
        // Leaving takes a clear movement, and so does coming back.
        let limit = if scrub.inside {
            STRIP_ZONE + 12.0
        } else {
            STRIP_ZONE + 44.0
        };
        scrub.inside = distance > limit;
        if scrub.inside {
            scrub.row = row;
        } else {
            scrub.row = None;
            scrub.letter = strip.letter_at(y);
            self.wave_y = y;
        }
        self.wave.target = if scrub.inside { 0.45 } else { 1.0 };
    }

    /// The application of the list at this place.
    fn listed_at(&self, x: f32, y: f32) -> Option<usize> {
        let (left, right) = self.layout().rows;
        if x < left - 40.0 || x > right + 40.0 {
            return None;
        }
        let y = y + self.scroll.pos;
        (0..self.apps.len()).find(|i| (self.list_top(*i)..self.list_top(*i) + ROW).contains(&y))
    }

    pub fn moved(&mut self, host: Host, finger: Option<i32>, x: f32, y: f32) {
        let y = y - self.inset_of(host);
        let touched = self.touched;
        let Some(press) = self.press.as_mut().filter(|press| press.finger == finger) else {
            if finger.is_none() {
                self.hover = self.target_at(host, x, y).map(|target| (host, target));
            }
            return;
        };
        press.velocity.push(touched, x, y);
        let (dx, dy) = (x - press.start.0, y - press.start.1);
        let slop = if press.target == Some(Target::Recents) {
            BUTTON_SLOP
        } else {
            SLOP
        };
        if press.mode == Mode::Pending && dx.abs().max(dy.abs()) > slop {
            self.decide(dx, dy);
            if self.press.as_ref().is_some_and(Press::pulls_card) {
                // It starts from where the finger is now.
                if let Some(press) = &mut self.press {
                    press.start.1 = y;
                }
                return;
            }
        }
        let Some(press) = &self.press else { return };
        match press.mode.clone() {
            Mode::Pending | Mode::Over => {}
            Mode::Slider => self.slide(x, false),
            Mode::Pull => self.pull_card(dy),
            Mode::Menu => {
                if dx.abs().max(dy.abs()) > SLOP {
                    let entry = self.hit(host, x, y).map(|hit| hit.target.clone());
                    let entry = entry.filter(|target| matches!(target, Target::MenuItem(_)));
                    if let Some(press) = &mut self.press {
                        press.target = entry;
                    }
                }
            }
            Mode::Scrub => self.move_scrub(x, y),
            Mode::Sheet { from } => {
                self.sheet.hold((from + dy).clamp(0.0, self.sheet_size.1));
            }
            Mode::List { from } => self.scroll.drag(from - dy),
            Mode::Grid { from } => {
                let raw = from - dy;
                if raw < 0.0 {
                    self.grid.jump(0.0);
                    self.sheet.hold((-raw).min(self.sheet_size.1));
                } else {
                    self.sheet.hold(0.0);
                    self.grid.drag(raw);
                }
            }
            Mode::Row => {
                let pull = if dx.abs() > ROW_SWIPE {
                    (ROW_SWIPE + rubber_band(dx.abs() - ROW_SWIPE, 60.0)).copysign(dx)
                } else {
                    dx
                };
                if let Some((_, spring)) = &mut self.pulled {
                    spring.hold(pull);
                }
            }
            Mode::Reorder { grab } => self.reorder(y - grab),
            Mode::Tasks { from } => self.tasks.scroll.drag(from + dx),
            Mode::Task(id) => self.tasks.drag(id, dy),
            Mode::Notice(key) => self.notices.drag(&key, dx),
        }
    }

    /// The finger moved far enough to tell what it wants.
    fn decide(&mut self, dx: f32, dy: f32) {
        let Some(press) = &self.press else { return };
        let (host, target, start) = (press.host, press.target.clone(), press.start);
        let vertical = dy.abs() > dx.abs();
        let is_app = matches!(
            target,
            Some(Target::Favorite(_) | Target::Listed(_) | Target::Cell(_))
        );
        let mode = if host == Host::Card {
            if !vertical && target == Some(Target::Part(Part::Slider)) {
                Mode::Slider
            } else if vertical {
                Mode::Pull
            } else {
                Mode::Over
            }
        } else if self.menu.is_some() || target == Some(Target::Recents) {
            Mode::Over
        } else if self.editing {
            match target {
                // The compositor leaves this gesture to the home screen when that is in front already.
                _ if vertical && dy < 0.0 && start.1 > self.size.1 + self.below - HOME_EDGE => {
                    self.stop_editing();
                    Mode::Over
                }
                Some(Target::Favorite(i) | Target::Remove(i)) => {
                    self.lift(i, start.1).unwrap_or(Mode::Over)
                }
                _ => Mode::Over,
            }
        } else if !vertical && is_app {
            let target = target.clone().unwrap();
            if self.target_app(&target).is_some() {
                self.pulled = Some((target, Spring::new(0.0, 26.0, 0.8)));
                Mode::Row
            } else {
                Mode::Over
            }
        } else if !vertical && host == Host::Home && self.on_tasks(start.0, start.1) {
            Mode::Tasks {
                from: self.tasks.scroll.pos,
            }
        } else if !vertical {
            match target {
                Some(Target::Notice(key) | Target::CloseNotice(key)) => Mode::Notice(key),
                _ => Mode::Over,
            }
        } else if let Some(Target::Task(id)) = target {
            Mode::Task(id)
        } else {
            match host {
                Host::Sheet => match target {
                    Some(Target::SearchField | Target::SheetHeader | Target::ClearSearch) => {
                        Mode::Sheet {
                            from: self.sheet.pos,
                        }
                    }
                    _ => Mode::Grid {
                        from: self.grid.pos,
                    },
                },
                Host::Card => Mode::Over,
                Host::Home => {
                    let (left, right) = self.layout().rows;
                    if self.list.target == 1.0 && start.0 > left - 60.0 && start.0 < right + 60.0 {
                        Mode::List {
                            from: self.scroll.pos,
                        }
                    } else if dy < 0.0 {
                        Mode::Sheet {
                            from: self.sheet_size.1,
                        }
                    } else {
                        Mode::Over
                    }
                }
            }
        };
        if let Some(press) = &mut self.press {
            press.mode = mode;
        }
    }

    fn stop_editing(&mut self) {
        self.editing = false;
        self.place_favorites(false);
    }

    /// Takes hold of a favourite. `y` is where the finger touched it.
    fn lift(&mut self, index: usize, y: f32) -> Option<Mode> {
        let id = self.favorites.get(index)?.id.clone();
        let place = self.places.get_mut(&id)?;
        let top = place.pos;
        place.hold(top);
        self.dragged = Some((id, top));
        Some(Mode::Reorder { grab: y - top })
    }

    /// Puts the dragged favourite where the finger is. The others make room.
    fn reorder(&mut self, top: f32) {
        let (first, row) = self.favorites_place();
        let Some((id, wanted)) = &mut self.dragged else {
            return;
        };
        *wanted = top;
        // It may have been uninstalled in the meantime.
        let Some(from) = self.favorites.iter().position(|app| app.id == *id) else {
            return;
        };
        let last = first + (self.favorites.len() - 1) as f32 * row;
        let place = if top < first {
            first + rubber_band(top - first, 60.0)
        } else if top > last {
            last + rubber_band(top - last, 60.0)
        } else {
            top
        };
        if let Some(spring) = self.places.get_mut(id) {
            spring.hold(place);
        }
        let to = order::slot(place, first, row, self.favorites.len(), from);
        if from != to {
            order::shift(&mut self.favorites, from, to);
            self.place_favorites(false);
        }
    }

    /// Lets go of the dragged favourite and returns to the order that is saved.
    fn abandon_drag(&mut self) {
        if self.dragged.take().is_some() {
            self.sort_out();
        }
    }

    /// Leaves the dragged favourite at its new place and saves the order.
    fn drop_dragged(&mut self) {
        self.dragged = None;
        let shown: Vec<_> = self.favorites.iter().map(|app| app.id.clone()).collect();
        let before = order::unique(&self.config.favorites);
        self.config.reorder(&shown);
        if self.config.favorites == before {
            self.place_favorites(false);
        } else {
            self.save();
        }
    }

    pub fn up(&mut self, finger: Option<i32>) {
        if self
            .press
            .as_ref()
            .is_none_or(|press| press.finger != finger)
        {
            return;
        }
        let press = self.press.take().unwrap();
        let (vx, vy) = press.velocity.at(self.touched);
        match press.mode.clone() {
            Mode::Pending => self.tap(press.host, press.target, press.start),
            Mode::Over => {}
            Mode::Slider => self.slid(),
            Mode::Pull => self.drop_card(vy),
            Mode::Menu => {
                // Without a movement, or beside the entries, the menu stays for a tap.
                if let Some(Target::MenuItem(i)) = press.target {
                    self.menu_action(i);
                }
            }
            Mode::Scrub => self.end_scrub(),
            Mode::Sheet { from } => {
                let height = self.sheet_size.1;
                let open = if vy.abs() > 350.0 {
                    vy < 0.0
                } else if from >= height {
                    self.sheet.pos < height * 0.82
                } else {
                    self.sheet.pos < height * 0.25
                };
                self.move_sheet(open, vy);
            }
            Mode::List { .. } => self.scroll.release(-vy),
            Mode::Grid { .. } => {
                if self.sheet.pos > 0.0 {
                    let open = if vy.abs() > 350.0 {
                        vy < 0.0
                    } else {
                        self.sheet.pos < self.sheet_size.1 * 0.25
                    };
                    self.grid.release(0.0);
                    self.move_sheet(open, vy);
                } else {
                    self.sheet.hold(0.0);
                    self.grid.release(-vy);
                }
            }
            Mode::Row => {
                let pull = self.pulled.as_ref().map_or(0.0, |(_, pull)| pull.pos);
                let open = if vx.abs() > 400.0 {
                    vx.signum() == pull.signum()
                } else {
                    pull.abs() > ROW_SWIPE * 0.5
                };
                let mut app = None;
                if let Some((target, spring)) = &mut self.pulled {
                    spring.target = 0.0;
                    spring.vel = vx.clamp(-2500.0, 2500.0);
                    app = Some(target.clone());
                }
                let app = app.and_then(|target| self.target_app(&target));
                if let Some(app) = app.filter(|_| open) {
                    self.open_card(app, false);
                }
            }
            Mode::Tasks { .. } => self.tasks.scroll.release(vx),
            Mode::Notice(key) => {
                let ids = self.notices.drop(&key, vx, self.layout().column.1);
                self.dismiss(ids);
            }
            Mode::Task(id) => {
                if self.tasks.drop_card(id, vy, self.now) {
                    self.effects.push(Effect::Close(id));
                }
            }
            Mode::Reorder { .. } => self.drop_dragged(),
        }
    }

    /// Opens the panel with all notifications.
    fn open_panel(&mut self) {
        let command = ["cosmic-ext-tablet-shade", "open"].map(Into::into);
        self.effects.push(Effect::Run(command.into()));
    }

    fn dismiss(&mut self, ids: Vec<u32>) {
        if !ids.is_empty() {
            self.effects.push(Effect::Dismiss(ids));
        }
    }

    fn end_scrub(&mut self) {
        self.wave.target = 0.0;
        let Some(scrub) = self.scrub.take() else {
            return;
        };
        if scrub.host == Host::Sheet {
            return;
        }
        let row = scrub.row.and_then(|row| self.apps.get(row)).cloned();
        if let Some(app) = row {
            self.open(app);
        } else if scrub.inside {
            // Lifted away from the list: nothing was wanted.
            self.show_list(false);
        }
        let target = self.scroll.pos;
        self.scroll.glide_to(target.clamp(0.0, self.scroll.max));
    }

    /// The compositor took the finger over, for example for a gesture from the edge.
    pub fn cancel(&mut self) {
        let Some(press) = self.press.take() else {
            return;
        };
        match press.mode.clone() {
            Mode::Scrub => {
                self.scrub = None;
                self.wave.target = 0.0;
                self.show_list(false);
            }
            Mode::Sheet { from } => self.move_sheet(from < self.sheet_size.1, 0.0),
            Mode::Grid { .. } => {
                self.grid.release(0.0);
                self.move_sheet(true, 0.0);
            }
            Mode::List { .. } => self.scroll.release(0.0),
            Mode::Row => {
                if let Some((_, spring)) = &mut self.pulled {
                    spring.target = 0.0;
                }
            }
            Mode::Tasks { .. } => self.tasks.scroll.release(0.0),
            Mode::Notice(key) => _ = self.notices.drop(&key, 0.0, f32::MAX),
            Mode::Task(id) => _ = self.tasks.drop_card(id, f32::MAX, self.now),
            Mode::Reorder { .. } => {
                self.abandon_drag();
                self.place_favorites(false);
            }
            Mode::Menu => self.close_menu(false),
            Mode::Slider => self.slid(),
            Mode::Pull => self.drop_card(0.0),
            Mode::Pending | Mode::Over => {}
        }
    }

    pub fn mouse_left(&mut self) {
        self.hover = None;
    }

    /// The right mouse button does what holding a finger does.
    pub fn right_click(&mut self, host: Host, x: f32, y: f32) {
        if self.editing {
            return;
        }
        self.press = None;
        self.down(host, None, x, y);
        if self
            .press
            .as_ref()
            .is_some_and(|press| press.mode == Mode::Pending)
        {
            self.long_press();
        }
        self.press = None;
    }

    pub fn wheel(&mut self, host: Host, x: f32, y: f32, delta: f32) {
        if self.menu.is_some() || self.press.is_some() || self.editing {
            return;
        }
        match host {
            Host::Card => {}
            Host::Sheet if delta < 0.0 && self.grid.pos <= 0.0 => self.move_sheet(false, 0.0),
            Host::Sheet => self
                .grid
                .jump((self.grid.pos + delta).clamp(0.0, self.grid.max)),
            Host::Home => {
                let (left, right) = self.layout().rows;
                if self.list.target == 1.0 && x > left - 60.0 && x < right + 60.0 {
                    self.scroll
                        .jump((self.scroll.pos + delta).clamp(0.0, self.scroll.max));
                } else if self.on_tasks(x, y - self.inset) {
                    let scroll = &mut self.tasks.scroll;
                    scroll.jump((scroll.pos + delta).clamp(0.0, scroll.max));
                } else if delta > 0.0 {
                    self.move_sheet(true, 0.0);
                }
            }
        }
    }

    fn long_press(&mut self) {
        let Some(press) = &mut self.press else { return };
        press.mode = Mode::Over;
        let (host, target, (x, y)) = (press.host, press.target.clone(), press.start);
        if self.menu.is_some() || host == Host::Card {
            return;
        }
        if self.editing {
            if let Some(Target::Favorite(i)) = target
                && let Some(lifted) = self.lift(i, y)
                && let Some(press) = &mut self.press
            {
                press.mode = lifted;
            }
            return;
        }
        // The menu keeps clear of the finger.
        let around = [x - FINGER, y - FINGER, 2.0 * FINGER, 2.0 * FINGER];
        match target {
            Some(
                target @ (Target::Favorite(_)
                | Target::Listed(_)
                | Target::Cell(_)
                | Target::Task(_)),
            ) => {
                if let Some(app) = self.target_app(&target) {
                    self.open_card(app, false);
                }
                // The card is a surface of its own, and this finger stays with the one below.
                return;
            }
            None if host == Host::Home && self.list.target == 0.0 => {
                self.open_home_menu(around, false)
            }
            _ => return,
        }
        if let Some(press) = &mut self.press
            && self.menu.is_some()
        {
            press.mode = Mode::Menu;
        }
    }

    fn tap(&mut self, host: Host, target: Option<Target>, at: (f32, f32)) {
        match target {
            Some(Target::Part(part)) => self.card_tap(part, at),
            Some(target @ (Target::Favorite(_) | Target::Listed(_) | Target::Cell(_))) => {
                if !self.editing
                    && let Some(app) = self.target_app(&target)
                {
                    self.open(app);
                }
            }
            Some(Target::Alphabet | Target::MenuBody | Target::SheetHeader | Target::Grip(_)) => {}
            Some(Target::Media(command)) => self.effects.push(Effect::Media(command)),
            Some(Target::Like) => self.like(),
            Some(Target::RowMedia) => self.effects.push(Effect::Media(MediaCommand::PlayPause)),
            Some(Target::OpenPlayer) => self.open_player(),
            Some(Target::Notifications) => self.open_panel(),
            Some(Target::Recents) => self.effects.push(Effect::Recents),
            Some(Target::Notice(key)) => {
                let app = self.notices.get(&key).map(|group| group.app.clone());
                match app {
                    Some(Some(app)) => {
                        let ids = self.notices.dismiss(&key, self.layout().column.1);
                        self.dismiss(ids);
                        self.open(app);
                    }
                    // The panel has the buttons that came with it.
                    Some(None) => self.open_panel(),
                    None => {}
                }
            }
            Some(Target::CloseNotice(key)) => {
                let ids = self.notices.dismiss(&key, self.layout().column.1);
                self.dismiss(ids);
            }
            Some(Target::Card(i)) => {
                let Some(card) = self.cards.get(i).cloned() else {
                    return;
                };
                match card.kind {
                    CardKind::NewApp(id) => {
                        if let Some(app) = self.app(&id).cloned() {
                            self.open(app);
                        }
                    }
                    CardKind::Download(path) | CardKind::Storage(path) => {
                        self.effects.push(Effect::Run(vec![
                            "xdg-open".into(),
                            path.to_string_lossy().into_owned(),
                        ]));
                        self.cards.remove(i);
                    }
                }
            }
            Some(Target::CardButton(i)) => {
                if let Some(CardKind::NewApp(id)) = self.cards.get(i).map(|card| card.kind.clone())
                {
                    self.config.pin(&id);
                    self.cards.remove(i);
                    self.save();
                }
            }
            Some(Target::Task(id)) => self.effects.push(Effect::Activate(id)),
            Some(Target::CloseCard(i)) => {
                if i < self.cards.len() {
                    self.cards.remove(i);
                }
            }
            Some(Target::MenuItem(i)) => self.menu_action(i),
            Some(Target::MenuField) => {
                self.focus = Focus::None;
                self.set_focus(Focus::Rename);
            }
            Some(Target::Outside) => self.close_menu(false),
            Some(Target::Remove(i)) => {
                if let Some(app) = self.favorites.get(i) {
                    let id = app.id.clone();
                    self.config.unpin(&id);
                    self.save();
                }
            }
            Some(Target::Done) => self.stop_editing(),
            Some(Target::SearchField) => {
                // Ask again even if the field has the focus: the keyboard may have been closed.
                self.focus = Focus::None;
                self.set_focus(Focus::Search);
            }
            Some(Target::ClearSearch) => {
                self.query = Field::default();
                self.find();
            }
            None => {
                if self.editing {
                    self.stop_editing();
                } else if host == Host::Home {
                    self.show_list(false);
                }
            }
        }
    }

    // Keyboard

    fn field(&mut self) -> &mut Field {
        match &mut self.menu {
            Some(Menu {
                rename: Some(field),
                ..
            }) => field,
            _ => &mut self.query,
        }
    }

    pub fn renaming(&self) -> bool {
        self.menu.as_ref().is_some_and(|menu| menu.rename.is_some())
    }

    pub fn key(&mut self, key: Key<'_>) {
        match key {
            Key::Escape => {
                if self.card.is_some() {
                    self.close_card(false);
                } else if self.menu.is_some() {
                    self.close_menu(false);
                } else if self.sheet_is_open() && !self.query.text.is_empty() {
                    self.query = Field::default();
                    self.find();
                } else {
                    self.go_home(false);
                }
            }
            Key::Enter => {
                if self.renaming() {
                    self.menu_action(0);
                } else if self.menu.is_some() {
                } else if self.sheet_is_open() {
                    let typed = !self.query.text.trim().is_empty();
                    let chosen = self.selected.or(typed.then_some(0));
                    if let Some(app) = chosen.and_then(|i| self.cells().get(i)).cloned() {
                        self.open(app);
                    }
                } else if let Some(app) = self.selected.and_then(|i| self.favorites.get(i)).cloned()
                {
                    self.open(app);
                }
            }
            Key::Backspace => {
                self.field().text.pop();
                self.typed();
            }
            Key::Text(text) => {
                if self.menu.is_some() && !self.renaming() {
                    return;
                }
                self.field().text.push_str(text);
                self.typed();
            }
            Key::Up | Key::Down | Key::Left | Key::Right => self.arrow(key),
        }
    }

    fn typed(&mut self) {
        if !self.renaming() {
            if !self.query.text.is_empty() && !self.sheet_is_open() {
                self.move_sheet(true, 0.0);
            }
            self.grid.jump(0.0);
            self.find();
        }
    }

    fn arrow(&mut self, key: Key<'_>) {
        if self.menu.is_some() {
            return;
        }
        let sheet = self.sheet_is_open();
        let (count, columns) = if sheet {
            (self.cells().len(), self.columns())
        } else {
            (self.favorites.len(), 1)
        };
        if count == 0 {
            return;
        }
        let last = count - 1;
        let selected = match (self.selected, key) {
            (None, _) => 0,
            (Some(i), Key::Up) => i.saturating_sub(columns),
            (Some(i), Key::Down) => (i + columns).min(last),
            (Some(i), Key::Left) if sheet => i.saturating_sub(1),
            (Some(i), Key::Right) if sheet => (i + 1).min(last),
            (Some(i), _) => i,
        };
        self.selected = Some(selected);
        if sheet {
            let top = (selected / columns) as f32 * CELL;
            let height = self.sheet_size.1 - GRID_TOP - 44.0;
            let pos = self.grid.pos.clamp(top + CELL - height, top.max(0.0));
            if pos != self.grid.pos {
                self.grid.glide_to(pos.clamp(0.0, self.grid.max));
            }
        }
    }

    /// Text from the input method.
    pub fn compose(&mut self, delete_before: usize, commit: &str, preedit: String) {
        let field = self.field();
        // The length is in bytes and may not end between characters if the input method is confused.
        let mut end = field.text.len().saturating_sub(delete_before);
        while !field.text.is_char_boundary(end) {
            end -= 1;
        }
        field.text.truncate(end);
        field.text.push_str(commit);
        field.preedit = preedit;
        self.typed();
    }

    /// The text before the cursor, for the input method.
    pub fn typed_text(&self) -> &str {
        match &self.menu {
            Some(Menu {
                rename: Some(field),
                ..
            }) => &field.text,
            _ => &self.query.text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_eases_in_and_out_and_then_nothing_moves() {
        let mut state = state();
        let target = Target::Media(MediaCommand::PlayPause);
        let mut now = Instant::now();
        let mut step = |state: &mut State| {
            now += Duration::from_millis(11);
            state.tick(now)
        };
        while step(&mut state) {}
        state.down(Host::Home, Some(1), 50.0, 50.0);
        step(&mut state);
        let first = state.pressed(Host::Home, &target);
        assert!(first > 0.3 && first < 1.0);
        for _ in 0..30 {
            step(&mut state);
        }
        assert_eq!(state.pressed(Host::Home, &target), 1.0);
        state.up(Some(1));
        step(&mut state);
        let after = state.pressed(Host::Home, &target);
        assert!(after > 0.5 && after < 1.0);
        let steps = (0..100).take_while(|_| step(&mut state)).count();
        assert!(steps < 40, "{steps}");
        assert_eq!(state.pressed(Host::Home, &target), 0.0);
        assert!(!step(&mut state));
    }

    /// A home view with one button at the top left.
    fn state() -> State {
        let mut state = State::new(HomeConfig::default(), None);
        state.resize(Host::Home, (1280.0, 760.0));
        state.resize(Host::Sheet, (1280.0, 760.0));
        state.hits[0].push(Hit {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            target: Target::Media(MediaCommand::PlayPause),
        });
        state
    }

    fn taps(state: &mut State) -> usize {
        std::mem::take(&mut state.effects)
            .iter()
            .filter(|effect| matches!(effect, Effect::Media(_)))
            .count()
    }

    #[test]
    fn a_touch_without_an_end_does_not_block_the_next_one() {
        let mut state = state();
        state.down(Host::Home, Some(1), 500.0, 300.0);
        state.down(Host::Home, Some(2), 50.0, 50.0);
        state.up(Some(2));
        assert_eq!(taps(&mut state), 1);
        // The same with the same number for the finger, and after the start of a movement.
        state.down(Host::Home, Some(0), 500.0, 600.0);
        state.moved(Host::Home, Some(0), 500.0, 400.0);
        assert!(state.sheet_is_visible());
        state.down(Host::Home, Some(0), 50.0, 50.0);
        assert!(!state.sheet_is_open());
        state.up(Some(0));
        assert_eq!(taps(&mut state), 1);
    }

    #[test]
    fn the_late_end_of_an_old_touch_changes_nothing() {
        let mut state = state();
        state.down(Host::Home, Some(1), 500.0, 300.0);
        state.down(Host::Home, Some(2), 50.0, 50.0);
        state.up(Some(1));
        assert_eq!(taps(&mut state), 0);
        state.up(Some(2));
        assert_eq!(taps(&mut state), 1);
    }

    /// Moves a finger in steps of 12 ms and lifts it. The events may arrive together.
    fn swipe(state: &mut State, from: (f32, f32), to: (f32, f32), together: bool) {
        let start = state.now;
        let time = |i: u64| start + Duration::from_millis(12 * i);
        state.touched = start;
        state.down(Host::Home, Some(0), from.0, from.1);
        for i in 1..=12 {
            state.touched = time(i);
            state.now = if together { time(12) } else { time(i) };
            let part = i as f32 / 12.0;
            state.moved(
                Host::Home,
                Some(0),
                from.0 + (to.0 - from.0) * part,
                from.1 + (to.1 - from.1) * part,
            );
        }
        state.up(Some(0));
    }

    #[test]
    fn a_swipe_up_opens_all_applications_from_everywhere() {
        for together in [false, true] {
            for from in [(640.0, 700.0), (640.0, 300.0), (50.0, 90.0), (900.0, 400.0)] {
                let mut state = state();
                swipe(&mut state, from, (from.0 + 20.0, from.1 - 250.0), together);
                assert!(state.sheet_is_open(), "{from:?} {together}");
            }
            // Down, sideways and very short is something else.
            for to in [(640.0, 650.0), (940.0, 420.0)] {
                let mut state = state();
                swipe(&mut state, (640.0, 400.0), to, together);
                assert!(!state.sheet_is_open(), "{to:?}");
            }
        }
    }

    fn open_window(state: &mut State, id: u32, active: bool) {
        state.window_changed(Window {
            id,
            active,
            ..Window::default()
        });
    }

    #[test]
    fn a_new_title_alone_is_not_drawn() {
        let mut state = state();
        open_window(&mut state, 1, false);
        let mut window = Window {
            id: 1,
            title: "new".into(),
            ..Window::default()
        };
        assert_eq!(state.retitled(&window), Some(false));
        assert_eq!(state.tasks.find(1).unwrap().title, "new");
        window.active = true;
        assert_eq!(state.retitled(&window), None);
        window.active = false;
        window.app_id = "other".into();
        assert_eq!(state.retitled(&window), None);
        window.id = 2;
        assert_eq!(state.retitled(&window), None);
        // In the row of open windows the title is shown.
        state.config.show_windows = true;
        window = Window {
            id: 1,
            ..Window::default()
        };
        assert!(state.task_area().is_some());
        assert_eq!(state.retitled(&window), None);
    }

    #[test]
    fn open_windows_scroll_close_and_return() {
        let mut state = state();
        state.config.show_windows = true;
        for id in 1..=6 {
            open_window(&mut state, id, false);
        }
        state.tick(Instant::now());
        let area = state.task_area().unwrap();
        let (x, y) = (area.right - 60.0, area.top + 50.0);
        state.hits[0].push(Hit {
            x: x - 50.0,
            y: area.top,
            w: 100.0,
            h: area.height,
            target: Target::Task(1),
        });
        state.down(Host::Home, Some(0), x, y);
        state.up(Some(0));
        assert!(matches!(state.effects[..], [Effect::Activate(1)]));
        state.effects.clear();
        swipe(&mut state, (x, y), (x + 5.0, y - 150.0), false);
        assert!(matches!(state.effects[..], [Effect::Close(1)]));
        assert!(!state.sheet_is_open());
        state.effects.clear();
        swipe(&mut state, (x - 200.0, y), (x, y + 10.0), false);
        assert!(state.tasks.scroll.vel > 0.0 && state.effects.is_empty());
    }

    #[test]
    fn a_window_in_front_brings_back_the_start_view() {
        let mut state = state();
        state.command(Command::Apps);
        open_window(&mut state, 1, true);
        let start = state.now;
        state.tick(start + Duration::from_millis(700));
        assert!(!state.sheet_is_open());
        // A command that comes later is not undone.
        state.command(Command::Apps);
        state.tick(start + Duration::from_millis(2000));
        assert!(state.sheet_is_open());
    }

    /// A home view with two applications: a browser, and a web application made with it.
    fn state_with_apps() -> State {
        use crate::apps::tests::installed;
        let mut state = state();
        let class = Some("brave-browser");
        let mut browser = installed("brave-browser", "brave", class);
        browser.actions = vec![apps::Action {
            id: "new-window".into(),
            name: "New Window".into(),
        }];
        let web = installed("brave-abcd-Default", "brave --app-id=abcd", None);
        state.config.favorites = vec!["brave-browser".into(), "brave-abcd-Default".into()];
        state.set_apps(vec![Arc::new(browser), Arc::new(web)]);
        state.hits[0].clear();
        for i in 0..2 {
            state.hits[0].push(Hit {
                x: 800.0,
                y: 100.0 + 68.0 * i as f32,
                w: 400.0,
                h: 68.0,
                target: Target::Favorite(i),
            });
        }
        state
    }

    fn window(state: &mut State, id: u32, app: &str, active: bool) {
        state.window_changed(Window {
            id,
            app_id: app.into(),
            title: String::new(),
            active,
        });
    }

    fn tap(state: &mut State, x: f32, y: f32) -> Vec<String> {
        state.down(Host::Home, Some(0), x, y);
        state.up(Some(0));
        done(state)
    }

    /// What the program was told to do.
    fn done(state: &mut State) -> Vec<String> {
        std::mem::take(&mut state.effects)
            .iter()
            .filter_map(|effect| match effect {
                Effect::Launch { app, action } => Some(format!(
                    "start {} {}",
                    app.id,
                    action.as_deref().unwrap_or("-")
                )),
                Effect::Activate(id) => Some(format!("activate {id}")),
                Effect::Close(id) => Some(format!("close {id}")),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_tap_goes_to_the_open_window() {
        let mut state = state_with_apps();
        window(&mut state, 1, "brave-browser", false);
        assert_eq!(tap(&mut state, 900.0, 130.0), ["activate 1"]);
        // The web application is another one.
        assert_eq!(
            tap(&mut state, 900.0, 200.0),
            ["start brave-abcd-Default -"]
        );
        window(&mut state, 2, "brave-abcd-Default", false);
        assert_eq!(tap(&mut state, 900.0, 200.0), ["activate 2"]);
        assert_eq!(tap(&mut state, 900.0, 130.0), ["activate 1"]);
        // Of two windows the one used last.
        window(&mut state, 3, "Brave-Browser", true);
        state.tick(state.now + Duration::from_secs(2));
        window(&mut state, 3, "Brave-Browser", false);
        assert_eq!(tap(&mut state, 900.0, 130.0), ["activate 3"]);
        // Once they are closed it starts again.
        for id in [1, 3] {
            state.tasks.closed(id, state.now);
        }
        assert_eq!(tap(&mut state, 900.0, 130.0), ["start brave-browser -"]);
    }

    #[test]
    fn a_second_tap_does_not_start_twice() {
        let mut state = state_with_apps();
        assert_eq!(tap(&mut state, 900.0, 130.0).len(), 1);
        assert!(tap(&mut state, 900.0, 130.0).is_empty());
        // Another application in between changes nothing.
        assert_eq!(tap(&mut state, 900.0, 200.0).len(), 1);
        assert!(tap(&mut state, 900.0, 130.0).is_empty());
        state.now += START_LIMIT;
        assert_eq!(tap(&mut state, 900.0, 130.0).len(), 1);
        // Its window came and went.
        window(&mut state, 1, "brave-browser", false);
        state.tasks.closed(1, state.now);
        assert_eq!(tap(&mut state, 900.0, 130.0).len(), 1);
    }

    /// Holds a favourite until its card is there.
    fn hold(state: &mut State) {
        state.down(Host::Home, Some(0), 900.0, 130.0);
        state.tick(state.now + LONG_PRESS);
        state.up(Some(0));
        rest(state);
        assert_eq!(state.card.as_ref().expect("no card").open.pos, 1.0);
    }

    fn rest(state: &mut State) {
        for _ in 0..200 {
            state.tick(state.now + Duration::from_millis(11));
        }
    }

    fn tile(state: &mut State, action: &MenuAction) {
        let app = state.card.as_ref().unwrap().app.clone();
        let tiles = state.app_menu(&app);
        let at = tiles.iter().position(|item| item.action == *action);
        state.card_tap(Part::Tile(at.expect("no such tile")), (0.0, 0.0));
    }

    #[test]
    fn holding_opens_a_card_and_its_buttons_act() {
        let mut state = state_with_apps();
        window(&mut state, 1, "brave-browser", false);
        window(&mut state, 2, "brave-browser", false);
        hold(&mut state);
        assert!(done(&mut state).is_empty());
        tile(&mut state, &MenuAction::NewWindow);
        assert_eq!(done(&mut state), ["start brave-browser new-window"]);
        rest(&mut state);
        assert!(state.card.is_none() && state.menu.is_none());
        hold(&mut state);
        state.card_tap(Part::Quit, (0.0, 0.0));
        assert_eq!(done(&mut state), ["close 1", "close 2"]);
    }

    #[test]
    fn a_window_in_the_row_has_a_card() {
        let mut state = state_with_apps();
        window(&mut state, 7, "brave-browser", false);
        let target = Target::Task(7);
        let (x, y, w, h) = (100.0, 600.0, 200.0, 120.0);
        state.hits[0].push(Hit { x, y, w, h, target });
        state.down(Host::Home, Some(0), 150.0, 650.0);
        state.tick(state.now + LONG_PRESS);
        state.up(Some(0));
        assert_eq!(state.card.as_ref().unwrap().app.id, "brave-browser");
        assert!(done(&mut state).is_empty());
    }

    #[test]
    fn a_card_closes_beside_it_and_downwards() {
        for (from, to) in [((20.0, 300.0), (20.0, 300.0)), ((640.0, 400.0), (640.0, 700.0))] {
            let mut state = state_with_apps();
            hold(&mut state);
            state.down(Host::Card, Some(1), from.0, from.1);
            for i in 1..=10 {
                state.now += Duration::from_millis(11);
                state.touched = state.now;
                let y = from.1 + (to.1 - from.1) * i as f32 / 10.0;
                state.moved(Host::Card, Some(1), from.0, y);
            }
            state.up(Some(1));
            rest(&mut state);
            assert!(state.card.is_none() && done(&mut state).is_empty());
        }
        // A little is not enough.
        let mut state = state_with_apps();
        hold(&mut state);
        state.down(Host::Card, Some(1), 640.0, 400.0);
        state.moved(Host::Card, Some(1), 640.0, 420.0);
        state.now += Duration::from_millis(500);
        state.touched = state.now;
        state.moved(Host::Card, Some(1), 640.0, 440.0);
        state.up(Some(1));
        rest(&mut state);
        assert!(state.card.is_some());
    }

    #[test]
    fn ending_an_application_takes_two_taps() {
        let mut state = state_with_apps();
        let kills = |state: &mut State| {
            let effects = std::mem::take(&mut state.effects);
            effects.iter().filter(|e| matches!(e, Effect::Kill(_))).count()
        };
        hold(&mut state);
        state.card_tap(Part::Kill, (0.0, 0.0));
        assert_eq!(kills(&mut state), 0);
        // Too late for the second one.
        state.tick(state.now + Duration::from_secs(4));
        state.card_tap(Part::Kill, (0.0, 0.0));
        assert_eq!(kills(&mut state), 0);
        state.card_tap(Part::Kill, (0.0, 0.0));
        assert_eq!(kills(&mut state), 1);
    }

    #[test]
    fn a_volume_reaches_only_its_own_application() {
        use crate::sound::Stream;
        let stream = |id, sandbox: &str, volume| Stream {
            id,
            sandbox: sandbox.into(),
            key: "Output/Audio:media.role:Music".into(),
            level: Level {
                volume,
                muted: false,
            },
            ..Stream::default()
        };
        let levels = |state: &mut State| -> Vec<(u32, f32)> {
            let effects = std::mem::take(&mut state.effects);
            let level = |effect: &Effect| match effect {
                Effect::Level(id, level) => Some((*id, level.volume)),
                _ => None,
            };
            effects.iter().filter_map(level).collect()
        };
        let mut state = state();
        let apps = ["org.example.One", "org.example.Two"];
        state.set_apps(apps.map(|id| Arc::new(crate::apps::tests::installed(id, "x", None))).to_vec());
        state.set_streams(vec![stream(1, apps[0], 1.0), stream(2, apps[1], 1.0)]);
        assert!(levels(&mut state).is_empty());
        state.open_card(state.all[0].clone(), false);
        state.slide(0.0, false);
        assert_eq!(levels(&mut state), [(1, 0.0)]);
        state.slid();
        assert_eq!(state.prefs.get(apps[0]).volume, Some(0.0));
        assert_eq!(state.prefs.get(apps[1]), crate::prefs::AppPrefs::default());
        levels(&mut state);
        // Both start again. The sound system mixes them up, because they have the same role.
        state.set_streams(vec![]);
        state.set_streams(vec![stream(3, apps[0], 1.0), stream(4, apps[1], 0.0)]);
        assert_eq!(levels(&mut state), [(3, 0.0), (4, 1.0)]);
        // Later changes from elsewhere stay.
        state.now += Duration::from_secs(5);
        state.set_streams(vec![stream(3, apps[0], 0.5), stream(4, apps[1], 0.5)]);
        assert!(levels(&mut state).is_empty());
    }

    #[test]
    fn scrolling_opens_no_menu() {
        let mut state = state_with_apps();
        // A short rest before the movement, then a long one in the middle of it.
        state.down(Host::Home, Some(0), 900.0, 130.0);
        state.tick(state.now + Duration::from_millis(300));
        state.moved(Host::Home, Some(0), 900.0, 110.0);
        state.tick(state.now + Duration::from_secs(1));
        assert!(state.menu.is_none() && state.card.is_none());
        state.up(Some(0));
        assert!(done(&mut state).is_empty());
    }

    #[test]
    fn the_mouse_opens_the_menu_and_hides_an_application() {
        let mut state = state_with_apps();
        state.right_click(Host::Home, 900.0, 200.0);
        tile(&mut state, &MenuAction::Hide);
        assert_eq!(state.config.hidden, ["brave-abcd-Default"]);
        let is_web = |app: &Arc<App>| app.id == "brave-abcd-Default";
        assert!(!state.apps.iter().any(is_web) && !state.favorites.iter().any(is_web));
        // Search still finds it.
        assert!(state.all.iter().any(is_web));
    }

    /// Four favourites that are being arranged, where the view would put them.
    fn arranging() -> State {
        use crate::apps::tests::installed;
        let mut state = state();
        let names = ["a", "b", "c", "d"];
        state.config.favorites = names.map(String::from).to_vec();
        state.set_apps(names.map(|id| Arc::new(installed(id, id, None))).to_vec());
        state.editing = true;
        state.place_favorites(true);
        state.hits[0].clear();
        let (top, row) = state.favorites_place();
        for i in 0..names.len() {
            let y = top + i as f32 * row;
            let hit = |x, w, target| Hit {
                x,
                y,
                w,
                h: row,
                target,
            };
            state.hits[0].push(hit(800.0, 400.0, Target::Favorite(i)));
            state.hits[0].push(hit(1160.0, 76.0, Target::Grip(i)));
        }
        state
    }

    fn shown(state: &State) -> String {
        state.favorites.iter().map(|app| app.id.as_str()).collect()
    }

    /// The middle of a row.
    fn middle(state: &State, i: usize) -> f32 {
        let (top, row) = state.favorites_place();
        top + (i as f32 + 0.5) * row
    }

    #[test]
    fn the_menu_of_a_favourite_leads_to_arranging() {
        let mut state = state_with_apps();
        hold(&mut state);
        tile(&mut state, &MenuAction::EditHome);
        assert!(state.editing && done(&mut state).is_empty());
        state.go_home(false);
        assert!(!state.editing);
        // There is nothing to arrange with a single one.
        state.config.unpin("brave-abcd-Default");
        state.sort_out();
        let app = state.favorites[0].clone();
        let items = state.app_menu(&app);
        assert!(items.iter().all(|i| i.action != MenuAction::EditHome));
    }

    #[test]
    fn a_handle_moves_a_row_with_the_finger() {
        let mut state = arranging();
        let (from, to) = (middle(&state, 0), middle(&state, 3));
        state.down(Host::Home, Some(0), 1180.0, from);
        assert!(state.dragged.is_some());
        // It follows from the first pixel on, whatever the direction.
        let place = state.places["a"].pos;
        state.moved(Host::Home, Some(0), 1190.0, from + 3.0);
        assert_eq!(state.places["a"].pos, place + 3.0);
        state.moved(Host::Home, Some(0), 1190.0, to - 5.0);
        assert_eq!(shown(&state), "bcda");
        // The others move, and a finger that rests costs nothing after that.
        let start = Instant::now();
        assert!(state.tick(start));
        let mut steps = (1..200).map(|i| start + Duration::from_millis(11 * i));
        assert!(steps.any(|at| !state.tick(at)));
        assert_eq!(state.places["a"].pos, place + to - from - 5.0);
        assert_eq!(state.next_wake(), None);
        state.up(Some(0));
        assert_eq!(state.config.favorites, ["b", "c", "d", "a"]);
        assert!(state.editing && state.dragged.is_none());
    }

    #[test]
    fn holding_a_row_lifts_it_when_arranging() {
        let mut state = arranging();
        let y = middle(&state, 2);
        state.down(Host::Home, None, 900.0, y);
        state.tick(state.now + LONG_PRESS);
        assert!(state.dragged.is_some() && state.menu.is_none());
        state.moved(Host::Home, None, 900.0, 0.0);
        state.up(None);
        assert_eq!(state.config.favorites, ["c", "a", "b", "d"]);
        // A movement in any direction does the same without waiting.
        state.place_favorites(true);
        let y = middle(&state, 0);
        swipe(&mut state, (900.0, y), (1100.0, y + 70.0), false);
        assert_eq!(state.config.favorites, ["a", "c", "b", "d"]);
    }

    #[test]
    fn an_interrupted_drag_leaves_nothing_half_done() {
        let begin = || {
            let mut state = arranging();
            let y = middle(&state, 0);
            state.down(Host::Home, Some(0), 1180.0, y);
            state.moved(Host::Home, Some(0), 1180.0, y + 70.0);
            assert_eq!(shown(&state), "bacd");
            state
        };
        let interrupts: [fn(&mut State); 4] = [
            State::cancel,
            |state| state.go_home(true),
            |state| state.command(Command::Apps),
            |state| state.resize(Host::Home, (800.0, 1240.0)),
        ];
        for interrupt in interrupts {
            let mut state = begin();
            interrupt(&mut state);
            assert_eq!(shown(&state), "abcd");
            assert_eq!(state.config.favorites, ["a", "b", "c", "d"]);
            assert!(state.dragged.is_none() && state.press.is_none());
        }
        // A second finger, and its row stays where it was brought.
        let mut state = begin();
        state.down(Host::Home, Some(1), 100.0, 700.0);
        assert_eq!(state.config.favorites, ["b", "a", "c", "d"]);
        // Neither of them is a tap that ends it.
        state.up(Some(0));
        state.up(Some(1));
        assert!(state.editing);
        // The gesture for the home screen does.
        swipe(&mut state, (640.0, 755.0), (640.0, 500.0), false);
        assert!(!state.editing && !state.sheet_is_open());
    }

    #[test]
    fn applications_may_change_during_a_drag() {
        let mut state = arranging();
        let y = middle(&state, 0);
        state.down(Host::Home, Some(0), 1180.0, y);
        state.moved(Host::Home, Some(0), 1180.0, y + 90.0);
        let without = |state: &State, gone: &str| -> Vec<_> {
            let all = state.all.iter();
            all.filter(|app| app.id != gone).cloned().collect()
        };
        let apps = without(&state, "d");
        state.set_apps(apps);
        assert_eq!(shown(&state), "bac");
        // The one under the finger, and then all others.
        let apps = without(&state, "a");
        state.set_apps(apps);
        state.moved(Host::Home, Some(0), 1180.0, y + 95.0);
        assert_eq!(shown(&state), "bc");
        state.set_apps(Vec::new());
        state.moved(Host::Home, Some(0), 1180.0, y);
        state.up(Some(0));
        // They are still pinned if they come back.
        assert_eq!(state.config.favorites, ["a", "b", "c", "d"]);
    }

    #[test]
    fn many_rows_and_the_button_below_them_fit() {
        for size in [(1280.0, 768.0), (800.0, 1248.0)] {
            let mut state = state();
            state.resize(Host::Home, size);
            use crate::apps::tests::installed;
            let ids: Vec<_> = (0..30).map(|i| format!("app{i}")).collect();
            state.set_apps(
                ids.iter()
                    .map(|id| Arc::new(installed(id, id, None)))
                    .collect(),
            );
            state.config.favorites = ids;
            state.sort_out();
            state.editing = true;
            let (top, row) = state.favorites_place();
            let button = top + state.favorites.len() as f32 * row + 10.0;
            assert!(button + 48.0 <= size.1, "{size:?} {button}");
            // Nor do the rows cover the clock above them.
            assert!(size.0 > size.1 || top > view::clock_end(&state));
        }
    }

    const PORTRAIT: (f32, f32) = (800.0, 1240.0);
    const LANDSCAPE: (f32, f32) = (1280.0, 760.0);

    fn resources() -> Resources {
        let (icons, _) = std::sync::mpsc::channel();
        Resources::new(icons)
    }

    /// A home view with that many favourites, applications for the whole alphabet and an open window.
    fn full_state(size: (f32, f32), favorites: usize) -> State {
        use crate::apps::tests::installed;
        let mut state = State::new(HomeConfig::default(), None);
        let ids: Vec<_> = ('a'..='z').map(|c| format!("{c} application")).collect();
        state.config.favorites = ids[..favorites].to_vec();
        state.resize(Host::Home, size);
        state.resize(Host::Sheet, size);
        let apps = ids.iter().map(|id| Arc::new(installed(id, id, None)));
        state.set_apps(apps.collect());
        state.place_favorites(true);
        open_window(&mut state, 1, false);
        state
    }

    fn settle(state: &mut State) {
        let mut now = state.now;
        for _ in 0..400 {
            now += Duration::from_millis(11);
            state.tick(now);
        }
    }

    fn overlap(hit: &Hit, other: &Hit) -> bool {
        hit.x < other.x + other.w
            && other.x < hit.x + hit.w
            && hit.y < other.y + other.h
            && other.y < hit.y + hit.h
    }

    fn overview_button(state: &State) -> Option<&Hit> {
        let mut hits = state.hits[0].iter();
        hits.find(|hit| hit.target == Target::Recents)
    }

    #[test]
    fn the_button_for_the_overview_covers_nothing() {
        let mut res = resources();
        let mut seen = 0;
        for size in [
            PORTRAIT,
            LANDSCAPE,
            (800.0, 1280.0),
            (1280.0, 800.0),
            (1280.0, 700.0),
            // The alphabet needs the corner.
            (600.0, 920.0),
        ] {
            // A bit for everything that the home view may show.
            for bits in 0..64 {
                let on = |bit: u32| bits & (1 << bit) != 0;
                let mut state = full_state(size, if on(0) { 16 } else { 7 });
                state.config.left_handed = on(1);
                state.config.show_windows = on(2);
                state.set_apps(state.all.clone());
                state.battery = Some(Battery {
                    percent: 100,
                    charging: false,
                });
                if on(3) {
                    state.set_media(Some(Media {
                        title: "A title that is much too long for the card on the home view".into(),
                        artist: "An artist with a name that is just as long as the title".into(),
                        can_next: true,
                        can_previous: true,
                        ..Media::default()
                    }));
                }
                if on(4) {
                    let notice = |id: u32| Notice {
                        id,
                        names: [String::new(), format!("Program {id}")],
                        summary: "A message that is too long to be shown on one line here".into(),
                        body: "And more about it, which is also longer than there is room".into(),
                        at: Instant::now(),
                    };
                    state.set_notices((1..=6).map(notice).collect());
                }
                if on(5) {
                    state.add_card(CardKind::Download("/tmp/a-long-name-of-a-file.zip".into()));
                    state.add_card(CardKind::Storage("/tmp/stick".into()));
                }
                settle(&mut state);
                let scene = view::home(&mut state, &mut res);
                let button = overview_button(&state).expect("there is a button");
                assert!(button.w >= 48.0 && button.h >= 48.0);
                assert!(button.x >= EDGE_ZONE && button.x + button.w <= size.0 - EDGE_ZONE);
                assert!(button.y >= 20.0 && button.y + button.h <= size.1 - 2.0 * HOME_EDGE);
                for other in &state.hits[0] {
                    assert!(
                        other.target == Target::Recents || !overlap(button, other),
                        "{:?} {size:?} {bits:06b}",
                        other.target
                    );
                }
                let px = |value: f32| value.round() as i32;
                let place = crate::canvas::Rect::new(px(button.x), px(button.y), 48, 56);
                let drawn = scene
                    .iter()
                    .filter(|item| !item.clip.intersect(&place).is_empty())
                    .count();
                // The background, the disc and the symbol.
                assert_eq!(drawn, 3, "{size:?} {bits:06b}");
                seen += 1;
            }
        }
        assert_eq!(seen, 6 * 64);
    }

    #[test]
    fn media_is_beside_the_clock_in_portrait() {
        let mut res = resources();
        let long = "A title that is much too long for the card on the home view".to_owned();
        let media = |both: bool| Media {
            title: long.clone(),
            artist: if both { long.clone() } else { String::new() },
            can_next: both,
            can_previous: both,
            ..Media::default()
        };
        let is_media = |hit: &&Hit| matches!(hit.target, Target::OpenPlayer | Target::Media(_));
        for size in [PORTRAIT, (800.0, 1280.0), (960.0, 1500.0), (600.0, 920.0)] {
            for left in [false, true] {
                for favorites in [1, 7, 16] {
                    let mut state = full_state(size, favorites);
                    state.config.left_handed = left;
                    state.set_apps(state.all.clone());
                    settle(&mut state);
                    let before = view::home(&mut state, &mut res).len();
                    let place = |state: &State| (state.favorites_place(), state.recents_place());
                    let places = place(&state);
                    assert!(!state.hits[0].iter().any(|hit| is_media(&hit)));

                    state.set_media(Some(media(true)));
                    settle(&mut state);
                    view::home(&mut state, &mut res);
                    // Nothing makes way for it.
                    assert_eq!(places, place(&state));
                    let hits: Vec<_> = state.hits[0].iter().filter(is_media).collect();
                    assert_eq!(hits.len(), 4);
                    let layout = state.layout();
                    let (top, digits) = view::clock_place(&state);
                    for hit in hits {
                        assert!(hit.x > layout.column.0 + digits * 1.4, "{size:?}");
                        assert!(hit.x + hit.w <= layout.rows.1 + 12.0, "{size:?}");
                        assert!(hit.y >= 20.0 && hit.y + hit.h < top + digits * view::DIGITS);
                        for other in state.hits[0].iter().filter(|hit| !is_media(hit)) {
                            assert!(!overlap(hit, other), "{:?} {size:?}", other.target);
                        }
                    }

                    // The main button does not move when the others are missing.
                    let main = |state: &State| {
                        let target = Target::Media(MediaCommand::PlayPause);
                        let mut hits = state.hits[0].iter();
                        hits.find(|hit| hit.target == target).map(|hit| (hit.x, hit.y))
                    };
                    let at = main(&state);
                    state.set_media(Some(media(false)));
                    view::home(&mut state, &mut res);
                    assert_eq!(state.hits[0].iter().filter(is_media).count(), 2);
                    assert_eq!(at, main(&state));

                    // Gone without a trace, by itself and by the setting.
                    state.config.show_media = false;
                    settle(&mut state);
                    assert_eq!(view::home(&mut state, &mut res).len(), before);
                    state.config.show_media = true;
                    settle(&mut state);
                    assert!(view::home(&mut state, &mut res).len() > before);
                    state.set_media(None);
                    settle(&mut state);
                    assert_eq!(view::home(&mut state, &mut res).len(), before);
                }
            }
        }
    }

    fn song(track: &str, liked: Option<Liked>) -> Media {
        Media {
            player: "org.mpris.MediaPlayer2.test".into(),
            title: "A title".into(),
            artist: "Someone".into(),
            playing: true,
            can_next: true,
            can_previous: true,
            track: Some(zbus::OwnedObjectPath::try_from(track).unwrap()),
            liked,
            ..Media::default()
        }
    }

    #[test]
    fn the_heart_keeps_its_distance_and_nothing_moves_for_it() {
        let mut res = resources();
        let sizes = [LANDSCAPE, PORTRAIT, (1280.0, 720.0), (960.0, 1500.0), (600.0, 920.0)];
        for size in sizes {
            for left in [false, true] {
                let mut state = full_state(size, 7);
                state.config.left_handed = left;
                state.set_apps(state.all.clone());
                let mut hits = |liked: Option<Liked>| {
                    state.set_media(Some(song("/a", liked)));
                    settle(&mut state);
                    view::home(&mut state, &mut res);
                    let all = state.hits[0].iter();
                    let (hearts, others): (Vec<_>, Vec<_>) =
                        all.cloned().partition(|hit| hit.target == Target::Like);
                    let places: Vec<_> = others.iter().map(|hit| (hit.x, hit.y)).collect();
                    (hearts, others, places)
                };
                let (none, _, before) = hits(None);
                let (unknown, _, _) = hits(Some(Liked::Unknown));
                assert!(none.is_empty() && unknown.is_empty());
                let (hearts, others, after) = hits(Some(Liked::Yes));
                assert_eq!(before, after, "{size:?}");
                let [heart] = &hearts[..] else {
                    assert!(size.0 < 700.0, "there is room for it: {size:?}");
                    continue;
                };
                assert!(heart.w >= 48.0 && heart.h >= 48.0);
                assert!(heart.x >= EDGE_ZONE && heart.x + heart.w <= size.0 - EDGE_ZONE);
                for other in others {
                    // Around the buttons is what opens the player.
                    let near = Hit {
                        x: heart.x - 16.0,
                        w: heart.w + 32.0,
                        ..heart.clone()
                    };
                    assert!(
                        other.target == Target::OpenPlayer || !overlap(&near, &other),
                        "{:?} {size:?}",
                        other.target
                    );
                }
            }
        }
    }

    #[test]
    fn a_tap_on_the_heart_counts_until_the_player_had_time() {
        let mut state = full_state(LANDSCAPE, 1);
        let liked = |state: &State| state.media.as_ref().and_then(|media| media.liked);
        let tap = |state: &mut State| {
            state.effects.clear();
            state.tap(Host::Home, Some(Target::Like), (0.0, 0.0));
            let mut sent = state.effects.iter();
            sent.find_map(|effect| match effect {
                Effect::Like(track, like) => Some((track.as_str().to_owned(), *like)),
                _ => None,
            })
        };
        for liked in [None, Some(Liked::Unknown)] {
            state.set_media(Some(song("/a", liked)));
            assert_eq!(tap(&mut state), None);
        }
        state.set_media(Some(song("/a", Some(Liked::No))));
        assert_eq!(tap(&mut state), Some(("/a".into(), true)));
        assert_eq!(liked(&state), Some(Liked::Yes));
        // Something else of the player changed before it heard of the tap.
        state.set_media(Some(song("/a", Some(Liked::No))));
        assert_eq!(liked(&state), Some(Liked::Yes));
        // It refused, which shows when it is asked.
        state.now += Duration::from_millis(1200);
        state.set_media(Some(song("/a", Some(Liked::No))));
        assert_eq!(liked(&state), Some(Liked::No));
        // Another track is another matter.
        assert_eq!(tap(&mut state), Some(("/a".into(), true)));
        state.set_media(Some(song("/b", Some(Liked::No))));
        assert_eq!(liked(&state), Some(Liked::No));
        state.set_media(None);
        assert_eq!(tap(&mut state), None);
    }

    #[test]
    fn turning_the_tablet_moves_the_card_about_media_at_once() {
        let mut res = resources();
        let mut state = full_state(PORTRAIT, 7);
        state.set_media(Some(Media {
            title: "Title".into(),
            ..Media::default()
        }));
        settle(&mut state);
        let mut place = |size: (f32, f32)| {
            state.resize(Host::Home, size);
            view::home(&mut state, &mut res);
            let hits = state.hits[0].iter();
            let cards: Vec<_> = hits.filter(|hit| hit.target == Target::OpenPlayer).collect();
            // One, and at full strength.
            assert_eq!(cards.len(), 1);
            assert!(state.media_shown.resting() && state.media_shown.pos > 0.99);
            (cards[0].x, cards[0].y)
        };
        let first = place(PORTRAIT);
        let second = place(LANDSCAPE);
        assert!(second.0 < 100.0 && second.1 > 500.0, "{second:?}");
        assert!(first.0 > 300.0 && first.1 < 100.0, "{first:?}");
        assert_eq!(place(PORTRAIT), first);
    }

    #[test]
    fn the_button_for_the_overview_is_only_there_when_it_is_of_use() {
        let mut res = resources();
        for size in [PORTRAIT, LANDSCAPE] {
            let mut state = full_state(size, 7);
            settle(&mut state);
            view::home(&mut state, &mut res);
            let place = |hits: &[Hit]| {
                hits.iter()
                    .map(|h| (h.x, h.y, h.w, h.h))
                    .collect::<Vec<_>>()
            };
            let with = place(&state.hits[0]);
            assert!(overview_button(&state).is_some());
            let hidden = |state: &mut State, res: &mut Resources| {
                settle(state);
                view::home(state, res);
                overview_button(state).is_none()
            };
            state.editing = true;
            assert!(hidden(&mut state, &mut res));
            state.editing = false;
            state.show_list(true);
            assert!(hidden(&mut state, &mut res));
            state.show_list(false);
            state.tasks.closed(1, state.now);
            assert!(hidden(&mut state, &mut res));
            // Nothing else moved.
            assert_eq!(place(&state.hits[0]).len() + 1, with.len());
            assert!(place(&state.hits[0]).iter().all(|hit| with.contains(hit)));
        }
    }

    #[test]
    fn a_tap_on_the_button_opens_the_overview_and_a_swipe_does_nothing() {
        let mut res = resources();
        for size in [PORTRAIT, LANDSCAPE] {
            let mut state = full_state(size, 7);
            settle(&mut state);
            view::home(&mut state, &mut res);
            let (x, y) = state.recents_place();
            // A thumb that rolls still taps.
            state.down(Host::Home, Some(0), x, y);
            state.moved(Host::Home, Some(0), x - 6.0, y + 14.0);
            state.up(Some(0));
            assert!(matches!(state.effects[..], [Effect::Recents]));
            state.effects.clear();
            for (dx, dy) in [(0.0, -250.0), (-300.0, 10.0), (0.0, 30.0)] {
                swipe(&mut state, (x, y), (x + dx, y + dy), false);
                assert!(state.effects.is_empty() && !state.sheet_is_open());
                assert!(state.menu.is_none() && !state.scroll.moving());
            }
            // Holding it opens no menu either.
            state.down(Host::Home, Some(0), x, y);
            settle(&mut state);
            assert!(state.menu.is_none());
            state.up(Some(0));
        }
    }
}
