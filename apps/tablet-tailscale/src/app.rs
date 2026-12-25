// SPDX-License-Identifier: GPL-3.0-only

use crate::api::{self, Edit, Error};
use crate::fl;
use crate::follow::{Detail, Snapshot, follow};
use crate::model::{self, Phase};
use crate::types::{Ping, Profile, WaitingFile};
use crate::{files, open};
use cosmic::app::{Core, CosmicFlags, Settings, Task};
use cosmic::cosmic_config::{Config, ConfigGet, ConfigSet};
use cosmic::dialog::file_chooser;
use cosmic::iced::futures::channel::mpsc;
use cosmic::iced::keyboard::{self, Key, Modifiers, key::Named};
use cosmic::iced::platform_specific::shell::commands::activation::request_token;
use cosmic::iced::widget::qr_code;
use cosmic::iced::{Event, Limits, Subscription, clipboard, event, stream, task, window};
use cosmic::widget::toaster::{Duration as ToastDuration, Toast, ToastId, Toasts};
use cosmic::{Element, action};
use futures::StreamExt;
use std::path::PathBuf;
use std::time::Duration;

pub const APP_ID: &str = "io.github.cosmic_ext.TabletTailscale";
/// The key for the user name in the remembered state
const SSH_USER: &str = "ssh_user";
/// So long a window without the focus keeps listening. Shorter interruptions, such as the shade, cost nothing then.
const REST_AFTER: Duration = Duration::from_secs(5);
const LOGIN_PATIENCE: Duration = Duration::from_secs(15);
/// The first pings often go through a relay until both devices have found a direct way.
const PINGS: u32 = 6;

#[derive(Clone, Debug)]
pub struct Flags;

impl CosmicFlags for Flags {
    type SubCommand = String;
    type Args = Vec<String>;
}

pub fn settings() -> Settings {
    Settings::default().size_limits(Limits::NONE.min_width(360.0).min_height(360.0))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Page {
    Devices,
    Device(String),
    ExitNode,
    Settings,
    Files,
    Account,
    /// How to get the permission for changes
    Access,
}

/// How a person wants to sign in
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Login {
    Here,
    Phone,
}

#[derive(Clone, Debug)]
pub enum PingState {
    Waiting,
    Answer(Ping),
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TransferState {
    Running(f32),
    Done,
    Failed,
}

pub struct Transfer {
    pub id: u64,
    pub device: String,
    pub name: String,
    pub state: TransferState,
    /// Stops the transfer when it is dropped
    _handle: task::Handle,
}

#[derive(Clone, Debug)]
pub enum Message {
    Snapshot(Box<Snapshot>),
    Focus(bool),
    Rest(u32),
    Back,
    Open(Page),
    Search(String),
    Toggle(bool),
    Edit(Edit),
    Changed(Result<(), Error>),
    Login(Login),
    LoginSlow(u32),
    OpenLogin,
    AskLogout,
    Logout,
    Cancel,
    Copy(String),
    CloseToast(ToastId),
    Ping(String, String),
    Pinged(String, PingState),
    SshUser(String),
    Ssh(String),
    Browse(String),
    /// A program to start, with the token that lets it come to the front
    Start(Start, Option<String>),
    ChooseFiles(String),
    Send(String, Vec<PathBuf>),
    Sending(u64, TransferState),
    Suggested(String),
    /// Show or hide the cities of a country
    Country(String),
    Files(Result<Vec<WaitingFile>, Error>),
    Receive,
    Received(Result<usize, Error>),
    Profiles(Result<(Vec<Profile>, String), Error>),
    SwitchProfile(String),
    AddProfile,
    Grant,
    Granted(open::Grant),
}

#[derive(Clone, Debug)]
pub enum Start {
    Browser(String),
    Ssh(String, String),
}

pub struct App {
    core: Core,
    pub now: Snapshot,
    pub page: Page,
    pub search: String,
    pub wide: bool,
    /// A split screen, too narrow for two things beside each other
    pub narrow: bool,
    pub toasts: Toasts<Message>,
    pub asks_logout: bool,
    /// Where the switch goes, until tailscaled says that it is there
    pub target: Option<bool>,
    /// tailscaled has refused a change. This is known in advance only for the usual case.
    refused: bool,
    /// polkit is asking for the password.
    pub granting: bool,
    /// What the person wanted when the permission was missing
    retry: Option<Message>,
    pub login: Option<Login>,
    pub login_slow: bool,
    login_count: u32,
    /// The link that is in the browser already
    opened: Option<String>,
    pub code: Option<(String, qr_code::Data)>,
    pub ping: Option<(String, PingState)>,
    ping_handle: Option<task::Handle>,
    pub ssh_user: String,
    pub transfers: Vec<Transfer>,
    next_transfer: u64,
    pub suggested: Option<String>,
    pub country: Option<String>,
    pub files: Vec<WaitingFile>,
    pub receiving: bool,
    pub profiles: Vec<Profile>,
    pub profile: String,
    pub user: String,
    is_root: bool,
    active: bool,
    focus_count: u32,
    state: Option<Config>,
}

fn user_name() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_default()
}

/// The compositor sends Alt+Left for a swipe from the edge of the screen.
fn is_back(key: &Key, modifiers: Modifiers) -> bool {
    match key {
        Key::Named(Named::ArrowLeft) => modifiers == Modifiers::ALT,
        Key::Named(Named::BrowserBack | Named::Escape) => true,
        _ => false,
    }
}

fn later(delay: Duration, message: Message) -> Task<Message> {
    cosmic::task::future(async move {
        tokio::time::sleep(delay).await;
        action::app(message)
    })
}

fn act(future: impl Future<Output = Result<(), Error>> + Send + 'static) -> Task<Message> {
    cosmic::task::future(async move { action::app(Message::Changed(future.await)) })
}

async fn send_pings(device: String, address: String, mut out: mpsc::Sender<Message>) {
    use futures::SinkExt;
    for count in 0..PINGS {
        if count > 0 {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        let state = api::ping(&address)
            .await
            .map_or(PingState::None, PingState::Answer);
        let done = matches!(&state, PingState::Answer(ping) if !ping.endpoint.is_empty());
        let sent = out.send(Message::Pinged(device.clone(), state)).await;
        if done || sent.is_err() {
            return;
        }
    }
}

impl App {
    pub fn phase(&self) -> Phase {
        self.now.phase()
    }

    pub fn may_change(&self) -> bool {
        !self.refused && self.now.may_change(&self.user, self.is_root)
    }

    /// The command that gives this user the permission for changes
    pub fn operator_command(&self) -> String {
        let user = if open::is_user_name(&self.user) {
            &self.user
        } else {
            "$USER"
        };
        format!("sudo tailscale set --operator={user}")
    }

    fn toast(&mut self, text: String) -> Task<Message> {
        self.toasts
            .push(Toast::new(text).duration(ToastDuration::Custom(Duration::from_secs(4))))
            .map(action::app)
    }

    /// Runs a change. Without the permission it first explains how to get it, and continues afterwards.
    fn change(
        &mut self,
        message: Message,
        future: impl Future<Output = Result<(), Error>> + Send + 'static,
    ) -> Task<Message> {
        self.retry = Some(message);
        if !self.refused && !self.may_change() {
            self.page = Page::Access;
            return Task::none();
        }
        act(future)
    }

    fn failed(&mut self, error: Error) -> Task<Message> {
        match error {
            Error::Denied => {
                self.refused = true;
                self.page = Page::Access;
                Task::none()
            }
            // The window shows this already.
            Error::NotRunning => Task::none(),
            Error::Timeout => self.toast(fl!("failed-timeout")),
            Error::Failed(reason) => self.toast(fl!("failed", reason = reason)),
        }
    }

    fn start(&self, start: Start) -> Task<Message> {
        request_token(Some(APP_ID.into()), self.core.main_window_id())
            .map(move |token| action::app(Message::Start(start.clone(), token)))
    }

    /// Shows the code for a new login link, and opens the link if that was the wish.
    fn continue_login(&mut self) -> Task<Message> {
        let url = &self.now.login_url;
        let (Some(login), false) = (self.login, url.is_empty()) else {
            return Task::none();
        };
        if !model::is_login_link(url, &self.now.prefs.control_url) {
            self.login = None;
            return self.toast(fl!("login-bad-link"));
        }
        if self.code.as_ref().is_none_or(|(old, _)| old != url) {
            self.code = qr_code::Data::new(url.as_bytes())
                .ok()
                .map(|code| (url.clone(), code));
        }
        if login == Login::Here && self.opened.as_ref() != Some(url) {
            self.opened = Some(url.clone());
            return self.start(Start::Browser(url.clone()));
        }
        Task::none()
    }

    fn update_files(&self) -> Task<Message> {
        if self.phase() != Phase::Connected || !self.may_change() {
            return Task::none();
        }
        cosmic::task::future(async { action::app(Message::Files(api::waiting_files().await)) })
    }

    fn update_profiles(&self) -> Task<Message> {
        // Only the operator may see the accounts.
        if !self.may_change() {
            return Task::none();
        }
        cosmic::task::future(async { action::app(Message::Profiles(api::profiles().await)) })
    }

    fn receive_snapshot(&mut self, new: Snapshot) -> Task<Message> {
        let old = std::mem::replace(&mut self.now, new);
        let phase = self.phase();
        let mut tasks = Vec::new();
        if old.prefs.operator_user != self.now.prefs.operator_user {
            self.refused = false;
        }
        if self.may_change() && self.page == Page::Access {
            self.page = Page::Devices;
            if let Some(message) = self.retry.take() {
                tasks.push(cosmic::task::message(action::app(message)));
            }
        }
        if self.target.is_some_and(|target| target == phase.is_on()) || !phase.can_toggle() {
            self.target = None;
        }
        if phase == Phase::NeedsLogin {
            tasks.push(self.continue_login());
        } else if self.login.is_some() && phase.is_on() {
            self.end_login();
            tasks.push(self.toast(fl!("login-done")));
        }
        // Ids of devices belong to one account.
        if let Page::Device(id) = &self.page
            && self.now.device(id).is_none()
        {
            self.page = Page::Devices;
        }
        let same_rights = old.prefs.operator_user == self.now.prefs.operator_user;
        let came_up = old.phase() != phase || !same_rights;
        if came_up || old.files != self.now.files {
            tasks.push(self.update_files());
        }
        if came_up && phase != Phase::NotRunning {
            tasks.push(self.update_profiles());
        }
        if phase != Phase::Connected {
            self.files.clear();
            self.suggested = None;
        }
        Task::batch(tasks)
    }

    fn end_login(&mut self) {
        self.login = None;
        self.login_slow = false;
        self.opened = None;
        self.code = None;
    }

    fn open_page(&mut self, page: Page) -> Task<Message> {
        if let Page::Device(_) = &page {
            self.ping = None;
            self.ping_handle = None;
        }
        self.page = page;
        match self.page {
            Page::ExitNode => {
                let id = self.now.suggested_exit_node.clone();
                if id.is_empty() {
                    return cosmic::task::future(async {
                        let answer = api::suggest_exit_node().await.unwrap_or_default();
                        action::app(Message::Suggested(answer.id))
                    });
                }
                self.suggested = Some(id);
                Task::none()
            }
            Page::Files => self.update_files(),
            Page::Account => self.update_profiles(),
            _ => Task::none(),
        }
    }

    fn send_files(&mut self, device: &str, paths: Vec<PathBuf>) -> Task<Message> {
        // What is finished has been read when the next files are sent.
        self.transfers
            .retain(|transfer| matches!(transfer.state, TransferState::Running(_)));
        let mut tasks = Vec::new();
        for path in paths {
            let id = self.next_transfer;
            self.next_transfer += 1;
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let target = device.to_owned();
            let transfer = stream::channel(4, async move |mut out: mpsc::Sender<Message>| {
                use futures::SinkExt;
                let (sender, receiver) = mpsc::channel(1);
                let mut progress =
                    receiver.map(|part| Message::Sending(id, TransferState::Running(part)));
                let result = {
                    let send = files::send(&target, &path, sender);
                    let forward = async {
                        while let Some(message) = progress.next().await {
                            _ = out.send(message).await;
                        }
                    };
                    futures::join!(send, forward).0
                };
                let state = if result.is_ok() {
                    TransferState::Done
                } else {
                    TransferState::Failed
                };
                _ = out.send(Message::Sending(id, state)).await;
            });
            let (task, handle) = Task::run(transfer, action::app).abortable();
            self.transfers.push(Transfer {
                id,
                device: device.to_owned(),
                name,
                state: TransferState::Running(0.0),
                _handle: handle.abort_on_drop(),
            });
            tasks.push(task);
        }
        Task::batch(tasks)
    }

    fn back(&mut self) -> Task<Message> {
        if self.asks_logout {
            self.asks_logout = false;
        } else if self.login.is_some() && self.phase() == Phase::NeedsLogin {
            self.end_login();
        } else {
            self.page = Page::Devices;
        }
        self.retry = None;
        Task::none()
    }
}

impl cosmic::Application for App {
    type Executor = cosmic::executor::Default;
    type Flags = Flags;
    type Message = Message;
    const APP_ID: &'static str = APP_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(mut core: Core, _flags: Flags) -> (Self, Task<Message>) {
        // Tablets show one window at a time and go back with a gesture, so a title bar would only take space.
        core.window.show_headerbar = !cosmic::config::tablet_mode();
        core.window.content_container = false;
        core.window.header_title = fl!("app");
        let state = Config::new_state(APP_ID, 1).ok();
        let user = user_name();
        let ssh_user = state
            .as_ref()
            .and_then(|state| state.get::<String>(SSH_USER).ok())
            .filter(|name| open::is_user_name(name))
            .unwrap_or_else(|| user.clone());
        let mut app = Self {
            core,
            now: Snapshot::default(),
            page: Page::Devices,
            search: String::new(),
            wide: true,
            narrow: false,
            toasts: Toasts::new(Message::CloseToast),
            asks_logout: false,
            target: None,
            refused: false,
            granting: false,
            retry: None,
            login: None,
            login_slow: false,
            login_count: 0,
            opened: None,
            code: None,
            ping: None,
            ping_handle: None,
            ssh_user,
            transfers: Vec::new(),
            next_transfer: 0,
            suggested: None,
            country: None,
            files: Vec::new(),
            receiving: false,
            profiles: Vec::new(),
            profile: String::new(),
            user,
            is_root: rustix::process::geteuid().is_root(),
            active: true,
            focus_count: 0,
            state,
        };
        let title = match app.core.main_window_id() {
            Some(id) => cosmic::ApplicationExt::set_window_title(&mut app, fl!("app"), id),
            None => Task::none(),
        };
        (app, title)
    }

    fn on_window_resize(&mut self, _id: window::Id, width: f32, height: f32) {
        self.wide = width > height && width >= 900.0;
        self.narrow = width < 560.0;
    }

    fn dbus_activation(&mut self, message: cosmic::dbus_activation::Message) -> Task<Message> {
        // Somebody opened the program again. Its window comes to the front.
        let (Some(id), Some(token)) = (self.core.main_window_id(), message.activation_token) else {
            return Task::none();
        };
        cosmic::iced::platform_specific::shell::commands::activation::activate(id, token)
    }

    fn subscription(&self) -> Subscription<Message> {
        let events = event::listen_with(|event, status, _| match event {
            Event::Window(window::Event::Focused) => Some(Message::Focus(true)),
            Event::Window(window::Event::Unfocused) => Some(Message::Focus(false)),
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. })
                if is_back(&key, modifiers)
                    && (status == event::Status::Ignored || modifiers == Modifiers::ALT) =>
            {
                Some(Message::Back)
            }
            _ => None,
        });
        if !self.active {
            return events;
        }
        let state = Subscription::run(|| {
            stream::channel(1, async |mut out: mpsc::Sender<Message>| {
                use futures::SinkExt;
                let (sender, mut snapshots) = mpsc::channel(1);
                let forward = async {
                    while let Some(now) = snapshots.next().await {
                        if out.send(Message::Snapshot(Box::new(now))).await.is_err() {
                            break;
                        }
                    }
                };
                futures::join!(follow(Detail::Full, sender), forward);
            })
        });
        Subscription::batch([events, state])
    }

    #[allow(clippy::too_many_lines)]
    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Snapshot(new) => return self.receive_snapshot(*new),
            Message::Focus(focused) => {
                self.focus_count = self.focus_count.wrapping_add(1);
                if focused {
                    self.active = true;
                } else {
                    return later(REST_AFTER, Message::Rest(self.focus_count));
                }
            }
            Message::Rest(count) => {
                if count == self.focus_count {
                    self.active = false;
                }
            }
            Message::Back => return self.back(),
            Message::Open(page) => return self.open_page(page),
            Message::Search(text) => self.search = text,
            Message::Toggle(on) => {
                if self.phase() == Phase::NeedsLogin {
                    return self.update(Message::Login(Login::Here));
                }
                if self.may_change() {
                    self.target = Some(on);
                }
                return self.change(message, api::edit(Edit::WantRunning(on)));
            }
            Message::Edit(ref edit) => {
                let edit = api::edit(edit.clone());
                return self.change(message, edit);
            }
            Message::Changed(Ok(())) => {
                self.refused = false;
                self.retry = None;
                if self.page == Page::Account {
                    return self.update_profiles();
                }
            }
            Message::Changed(Err(error)) => {
                self.target = None;
                self.end_login();
                if error != Error::Denied {
                    self.retry = None;
                }
                return self.failed(error);
            }
            Message::Login(login) => {
                self.end_login();
                let start = self.change(message, api::login());
                if self.page == Page::Access {
                    return start;
                }
                self.page = Page::Devices;
                self.login = Some(login);
                self.login_count = self.login_count.wrapping_add(1);
                return Task::batch([
                    start,
                    later(LOGIN_PATIENCE, Message::LoginSlow(self.login_count)),
                    self.continue_login(),
                ]);
            }
            Message::LoginSlow(count) => {
                self.login_slow = count == self.login_count && self.now.login_url.is_empty();
            }
            Message::OpenLogin => {
                self.opened = None;
                self.login = Some(Login::Here);
                return self.continue_login();
            }
            Message::AskLogout => self.asks_logout = true,
            Message::Logout => {
                self.asks_logout = false;
                self.retry = None;
                self.page = Page::Devices;
                return act(api::logout());
            }
            Message::Cancel => return self.back(),
            Message::Copy(text) => {
                // A login link is not repeated on the screen.
                let shown = if text.contains("://") { "" } else { &text };
                let toast = self.toast(fl!("copied", text = shown).trim_end().to_owned());
                return Task::batch([clipboard::write(text), toast]);
            }
            Message::CloseToast(id) => self.toasts.remove(id),
            Message::Ping(device, address) => {
                self.ping = Some((device.clone(), PingState::Waiting));
                let pings = stream::channel(1, async move |out| {
                    send_pings(device, address, out).await;
                });
                let (task, handle) = Task::run(pings, action::app).abortable();
                self.ping_handle = Some(handle.abort_on_drop());
                return task;
            }
            Message::Pinged(device, state) => {
                if self.ping.as_ref().is_some_and(|(id, _)| *id == device) {
                    self.ping = Some((device, state));
                }
            }
            Message::SshUser(name) => self.ssh_user = name,
            Message::Ssh(target) => {
                if !open::is_user_name(&self.ssh_user) {
                    return self.toast(fl!("ssh-bad-user"));
                }
                if let Some(state) = &self.state {
                    _ = state.set(SSH_USER, &self.ssh_user);
                }
                return self.start(Start::Ssh(self.ssh_user.clone(), target));
            }
            Message::Browse(target) => {
                let target = if target.contains(':') {
                    format!("http://[{target}]/")
                } else {
                    format!("http://{target}/")
                };
                return self.start(Start::Browser(target));
            }
            Message::Start(start, token) => {
                let (program, result) = match start {
                    Start::Browser(url) => ("xdg-open", open::browser(&url, token)),
                    Start::Ssh(user, target) => (
                        "cosmic-term",
                        open::ssh(&user, &target, &fl!("ssh-closed"), token),
                    ),
                };
                if result.is_err() {
                    return self.toast(fl!("start-failed", program = program));
                }
            }
            Message::ChooseFiles(device) => {
                let name = self.now.device(&device).map_or("", model::device_name);
                let dialog =
                    file_chooser::open::Dialog::new().title(fl!("send-choose", name = name));
                return cosmic::task::future(async move {
                    let paths = match dialog.open_files().await {
                        Ok(files) => files
                            .urls()
                            .iter()
                            .filter_map(|url| url.to_file_path().ok())
                            .collect(),
                        Err(file_chooser::Error::Cancelled) => Vec::new(),
                        Err(_) => {
                            let reason = Error::Failed(fl!("start-failed", program = "portal"));
                            return action::app(Message::Changed(Err(reason)));
                        }
                    };
                    action::app(Message::Send(device, paths))
                });
            }
            Message::Send(device, paths) => return self.send_files(&device, paths),
            Message::Sending(id, state) => {
                let Some(transfer) = self.transfers.iter_mut().find(|x| x.id == id) else {
                    return Task::none();
                };
                transfer.state = state;
                let name = transfer.name.clone();
                match transfer.state {
                    TransferState::Running(_) => {}
                    TransferState::Done => return self.toast(fl!("sent", name = name)),
                    TransferState::Failed => return self.toast(fl!("send-failed", name = name)),
                }
            }
            Message::Country(name) => {
                self.country = (self.country.as_ref() != Some(&name)).then_some(name);
            }
            Message::Suggested(id) => self.suggested = Some(id),
            Message::Files(files) => self.files = files.unwrap_or_default(),
            Message::Receive => {
                self.receiving = true;
                return cosmic::task::future(async {
                    action::app(Message::Received(files::receive_all().await))
                });
            }
            Message::Received(result) => {
                self.receiving = false;
                let done = match result {
                    Ok(0) => Task::none(),
                    Ok(count) => self.toast(fl!("files-saved", count = count)),
                    Err(error) => self.failed(error),
                };
                return Task::batch([done, self.update_files()]);
            }
            Message::Profiles(profiles) => {
                // Without the permission the last list stays, so that the way back to the other account does not vanish.
                if let Ok(profiles) = profiles {
                    (self.profiles, self.profile) = profiles;
                }
            }
            Message::SwitchProfile(ref id) => {
                let id = id.clone();
                if self.may_change() {
                    self.profile.clone_from(&id);
                }
                return self.change(message, async move { api::switch_profile(&id).await });
            }
            Message::AddProfile => {
                self.page = Page::Devices;
                return self.change(message, api::add_profile());
            }
            Message::Grant => {
                self.granting = true;
                return cosmic::task::future(async {
                    action::app(Message::Granted(open::become_operator().await))
                });
            }
            Message::Granted(result) => {
                self.granting = false;
                // After a success tailscaled tells the new operator, and that closes the page.
                if result == open::Grant::Failed {
                    return self.toast(fl!("access-failed"));
                }
            }
        }
        Task::none()
    }

    fn dialog(&self) -> Option<Element<'_, Message>> {
        self.asks_logout.then(|| self.view_logout())
    }

    fn view(&self) -> Element<'_, Message> {
        self.window()
    }
}
