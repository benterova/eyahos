// SPDX-License-Identifier: GPL-3.0-only

//! The window: library, player page, import and settings. It only shows and commands; `audiobooks-player` plays.

mod art;
mod icons;
mod import_page;
mod library_page;
mod player_page;
mod sheets;
mod slide;
mod style;
mod work;

use audiobooks::audio::engine::Failure;
use audiobooks::covers::{self, Cover};
use audiobooks::group::Meta;
use audiobooks::import::{Candidate, Error};
use audiobooks::library::{Book, Found, Library};
use audiobooks::media::Chapter;
use audiobooks::paths::{APP_ID, Dirs, now};
use audiobooks::progress::{self, Bookmark, Progress};
use audiobooks::protocol::{Command, Sleep, State, chapter_at, chapter_range, now_ms};
use audiobooks::settings::{Settings, Sort};
use cosmic::app::{CosmicFlags, Task};
use cosmic::iced::keyboard::{Key, Modifiers, key::Named};
use cosmic::iced::widget::{scrollable, stack};
use cosmic::iced::{Length, Limits, Size, Subscription, event, time, window};
use cosmic::{Application, Element, widget};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::unbounded_channel;

/// How long pages and sheets move
const MOVE: Duration = Duration::from_millis(220);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Started,
    New,
    Finished,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Page {
    Player(String),
    Edit(String),
    Parts(String),
    Import,
    Settings,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sheet {
    Sort,
    Chapters,
    Speed,
    Sleep,
    Bookmarks,
    /// What can be done with a book
    Book(String),
    Trash(String),
    Forget(String),
}

#[derive(Clone, Debug)]
pub enum Message {
    // From the threads and the player
    State(Option<State>),
    Scanning(usize, usize),
    Scanned(Arc<Mutex<Option<Found>>>),
    Changed,
    Covers(Vec<String>),
    Downloads(Vec<Candidate>),
    Chosen(Vec<Candidate>),
    Importing(usize, u64),
    Imported(usize, Result<(), Error>),
    ImportDone,
    Trashed(String, Result<(), String>),

    // The library
    Scrolled(f32),
    Filter(Filter),
    Sort(Sort),
    Search(String),
    SearchOpen(bool),
    Select(String),
    SelectMode(bool),
    MergeSelected,
    HideSelected,
    Hidden(String, bool),

    // Pages
    Open(Page),
    Show(Sheet),
    Back,
    CloseNotice,
    /// Nothing happens. It keeps a tap from what is below.
    Ignore,
    Frame(Instant),
    Tick,

    // The player
    Player(Command),
    /// Play or pause the book of this page
    PlayBook(String),
    /// The finger moves the position in the chapter
    Drag(f32),
    DragEnd,
    Go(u64),
    SpeedDrag(f32),
    BoostDrag(f32),
    Release,
    SetFinished(String, bool),
    Restart(String),
    Note(String),
    AddBookmark,
    DeleteBookmark(usize),

    // Changing a book
    Field(Field, String),
    SaveEdit,
    ResetEdit,
    Cover(Option<PathBuf>),
    ChooseCover,
    Cut(usize),
    Split,
    Automatic,
    Trash(String),
    Forget(String),

    // Adding books
    Pick(usize),
    PickAll,
    Keep(bool),
    ChooseFiles,
    ChooseFolders,
    StartImport,
    CancelImport,

    // Settings
    AddFolder,
    FolderChosen(PathBuf),
    RemoveFolder(usize),
    SkipBack(u32),
    SkipForward(u32),
    Rewind(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Title,
    Author,
    Narrator,
    Series,
    Number,
}

/// What a page needs to know about a book, besides the book itself
pub struct Details {
    pub chapters: Vec<Chapter>,
    pub tint: [u8; 3],
    pub bookmarks: Vec<Bookmark>,
}

pub struct EditState {
    pub meta: Meta,
    pub pictures: Vec<PathBuf>,
}

#[derive(Default)]
pub struct ImportState {
    pub found: Vec<Candidate>,
    /// Chosen by the user, in front of what was found
    pub chosen: Vec<Candidate>,
    pub picked: HashSet<usize>,
    pub keep: bool,
    pub loading: bool,
    pub running: Option<Running>,
    pub results: Vec<(String, Result<(), Error>)>,
    /// Bytes that are free, and that the selection needs
    pub space: (u64, u64),
}

pub struct Running {
    pub items: Vec<Candidate>,
    pub at: usize,
    pub done: u64,
    pub total: u64,
    pub cancel: Arc<AtomicBool>,
}

impl ImportState {
    pub fn all(&self) -> impl Iterator<Item = &Candidate> {
        self.chosen.iter().chain(&self.found)
    }
}

struct Movement {
    start: Instant,
    now: Instant,
    /// The sheet moves, not the page
    sheet: bool,
}

pub struct App {
    core: cosmic::Core,
    dirs: Dirs,
    settings: Settings,
    library: Library,
    progress: HashMap<String, Progress>,
    covers: HashMap<String, Cover>,
    details: HashMap<String, Details>,
    state: State,
    /// Nothing was heard from the player yet
    is_first_state: bool,
    commands: tokio::sync::mpsc::UnboundedSender<Command>,
    sender: work::Sender,
    watcher: Option<notify::RecommendedWatcher>,
    size: Size,

    pages: Vec<Page>,
    sheet: Option<Sheet>,
    movement: Option<Movement>,
    drag: Option<f32>,
    speed_drag: Option<f32>,
    boost_drag: Option<f32>,
    note: String,

    filter: Filter,
    search: String,
    searching: bool,
    scroll: f32,
    selecting: Option<Vec<String>>,
    /// The books as the grid shows them
    rows: Vec<library_page::Section>,
    scanning: Option<(usize, usize)>,
    scan_running: bool,
    scan_again: bool,

    edit: Option<EditState>,
    cuts: HashSet<usize>,
    import: ImportState,
    notice: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Flags;

impl CosmicFlags for Flags {
    type SubCommand = String;
    type Args = Vec<String>;
}

fn main() -> cosmic::iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()))
        .with_writer(std::io::stderr)
        .init();
    let settings = cosmic::app::Settings::default().size(Size::new(1100.0, 760.0)).size_limits(Limits::NONE.min_width(340.0).min_height(320.0)).exit_on_close(true);
    cosmic::app::run_single_instance::<App>(settings, Flags)
}

impl Application for App {
    type Executor = cosmic::executor::Default;
    type Flags = Flags;
    type Message = Message;
    const APP_ID: &'static str = APP_ID;

    fn core(&self) -> &cosmic::Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut cosmic::Core {
        &mut self.core
    }

    fn init(core: cosmic::Core, _flags: Flags) -> (Self, Task<Message>) {
        let dirs = Dirs::new();
        let (sender, receiver) = unbounded_channel();
        let (commands, command_receiver) = unbounded_channel();
        let (states, mut state_receiver) = unbounded_channel();
        let forward = sender.clone();
        let player = async move {
            let pass = async {
                while let Some(state) = state_receiver.recv().await {
                    let _ = forward.send(Message::State(state));
                }
            };
            let (result, ()) = tokio::join!(audiobooks::client::run(command_receiver, states), pass);
            if let Err(err) = result {
                tracing::error!("no connection to the player: {err}");
            }
        };
        let mut app = Self {
            settings: Settings::load(&dirs),
            library: Library::load(&dirs),
            progress: Progress::load_all(&dirs),
            covers: HashMap::new(),
            details: HashMap::new(),
            state: State::default(),
            is_first_state: true,
            commands,
            sender,
            watcher: None,
            size: Size::new(1100.0, 760.0),
            pages: Vec::new(),
            sheet: None,
            movement: None,
            drag: None,
            speed_drag: None,
            boost_drag: None,
            note: String::new(),
            filter: Filter::All,
            search: String::new(),
            searching: false,
            scroll: 0.0,
            selecting: None,
            rows: Vec::new(),
            scanning: None,
            scan_running: false,
            scan_again: false,
            edit: None,
            cuts: HashSet::new(),
            import: ImportState::default(),
            notice: None,
            dirs,
            core,
        };
        app.core.window.content_container = false;
        app.core.window.show_headerbar = !cosmic::config::tablet_mode();
        app.core.set_header_title("Audiobooks".into());
        let root = &app.roots()[0];
        if let Err(err) = std::fs::create_dir_all(root) {
            tracing::warn!("cannot make {}: {err}", root.display());
        }
        audiobooks::import::clean_up(root);
        app.watcher = work::watch(app.roots(), app.sender.clone());
        app.arrange();
        app.find_covers();
        app.scan();
        let messages = futures_util::stream::unfold(receiver, |mut receiver| async move { receiver.recv().await.map(|message| (cosmic::Action::App(message), receiver)) });
        (app, Task::batch([Task::stream(messages), Task::future(async move { player.await; cosmic::Action::App(Message::Ignore) })]))
    }

    fn on_window_resize(&mut self, _id: window::Id, width: f32, height: f32) {
        self.size = Size::new(width, height);
        self.core.window.show_headerbar = !cosmic::config::tablet_mode();
    }

    fn on_escape(&mut self) -> Task<Message> {
        self.update(Message::Back)
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut all = vec![event::listen_with(|event, status, _| match event {
            cosmic::iced::Event::Keyboard(cosmic::iced::keyboard::Event::KeyPressed { key, modifiers, .. }) => key_message(&key, modifiers, status),
            _ => None,
        })];
        if self.movement.is_some() {
            all.push(window::frames().map(|(_, now)| Message::Frame(now)));
        }
        if self.notice.is_some() {
            all.push(time::every(Duration::from_secs(8)).map(|_| Message::CloseNotice));
        }
        if self.state.playing {
            // The large page counts seconds. The small player only has a thin line.
            let on_page = matches!(self.pages.last(), Some(Page::Player(book)) if *book == self.state.book);
            all.push(time::every(Duration::from_secs(if on_page { 1 } else { 5 })).map(|_| Message::Tick));
        }
        Subscription::batch(all)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Ignore | Message::Tick => {}
            Message::CloseNotice => self.notice = None,
            Message::Frame(now) => {
                if let Some(movement) = &mut self.movement {
                    movement.now = now;
                    if now.saturating_duration_since(movement.start) >= MOVE {
                        self.movement = None;
                    }
                }
            }
            Message::State(state) => return self.state_changed(state),
            Message::Scanning(done, all) => self.scanning = Some((done, all)),
            Message::Scanned(found) => {
                self.scanning = None;
                self.scan_running = false;
                let found = found.lock().ok().and_then(|mut found| found.take());
                if let Some(found) = found
                    && self.library.apply(&self.roots(), found)
                {
                    self.library_changed();
                }
                if std::mem::take(&mut self.scan_again) {
                    self.scan();
                }
            }
            Message::Changed => {
                self.scan();
                if self.pages.last() == Some(&Page::Import) && self.import.running.is_none() {
                    work::downloads(&self.dirs, self.sender.clone());
                }
            }
            Message::Covers(ready) => {
                for id in ready {
                    if let Some(book) = self.library.book(&id) {
                        let cover = covers::place(&self.dirs, book);
                        self.covers.insert(id.clone(), cover);
                        self.details.remove(&id);
                        if self.state.book == id {
                            // The media controls show the cover as well.
                            self.send(Command::Reload);
                        }
                    }
                }
                self.need_details();
            }

            Message::Scrolled(offset) => self.scroll = offset,
            Message::Filter(filter) => {
                self.filter = filter;
                self.arrange();
                return self.to_top();
            }
            Message::Sort(sort) => {
                self.settings.sort = sort;
                self.save_settings();
                self.close_sheet();
                self.arrange();
                return self.to_top();
            }
            Message::Search(text) => {
                self.search = text;
                self.arrange();
                return self.to_top();
            }
            Message::SearchOpen(open) => {
                self.searching = open;
                if open {
                    return widget::text_input::focus(library_page::search_id());
                }
                self.search.clear();
                self.arrange();
            }
            Message::Select(id) => {
                let selected = self.selecting.get_or_insert_default();
                if let Some(at) = selected.iter().position(|other| *other == id) {
                    selected.remove(at);
                } else {
                    selected.push(id);
                }
            }
            Message::SelectMode(on) => {
                self.selecting = on.then(Vec::new);
                self.close_sheet();
            }
            Message::MergeSelected => {
                let ids = self.selecting.take().unwrap_or_default();
                if let Some(id) = self.library.merge(&ids) {
                    self.library_changed();
                    if ids.contains(&self.state.book) {
                        self.send(if self.state.book == id { Command::Reload } else { Command::Stop });
                    }
                    self.notice = Some("The books are one now. Its menu can split them again.".into());
                } else {
                    self.notice = Some("Only books in the same library folder can be merged.".into());
                }
            }
            Message::HideSelected => {
                for id in self.selecting.take().unwrap_or_default() {
                    if let Some(book) = self.library.book_mut(&id) {
                        book.hidden = true;
                    }
                }
                self.library_changed();
            }
            Message::Hidden(id, hidden) => {
                if let Some(book) = self.library.book_mut(&id) {
                    book.hidden = hidden;
                }
                self.library_changed();
                if hidden {
                    self.close_sheet();
                    self.leave(&id);
                    self.notice = Some("The book is hidden. The settings can show it again.".into());
                }
            }

            Message::Open(page) => {
                self.notice = None;
                self.close_sheet();
                self.prepare(&page);
                self.start_movement(false);
                self.pages.push(page);
            }
            Message::Show(sheet) => {
                let old = self.sheet.replace(sheet.clone());
                if old.is_none() {
                    self.start_movement(true);
                }
                self.note.clear();
                self.speed_drag = None;
                self.boost_drag = None;
                if sheet == Sheet::Chapters {
                    return self.scroll_to_chapter();
                }
            }
            Message::Back => return self.back(),

            Message::Player(command) => {
                self.for_open_book();
                self.predict(&command);
                self.send(command);
            }
            Message::PlayBook(id) => {
                if self.state.book == id && !id.is_empty() {
                    let command = if self.state.playing { Command::Pause } else { Command::Play };
                    self.predict(&command);
                    self.send(command);
                } else {
                    self.send(Command::Load { book: id, play: true });
                }
            }
            Message::Drag(position) => self.drag = Some(position),
            Message::DragEnd => {
                if let Some(position) = self.drag.take() {
                    let (_, start, _) = self.open_chapter();
                    return self.update(Message::Player(Command::Seek(start + position as u64)));
                }
            }
            Message::Go(position) => {
                self.close_sheet();
                return self.update(Message::Player(Command::Seek(position)));
            }
            Message::SpeedDrag(speed) => self.speed_drag = Some(speed),
            Message::BoostDrag(boost) => self.boost_drag = Some(boost),
            Message::Release => {
                if let Some(speed) = self.speed_drag.take() {
                    return self.update(Message::Player(Command::Speed(speed)));
                }
                if let Some(boost) = self.boost_drag.take() {
                    return self.update(Message::Player(Command::Boost(boost)));
                }
            }
            Message::SetFinished(id, finished) => {
                self.close_sheet();
                self.change_progress(&id, |progress| progress.finished = finished, Some(Command::Finished(finished)));
            }
            Message::Restart(id) => {
                self.close_sheet();
                let to_start = |progress: &mut Progress| {
                    (progress.position, progress.offset, progress.finished) = (0, 0, false);
                    progress.file = PathBuf::new();
                };
                self.change_progress(&id, to_start, Some(Command::Seek(0)));
            }
            Message::Note(note) => self.note = note,
            Message::AddBookmark => {
                if let Some(id) = self.open_book_id() {
                    let position = self.position_of(&id);
                    let note = std::mem::take(&mut self.note).trim().to_owned();
                    self.change_bookmarks(&id, |all| {
                        all.push(Bookmark { position, note, created: now() });
                        all.sort_by_key(|bookmark| bookmark.position);
                    });
                }
            }
            Message::DeleteBookmark(at) => {
                if let Some(id) = self.open_book_id() {
                    self.change_bookmarks(&id, |all| {
                        if at < all.len() {
                            all.remove(at);
                        }
                    });
                }
            }

            Message::Field(field, text) => {
                if let Some(edit) = &mut self.edit {
                    let target = match field {
                        Field::Title => &mut edit.meta.title,
                        Field::Author => &mut edit.meta.author,
                        Field::Narrator => &mut edit.meta.narrator,
                        Field::Series => &mut edit.meta.series,
                        Field::Number => &mut edit.meta.number,
                    };
                    *target = text;
                }
            }
            Message::SaveEdit => {
                if let (Some(Page::Edit(id)), Some(edit)) = (self.pages.last().cloned(), self.edit.take()) {
                    self.library.edit(&id, edit.meta);
                    self.book_changed(&id);
                    return self.back();
                }
            }
            Message::ResetEdit => {
                if let (Some(Page::Edit(id)), Some(edit)) = (self.pages.last(), &mut self.edit)
                    && let Some(book) = self.library.book(id)
                {
                    edit.meta = book.found.clone();
                }
            }
            Message::ChooseCover => {
                let sender = self.sender.clone();
                return choose(async move {
                    let filter = file_chooser::FileFilter::new("Pictures").glob("*.[jJ][pP][gG]").glob("*.[jJ][pP][eE][gG]").glob("*.[pP][nN][gG]").glob("*.[wW][eE][bB][pP]");
                    let chosen = file_chooser::open::Dialog::new().title("Choose a cover").filter(filter).open_file().await;
                    if let Some(path) = chosen.ok().and_then(|chosen| chosen.url().to_file_path().ok()) {
                        let _ = sender.send(Message::Cover(Some(path)));
                    }
                });
            }
            Message::Cover(picture) => self.choose_cover(picture),
            Message::Cut(at) => {
                if !self.cuts.remove(&at) {
                    self.cuts.insert(at);
                }
            }
            Message::Split => {
                if let Some(Page::Parts(id)) = self.pages.last().cloned() {
                    let cuts: Vec<usize> = std::mem::take(&mut self.cuts).into_iter().collect();
                    self.library.split(&id, &cuts);
                    self.book_changed(&id);
                    self.pages.clear();
                }
            }
            Message::Automatic => {
                if let Some(Page::Parts(id)) = self.pages.last().cloned() {
                    self.library.automatic(&id);
                    self.pages.clear();
                    self.scan();
                }
            }
            Message::Trash(id) => {
                self.close_sheet();
                if self.state.book == id {
                    self.send(Command::Stop);
                }
                if let Some(book) = self.library.book(&id).cloned() {
                    let others = self.library.books.iter().filter(|other| other.id != id).flat_map(Book::paths).collect();
                    work::trash(book, others, self.sender.clone());
                }
            }
            Message::Trashed(id, result) => match result {
                Ok(()) => {
                    if let Some(book) = self.library.book_mut(&id) {
                        book.missing = true;
                    }
                    self.library.forget(&id);
                    self.library_changed();
                    self.leave(&id);
                    self.notice = Some("The files are in the trash.".into());
                }
                Err(err) => self.notice = Some(format!("The files could not be moved to the trash: {err}")),
            },
            Message::Forget(id) => {
                self.close_sheet();
                if self.library.forget(&id) {
                    let _ = std::fs::remove_file(self.dirs.progress(&id));
                    let _ = std::fs::remove_file(self.dirs.bookmarks(&id));
                    self.progress.remove(&id);
                    self.library_changed();
                }
                self.leave(&id);
            }

            Message::Downloads(found) => {
                self.import.loading = false;
                if self.import.found != found {
                    self.import.found = found;
                    self.import.picked.retain(|at| *at < self.import.chosen.len());
                }
                self.count_space();
            }
            Message::Chosen(found) => {
                self.import.loading = false;
                if found.is_empty() {
                    self.notice = Some("There are no audiobooks in what you chose.".into());
                }
                for candidate in found {
                    if !self.import.all().any(|other| other.sources == candidate.sources) {
                        self.import.picked = self.import.picked.iter().map(|at| at + 1).chain([0]).collect();
                        self.import.chosen.insert(0, candidate);
                    }
                }
                self.count_space();
            }
            Message::Pick(at) => {
                if !self.import.picked.remove(&at) {
                    self.import.picked.insert(at);
                }
                self.count_space();
            }
            Message::PickAll => {
                let count = self.import.all().count();
                self.import.picked = if self.import.picked.len() == count { HashSet::new() } else { (0..count).collect() };
                self.count_space();
            }
            Message::Keep(keep) => {
                self.import.keep = keep;
                self.count_space();
            }
            Message::ChooseFiles => {
                let sender = self.sender.clone();
                let folder = self.dirs.downloads();
                return choose(async move {
                    let mut filter = file_chooser::FileFilter::new("Audiobooks and zip files");
                    for ending in ["m4b", "m4a", "mp3", "opus", "ogg", "flac", "zip", "aax"] {
                        filter = filter.glob(&format!("*.{ending}")).glob(&format!("*.{}", ending.to_uppercase()));
                    }
                    let chosen = file_chooser::open::Dialog::new().title("Add audiobooks").directory(folder).filter(filter).open_files().await;
                    if let Ok(chosen) = chosen {
                        work::inspect(chosen.urls().iter().filter_map(|url| url.to_file_path().ok()).collect(), sender);
                    }
                });
            }
            Message::ChooseFolders => {
                let sender = self.sender.clone();
                let folder = self.dirs.downloads();
                return choose(async move {
                    let chosen = file_chooser::open::Dialog::new().title("Add folders with audiobooks").directory(folder).open_folders().await;
                    if let Ok(chosen) = chosen {
                        work::inspect(chosen.urls().iter().filter_map(|url| url.to_file_path().ok()).collect(), sender);
                    }
                });
            }
            Message::StartImport => {
                let items: Vec<Candidate> = self.import.all().enumerate().filter(|(at, _)| self.import.picked.contains(at)).map(|(_, candidate)| candidate.clone()).collect();
                if !items.is_empty() && self.import.running.is_none() {
                    let cancel = Arc::new(AtomicBool::new(false));
                    work::import(items.clone(), self.roots()[0].clone(), self.import.keep, cancel.clone(), self.sender.clone());
                    self.import.results.clear();
                    let total = items.iter().map(|item| item.size).sum::<u64>().max(1);
                    self.import.running = Some(Running { items, at: 0, done: 0, total, cancel });
                }
            }
            Message::CancelImport => {
                if let Some(running) = &self.import.running {
                    running.cancel.store(true, Ordering::Relaxed);
                }
            }
            Message::Importing(at, done) => {
                if let Some(running) = &mut self.import.running {
                    (running.at, running.done) = (at, done);
                }
            }
            Message::Imported(at, result) => {
                if let Some(running) = &self.import.running
                    && let Some(item) = running.items.get(at)
                {
                    self.import.results.push((item.name.clone(), result));
                }
            }
            Message::ImportDone => {
                self.import.running = None;
                self.import.chosen.clear();
                self.import.picked.clear();
                self.import.loading = true;
                work::downloads(&self.dirs, self.sender.clone());
                self.scan();
            }

            Message::AddFolder => {
                let sender = self.sender.clone();
                return choose(async move {
                    let chosen = file_chooser::open::Dialog::new().title("Add a library folder").open_folder().await;
                    if let Some(path) = chosen.ok().and_then(|chosen| chosen.url().to_file_path().ok()) {
                        let _ = sender.send(Message::FolderChosen(path));
                    }
                });
            }
            Message::FolderChosen(path) => {
                let home = &self.dirs.home;
                if home.starts_with(&path) {
                    self.notice = Some("Choose a folder that is only for audiobooks, not the whole home folder.".into());
                } else if self.roots().iter().any(|root| path.starts_with(root)) {
                    self.notice = Some("This folder is in the library already.".into());
                } else {
                    self.settings.folders.push(path);
                    self.folders_changed();
                }
            }
            Message::RemoveFolder(at) => {
                if at < self.settings.folders.len() {
                    self.settings.folders.remove(at);
                    self.folders_changed();
                }
            }
            Message::SkipBack(seconds) => {
                self.settings.back = seconds;
                self.save_settings();
            }
            Message::SkipForward(seconds) => {
                self.settings.forward = seconds;
                self.save_settings();
            }
            Message::Rewind(rewind) => {
                self.settings.rewind = rewind;
                self.save_settings();
            }
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        let moving = |sheet: bool| self.movement.as_ref().filter(|movement| movement.sheet == sheet).map(Movement::rest);
        let page = self.pages.last().map(|page| match page {
            Page::Player(id) => self.player_page(id),
            Page::Edit(id) => self.edit_page(id),
            Page::Parts(id) => self.parts_page(id),
            Page::Import => self.import_page(),
            Page::Settings => self.settings_page(),
        });
        let mut layers: Vec<Element<'_, Message>> = Vec::with_capacity(3);
        // Every layer keeps its place, so that widgets keep their state when a movement ends.
        let nothing = || widget::space::horizontal().width(0.0).into();
        match page {
            Some(page) => {
                let rest = moving(false).unwrap_or(0.0);
                layers.push(match self.pages.len().checked_sub(2).and_then(|at| self.pages.get(at)) {
                    _ if rest <= 0.0 => nothing(),
                    // What is below stays visible while the page comes up.
                    Some(Page::Player(id)) => self.player_page(id),
                    _ => self.library_page(),
                });
                layers.push(slide::slide(page, rest).into());
            }
            None => layers.extend([self.library_page(), nothing()]),
        }
        if let Some(sheet) = &self.sheet {
            layers.push(self.sheet(sheet, moving(true).unwrap_or(0.0)));
        }
        stack(layers).width(Length::Fill).height(Length::Fill).into()
    }
}

impl Movement {
    /// How far there is still to go, from 1 to 0, slowing down
    fn rest(&self) -> f32 {
        let passed = self.now.saturating_duration_since(self.start).as_secs_f32() / MOVE.as_secs_f32();
        (1.0 - passed.clamp(0.0, 1.0)).powi(3)
    }
}

use cosmic::dialog::file_chooser;

/// Runs a dialog of the desktop. Its result comes through the channel.
fn choose(dialog: impl Future<Output = ()> + Send + 'static) -> Task<Message> {
    Task::future(async move {
        dialog.await;
        cosmic::Action::App(Message::Ignore)
    })
}

fn key_message(key: &Key, modifiers: Modifiers, status: event::Status) -> Option<Message> {
    match key {
        // The gesture from the edge of the screen arrives as Alt+Left.
        Key::Named(Named::ArrowLeft) if modifiers == Modifiers::ALT => Some(Message::Back),
        Key::Named(Named::BrowserBack) => Some(Message::Back),
        Key::Character(text) if text.as_str() == " " && status == event::Status::Ignored => Some(Message::Player(Command::Toggle)),
        _ => None,
    }
}

impl App {
    fn roots(&self) -> Vec<PathBuf> {
        self.settings.roots(&self.dirs)
    }

    fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    fn save_settings(&mut self) {
        if let Err(err) = self.settings.save(&self.dirs) {
            self.notice = Some(format!("The settings could not be saved: {err}"));
        }
    }

    fn folders_changed(&mut self) {
        self.save_settings();
        self.watcher = None;
        self.watcher = work::watch(self.roots(), self.sender.clone());
        self.scan();
    }

    fn start_movement(&mut self, sheet: bool) {
        let now = Instant::now();
        self.movement = Some(Movement { start: now, now, sheet });
    }

    fn close_sheet(&mut self) {
        self.sheet = None;
    }

    fn to_top(&mut self) -> Task<Message> {
        self.scroll = 0.0;
        scrollable::scroll_to(library_page::grid_id(), scrollable::AbsoluteOffset { x: None, y: Some(0.0) })
    }

    fn back(&mut self) -> Task<Message> {
        self.drag = None;
        if self.sheet.is_some() {
            self.close_sheet();
        } else if self.pages.pop().is_some() {
            self.notice = None;
            self.edit = None;
            self.cuts.clear();
            self.movement = None;
            if self.pages.is_empty() {
                // The grid is a new widget and starts at its top.
                let offset = scrollable::AbsoluteOffset { x: None, y: Some(self.scroll) };
                return scrollable::scroll_to(library_page::grid_id(), offset);
            }
        } else if self.selecting.is_some() {
            self.selecting = None;
        } else if self.searching {
            return self.update(Message::SearchOpen(false));
        }
        Task::none()
    }

    /// Closes pages of a book that is not there any more.
    fn leave(&mut self, id: &str) {
        self.pages.retain(|page| !matches!(page, Page::Player(other) | Page::Edit(other) | Page::Parts(other) if other == id));
        if self.state.book == id {
            self.send(Command::Stop);
        }
    }

    fn scan(&mut self) {
        if self.scan_running {
            self.scan_again = true;
        } else {
            self.scan_running = true;
            work::scan(&self.library, self.roots(), self.sender.clone());
        }
    }

    fn library_changed(&mut self) {
        if let Err(err) = self.library.save(&self.dirs) {
            self.notice = Some(format!("The library could not be saved: {err}"));
        }
        self.details.clear();
        self.arrange();
        self.find_covers();
        self.need_details();
    }

    fn book_changed(&mut self, id: &str) {
        self.library_changed();
        if self.state.book == id {
            self.send(Command::Reload);
        }
    }

    /// Looks which covers are there, and lets a thread make the others.
    fn find_covers(&mut self) {
        let mut missing = Vec::new();
        for book in &self.library.books {
            let cover = covers::place(&self.dirs, book);
            if self.covers.get(&book.id) == Some(&cover) {
                continue;
            }
            if cover.small.exists() && cover.large.exists() {
                self.covers.insert(book.id.clone(), cover);
            } else if !book.missing {
                missing.push(book.clone());
            }
        }
        if !missing.is_empty() {
            work::covers(self.dirs.clone(), missing, self.sender.clone());
        }
    }

    /// Reads what the visible pages and the small player need.
    fn need_details(&mut self) {
        let open = self.pages.iter().filter_map(|page| match page {
            Page::Player(id) => Some(id.clone()),
            _ => None,
        });
        for id in open.chain([self.state.book.clone()]).collect::<Vec<_>>() {
            if self.details.contains_key(&id) {
                continue;
            }
            if let Some(book) = self.library.book(&id) {
                let small = self.covers.get(&id).and_then(|cover| std::fs::read(&cover.small).ok());
                let picture = small.and_then(|bytes| covers::decode(&bytes)).map(|image| image.to_rgb8());
                let details = Details {
                    chapters: self.library.chapters(book),
                    tint: picture.map_or([60, 70, 70], |picture| covers::tint(&picture, 3)),
                    bookmarks: progress::bookmarks(&self.dirs, &id),
                };
                self.details.insert(id, details);
            }
        }
    }

    fn prepare(&mut self, page: &Page) {
        match page {
            Page::Player(id) => {
                let id = id.clone();
                if !self.details.contains_key(&id) {
                    self.pages.push(Page::Player(id));
                    self.need_details();
                    self.pages.pop();
                }
            }
            Page::Edit(id) => {
                self.edit = self.library.book(id).map(|book| EditState {
                    meta: Meta { title: book.title().into(), author: book.author().into(), narrator: book.narrator().into(), series: book.series().into(), number: book.number().into() },
                    pictures: covers::pictures(book).into_iter().take(12).collect(),
                });
            }
            Page::Parts(_) => self.cuts.clear(),
            Page::Import => {
                if self.import.running.is_none() {
                    self.import = ImportState { loading: true, ..ImportState::default() };
                    work::downloads(&self.dirs, self.sender.clone());
                }
            }
            Page::Settings => {}
        }
    }

    fn choose_cover(&mut self, picture: Option<PathBuf>) {
        let Some(Page::Edit(id)) = self.pages.last().cloned() else { return };
        let place = covers::chosen(&self.dirs, &id);
        let is_chosen = picture.is_some();
        let result = match picture {
            Some(path) => match audiobooks::media::picture_file(&path).filter(|bytes| covers::decode(bytes).is_some()) {
                Some(bytes) => audiobooks::paths::write_atomic(&place, &bytes),
                None => {
                    self.notice = Some("This picture cannot be read.".into());
                    return;
                }
            },
            None => std::fs::remove_file(&place).or_else(|err| if err.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(err) }),
        };
        if let Err(err) = result {
            self.notice = Some(format!("The cover could not be saved: {err}"));
            return;
        }
        self.library.cover_changed(&id, is_chosen);
        self.library_changed();
    }

    // Playing

    /// The book of the player page, or else the one that is loaded
    fn open_book_id(&self) -> Option<String> {
        self.pages.iter().rev().find_map(|page| if let Page::Player(id) = page { Some(id.clone()) } else { None }).or_else(|| Some(self.state.book.clone())).filter(|id| !id.is_empty())
    }

    /// Commands are for the loaded book, so the open one is loaded first.
    fn for_open_book(&mut self) {
        if let Some(id) = self.open_book_id().filter(|id| *id != self.state.book) {
            self.send(Command::Load { book: id.clone(), play: false });
            let progress = self.progress.get(&id).cloned().unwrap_or_default();
            let duration = self.library.book(&id).map_or(0, |book| book.duration);
            self.state = State { book: id, position: progress.position, duration, speed: progress.speed, boost: progress.boost, at: now_ms(), ..State::default() };
        }
    }

    /// Shows the result of a command before the player answers.
    fn predict(&mut self, command: &Command) {
        let now = now_ms();
        let position = self.state.position_at(now);
        self.state.sleep_left = self.state.sleep_left_at(now);
        (self.state.position, self.state.at) = (position, now);
        match command {
            Command::Play => self.state.playing = true,
            Command::Pause => self.state.playing = false,
            Command::Toggle => self.state.playing = !self.state.playing,
            Command::Seek(to) => self.state.position = (*to).min(self.state.duration),
            Command::Skip(by) => self.state.position = position.saturating_add_signed(*by).min(self.state.duration),
            Command::Speed(speed) => self.state.speed = *speed,
            Command::Boost(boost) => self.state.boost = *boost,
            Command::Sleep(sleep) => {
                self.state.sleep = *sleep;
                if let Some(Sleep::Minutes(minutes)) = sleep {
                    self.state.sleep_left = u64::from(*minutes) * 60_000;
                }
            }
            _ => {}
        }
    }

    fn state_changed(&mut self, state: Option<State>) -> Task<Message> {
        let Some(state) = state else {
            self.notice = Some("The player could not be started.".into());
            self.state = State::default();
            return Task::none();
        };
        let old = std::mem::replace(&mut self.state, state);
        let is_first = std::mem::take(&mut self.is_first_state);
        if self.state.trouble != old.trouble
            && let Some(trouble) = &self.state.trouble
        {
            self.notice = Some(match trouble {
                Failure::Missing(_) => "The file is not there. Is the memory card in place?".into(),
                Failure::Damaged(path) => format!("{} is damaged and cannot be played.", path.file_name().unwrap_or_default().to_string_lossy()),
                Failure::NoOutput => "The sound output does not work.".into(),
            });
        }
        // The list knows how far a book is without reading files again.
        for state in [&old, &self.state] {
            if !state.book.is_empty() {
                let progress = self.progress.entry(state.book.clone()).or_default();
                progress.position = state.position;
                progress.duration = state.duration;
                progress.finished = state.finished;
                progress.speed = state.speed;
                progress.boost = state.boost;
                if state.playing {
                    progress.updated = now();
                }
            }
        }
        self.need_details();
        if old.book != self.state.book || old.playing != self.state.playing || old.finished != self.state.finished {
            self.arrange();
        }
        // Opened from the media controls or after the window was closed: the user wants to see what plays.
        if is_first && self.state.playing && self.pages.is_empty() {
            self.pages.push(Page::Player(self.state.book.clone()));
            self.need_details();
        }
        Task::none()
    }

    fn change_progress(&mut self, id: &str, change: impl Fn(&mut Progress), command: Option<Command>) {
        if self.state.book == id
            && let Some(command) = command
        {
            self.predict(&command);
            self.send(command);
        } else {
            let mut progress = Progress::load(&self.dirs, id).unwrap_or_default();
            change(&mut progress);
            if let Err(err) = progress.save(&self.dirs, id) {
                self.notice = Some(format!("This could not be saved: {err}"));
            }
        }
        change(self.progress.entry(id.to_owned()).or_default());
        self.arrange();
    }

    fn change_bookmarks(&mut self, id: &str, change: impl FnOnce(&mut Vec<Bookmark>)) {
        self.need_details();
        if let Some(details) = self.details.get_mut(id) {
            change(&mut details.bookmarks);
            if let Err(err) = progress::save_bookmarks(&self.dirs, id, &details.bookmarks) {
                self.notice = Some(format!("The bookmark could not be saved: {err}"));
            }
        }
    }

    pub fn position_of(&self, id: &str) -> u64 {
        if self.state.book == id { self.state.position_at(now_ms()) } else { self.progress.get(id).filter(|progress| !progress.finished).map_or(0, |progress| progress.position) }
    }

    /// Index, start and end of the chapter at the position of a book
    pub fn chapter_of(&self, id: &str) -> (usize, u64, u64) {
        let duration = self.library.book(id).map_or(0, |book| book.duration);
        let chapters = self.details.get(id).map_or(&[][..], |details| &details.chapters);
        let index = chapter_at(chapters, self.position_of(id));
        let (start, end) = chapter_range(chapters, index, duration);
        (index, start, end)
    }

    fn open_chapter(&self) -> (usize, u64, u64) {
        self.open_book_id().map_or((0, 0, 0), |id| self.chapter_of(&id))
    }

    fn scroll_to_chapter(&self) -> Task<Message> {
        let row = self.open_chapter().0.saturating_sub(2) as f32;
        scrollable::scroll_to(sheets::list_id(), scrollable::AbsoluteOffset { x: None, y: Some(row * sheets::ROW) })
    }

    /// Bytes that are free, and that the selected books need. Moving on the same disk needs none.
    fn count_space(&mut self) {
        use audiobooks::import::Kind;
        use std::os::unix::fs::MetadataExt;
        let root = &self.roots()[0];
        let device = |path: &std::path::Path| path.metadata().map(|meta| meta.dev()).ok();
        let here = device(root);
        let picked = self.import.all().enumerate().filter(|(at, _)| self.import.picked.contains(at)).map(|(_, candidate)| candidate);
        let moves = |candidate: &Candidate| !self.import.keep && candidate.kind != Kind::Zip && candidate.sources.iter().all(|path| device(path) == here);
        let needed = picked.filter(|candidate| !moves(candidate)).map(|candidate| candidate.size).sum();
        self.import.space = (audiobooks::paths::free_space(root).unwrap_or(0), needed);
    }
}
