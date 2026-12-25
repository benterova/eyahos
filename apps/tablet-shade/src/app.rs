// SPDX-License-Identifier: GPL-3.0-only

use crate::apps::App;
use crate::deck::{self, Deck, Way};
use crate::mpris;
use crate::notifications::{self, NotificationsAppletProxy};
use crate::system::{self, Radio, Volume, VolumeEvent, VolumeRequest};
use crate::tailscale;
use cosmic::app::{Core, CosmicFlags, Task};
use cosmic::cctk::sctk::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};
use cosmic::cctk::wayland_client;
use cosmic::cosmic_config::{Config, ConfigGet, ConfigSet, CosmicConfigEntry};
use cosmic::iced::platform_specific::shell::commands::activation::request_token;
use cosmic::iced::platform_specific::shell::commands::layer_surface::{
    destroy_layer_surface, get_layer_surface,
};
use cosmic::iced::runtime::platform_specific::wayland::layer_surface::SctkLayerSurfaceSettings;
use cosmic::iced::window::Id as SurfaceId;
use cosmic::iced::{Subscription, stream};
use cosmic::{Element, dbus_activation};
use cosmic_notifications_util::Notification;
use cosmic_settings_daemon_subscription as settings_daemon;
use cosmic_settings_upower_subscription::device::{DeviceDbusEvent, device_subscription};
use std::process::Command as Process;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc::UnboundedSender, watch};

pub const APP_ID: &str = "io.github.cosmic_ext.TabletShade";
/// Owned on the session bus while the shade is on screen.
const OPEN_NAME: &str = "io.github.cosmic_ext.TabletShade.Open";
/// Changes that arrive this soon after one of ours are its echo.
const ECHO: Duration = Duration::from_millis(500);
/// Shortest time between two volume sounds, as in cosmic-osd.
const SOUND_PAUSE: Duration = Duration::from_millis(125);

/// Shared with the other parts of the tablet edition.
const TABLET_CONFIG: &str = "io.github.cosmic_ext.Tablet";
/// Read by the night light service in cosmic-settings-daemon.
const NIGHT_LIGHT_CONFIG: &str = "com.system76.CosmicSettings.NightLight";
const COMPOSITOR_CONFIG: &str = "com.system76.CosmicComp";
const TIME_CONFIG: &str = "com.system76.CosmicAppletTime";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Open,
    Close,
    /// Exit, unless this instance has the notifications.
    MakeWay,
}

impl std::fmt::Display for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Open => "open",
            Self::Close => "close",
            Self::MakeWay => "make-way",
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct Flags {
    pub command: Option<Command>,
    pub panel: bool,
}

impl CosmicFlags for Flags {
    type SubCommand = Command;
    type Args = Vec<String>;

    fn action(&self) -> Option<&Command> {
        self.command.as_ref()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tile {
    Wifi,
    Bluetooth,
    RotationLock,
    DarkMode,
    DoNotDisturb,
    NightLight,
    AirplaneMode,
    Tailscale,
    DesktopMode,
    Keyboard,
    Screenshot,
}

impl Tile {
    pub const ALL: [Self; 11] = [
        Self::Wifi,
        Self::Bluetooth,
        Self::RotationLock,
        Self::DarkMode,
        Self::DoNotDisturb,
        Self::NightLight,
        Self::AirplaneMode,
        Self::Tailscale,
        Self::DesktopMode,
        Self::Keyboard,
        Self::Screenshot,
    ];

    /// The page of cosmic-settings that a long press opens.
    pub const fn settings_page(self) -> Option<&'static str> {
        Some(match self {
            Self::Wifi | Self::AirplaneMode => "wireless",
            Self::Bluetooth => "bluetooth",
            Self::RotationLock | Self::NightLight => "displays",
            Self::DarkMode => "appearance",
            // Notifications have no page of their own.
            Self::DoNotDisturb | Self::DesktopMode => "desktop",
            Self::Keyboard => "accessibility-osk",
            // Tailscale has an app of its own.
            Self::Tailscale | Self::Screenshot => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TileState {
    /// The hardware or service does not exist here.
    Missing,
    /// Not known yet, or it cannot be changed.
    Disabled {
        detail: Option<String>,
    },
    Ready {
        on: bool,
        detail: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    Suspend,
    Restart,
    ShutDown,
    LogOut,
}

#[derive(Debug, Clone)]
pub enum Message {
    Close,
    Tile(Tile),
    Settings(Option<&'static str>),
    /// `None` when the state is not known
    Tailscale(Option<tailscale::Status>),
    TailscaleToggled(bool),
    OpenTailscale,
    TailscaleToken(Option<String>),
    Token(&'static str, Option<String>),
    TogglePowerMenu,
    Lock,
    Power(PowerAction),
    Brightness(i32),
    BrightnessReleased,
    Volume(u32),
    VolumeReleased,
    ToggleMute,
    /// A service refused the change. The states from before.
    RadiosFailed {
        wifi: Option<bool>,
        bluetooth: Option<bool>,
    },
    Activate(u32),
    Action(u32, String),
    Dismiss(u32),
    /// The card of this notification has left the screen.
    Gone(u32),
    ClearNotifications,
    Tick,
    System(system::Event),
    Battery(DeviceDbusEvent),
    SettingsDaemon(settings_daemon::Event),
    VolumeEvent(VolumeEvent),
    Notifications(notifications::Event),
    SessionBus(Option<zbus::Connection>),
    Media(deck::Message),
    /// Go to the application that plays.
    OpenPlayer,
    StartPlayer(Arc<App>, Option<String>),
}

/// An on/off setting that is one key of a configuration.
struct Switch {
    config: Option<Config>,
    key: &'static str,
    on: bool,
}

impl Switch {
    fn new(config: Result<Config, cosmic::cosmic_config::Error>, key: &'static str) -> Self {
        let config = config
            .inspect_err(|err| tracing::error!("cannot open the configuration of {key}: {err}"))
            .ok();
        Self {
            config,
            key,
            on: false,
        }
    }

    fn load(&mut self, default: bool) {
        self.on = self
            .config
            .as_ref()
            .and_then(|c| c.get(self.key).ok())
            .unwrap_or(default);
    }

    fn toggle(&mut self) {
        if let Some(config) = &self.config {
            match config.set(self.key, !self.on) {
                Ok(()) => self.on = !self.on,
                Err(err) => tracing::error!("cannot set {}: {err}", self.key),
            }
        }
    }

    fn state(&self, available: bool) -> TileState {
        if available && self.config.is_some() {
            TileState::Ready {
                on: self.on,
                detail: None,
            }
        } else {
            TileState::Missing
        }
    }
}

pub struct Battery {
    pub percent: f64,
    pub charging: bool,
}

pub struct Brightness {
    pub level: i32,
    pub max: i32,
}

pub struct Shade {
    core: Core,
    surface: Option<SurfaceId>,
    pub power_menu: bool,

    /// `None` until the service was asked, `Some(None)` if there is no such radio.
    wifi: Option<Option<Radio>>,
    bluetooth: Option<Option<Radio>>,
    motion_sensor: Option<bool>,
    rotation_lock: Switch,
    dark_mode: Switch,
    do_not_disturb: Switch,
    night_light: Switch,
    keyboard: Switch,
    desktop_mode: Switch,
    has_night_light: bool,
    has_keyboard: bool,
    has_screenshot: bool,
    has_tailscale: bool,
    tailscale: Option<tailscale::Status>,
    pub has_osd: bool,

    pub battery: Option<Battery>,
    pub brightness: Option<Brightness>,
    brightness_requests: Option<UnboundedSender<settings_daemon::Request>>,
    brightness_sent: Option<Instant>,
    pub volume: Option<Volume>,
    volume_requests: Option<watch::Sender<Option<VolumeRequest>>>,
    volume_sent: Option<Instant>,
    volume_sound: Option<Instant>,
    announced: Option<watch::Sender<bool>>,
    pub clock_24h: bool,
    /// Whether things may move by themselves.
    pub motion: bool,

    applet: Option<NotificationsAppletProxy<'static>>,
    pub notifications: Vec<Notification>,
    /// Closed notifications whose cards are still on their way out.
    pub leaving: Vec<u32>,
    pub media: Deck,
    session_bus: Option<zbus::Connection>,
    panel: bool,
}

fn in_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}

/// Night light needs a compositor with gamma control. Without it the switch would do nothing.
fn has_gamma_control() -> bool {
    use wayland_client::globals::{GlobalListContents, registry_queue_init};
    use wayland_client::protocol::wl_registry::{self, WlRegistry};
    use wayland_client::{Connection, Dispatch, QueueHandle};

    struct Probe;
    impl Dispatch<WlRegistry, GlobalListContents> for Probe {
        fn event(
            _: &mut Self,
            _: &WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    let Ok(connection) = Connection::connect_to_env() else {
        return false;
    };
    registry_queue_init::<Probe>(&connection).is_ok_and(|(globals, _queue)| {
        globals.contents().with_list(|globals| {
            globals
                .iter()
                .any(|global| global.interface == "zwlr_gamma_control_manager_v1")
        })
    })
}

fn spawn(program: &str, arguments: &[&str], token: Option<String>) {
    let mut command = Process::new(program);
    command.args(arguments);
    if let Some(token) = token {
        command.env("XDG_ACTIVATION_TOKEN", &token);
        command.env("DESKTOP_STARTUP_ID", token);
    }
    tokio::spawn(cosmic_launch::process::spawn(command));
}

/// Makes a change that is on screen already, and takes it back if it fails.
fn or_undo(change: impl Future<Output = bool> + Send + 'static, undo: Message) -> Task<Message> {
    cosmic::task::future(async move { if change.await { Message::Tick } else { undo } })
}

impl Shade {
    fn is_open(&self) -> bool {
        self.surface.is_some()
    }

    fn open(&mut self) -> Task<Message> {
        if self.is_open() {
            return Task::none();
        }
        self.rotation_lock.load(false);
        self.dark_mode.load(true);
        self.do_not_disturb.load(false);
        self.night_light.load(false);
        self.keyboard.load(false);
        self.desktop_mode.load(false);
        self.clock_24h =
            Config::new(TIME_CONFIG, 1).is_ok_and(|c| c.get("military_time").unwrap_or(false));

        // The switch for the motion of windows counts here, too.
        self.motion = Config::new(COMPOSITOR_CONFIG, 1)
            .map_or(true, |c| c.get("tablet_motion").unwrap_or(true));

        self.media.open();

        let id = SurfaceId::unique();
        self.surface = Some(id);
        self.announce();
        get_layer_surface(SctkLayerSurfaceSettings {
            id,
            // Above full-screen apps.
            layer: Layer::Overlay,
            keyboard_interactivity: KeyboardInteractivity::OnDemand,
            anchor: Anchor::all(),
            namespace: "tablet-shade".into(),
            size: Some((None, None)),
            exclusive_zone: -1,
            ..Default::default()
        })
    }

    fn close(&mut self) -> Task<Message> {
        self.power_menu = false;
        self.volume_requests = None;
        self.brightness_requests = None;
        // The next value is the first one after opening, not a key press.
        self.volume = None;
        self.media.close();
        let leaving = std::mem::take(&mut self.leaving);
        self.notifications.retain(|n| !leaving.contains(&n.id));
        let surface = self.surface.take();
        self.announce();
        surface.map_or_else(Task::none, destroy_layer_surface)
    }

    fn announce(&self) {
        if let Some(announced) = &self.announced {
            announced.send_replace(self.is_open());
        }
    }

    fn volume_sound(&mut self) {
        if self
            .volume_sound
            .is_none_or(|at| at.elapsed() > SOUND_PAUSE)
        {
            self.volume_sound = Some(Instant::now());
            system::play_volume_sound();
        }
    }

    pub fn tile(&self, tile: Tile) -> TileState {
        let radio = |radio: &Option<Option<Radio>>| match radio {
            None => TileState::Disabled { detail: None },
            Some(None) => TileState::Missing,
            Some(Some(radio)) if radio.blocked => TileState::Disabled {
                detail: Some(crate::fl!("blocked")),
            },
            Some(Some(radio)) => TileState::Ready {
                on: radio.on,
                detail: radio.connected.clone().filter(|_| radio.on),
            },
        };
        match tile {
            Tile::Wifi => radio(&self.wifi),
            Tile::Bluetooth => radio(&self.bluetooth),
            Tile::RotationLock => match self.motion_sensor {
                None => TileState::Disabled { detail: None },
                Some(sensor) => self.rotation_lock.state(sensor),
            },
            Tile::DarkMode => self.dark_mode.state(true),
            Tile::DoNotDisturb => self.do_not_disturb.state(true),
            Tile::NightLight => self.night_light.state(self.has_night_light),
            Tile::AirplaneMode => match (&self.wifi, &self.bluetooth) {
                (None, _) | (_, None) => TileState::Disabled { detail: None },
                (Some(None), Some(None)) => TileState::Missing,
                _ => TileState::Ready {
                    on: self.airplane_mode(),
                    detail: None,
                },
            },
            // cosmic-settings-daemon passes the mode on to the rest of the desktop.
            Tile::DesktopMode => self.desktop_mode.state(true),
            Tile::Keyboard => self.keyboard.state(self.has_keyboard),
            Tile::Tailscale if !self.has_tailscale => TileState::Missing,
            Tile::Tailscale => match &self.tailscale {
                None => TileState::Disabled { detail: None },
                Some(status) => TileState::Ready {
                    on: status.on,
                    detail: Some(status.detail.clone()).filter(|detail| !detail.is_empty()),
                },
            },
            Tile::Screenshot if self.has_screenshot => TileState::Ready {
                on: false,
                detail: None,
            },
            Tile::Screenshot => TileState::Missing,
        }
    }

    fn airplane_mode(&self) -> bool {
        [&self.wifi, &self.bluetooth]
            .into_iter()
            .flatten()
            .flatten()
            .all(|radio| !radio.on || radio.blocked)
    }

    fn press_tile(&mut self, tile: Tile) -> Task<Message> {
        // The tile changes at once. The service reports the real state shortly after.
        let toggle = |radio: &mut Option<Option<Radio>>| {
            radio.as_mut().and_then(Option::as_mut).map(|radio| {
                radio.on = !radio.on;
                radio.on
            })
        };
        let state = |radio: &Option<Option<Radio>>| Some(radio.as_ref()?.as_ref()?.on);
        let before = Message::RadiosFailed {
            wifi: state(&self.wifi),
            bluetooth: state(&self.bluetooth),
        };
        match tile {
            Tile::Wifi => {
                if let Some(on) = toggle(&mut self.wifi) {
                    return or_undo(system::set_wifi(on), before);
                }
            }
            Tile::Bluetooth => {
                if let Some(on) = toggle(&mut self.bluetooth) {
                    return or_undo(system::set_bluetooth(on), before);
                }
            }
            Tile::AirplaneMode => {
                let on = !self.airplane_mode();
                let (wifi, bluetooth) = (&mut self.wifi, &mut self.bluetooth);
                let mut present = [false; 2];
                for (radio, present) in [wifi, bluetooth].into_iter().zip(&mut present) {
                    if let Some(Some(radio)) = radio {
                        radio.on = !on;
                        *present = true;
                    }
                }
                let change = system::set_airplane_mode(on, present[0], present[1]);
                return or_undo(change, before);
            }
            Tile::Tailscale => {
                let Some(status) = &mut self.tailscale else {
                    return Task::none();
                };
                if status.needs_app {
                    return cosmic::Application::update(self, Message::OpenTailscale);
                }
                status.on = !status.on;
                status.detail.clear();
                return cosmic::task::future(async {
                    Message::TailscaleToggled(tailscale::toggle().await)
                });
            }
            Tile::RotationLock => self.rotation_lock.toggle(),
            Tile::DarkMode => self.dark_mode.toggle(),
            Tile::DoNotDisturb => self.do_not_disturb.toggle(),
            Tile::NightLight => self.night_light.toggle(),
            Tile::DesktopMode => self.desktop_mode.toggle(),
            Tile::Keyboard => {
                self.keyboard.toggle();
                if self.keyboard.on {
                    // The keyboard is of no use behind the shade.
                    return self.close();
                }
            }
            Tile::Screenshot => {
                tokio::spawn(async {
                    // Wait until the shade is gone from the screen.
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    spawn("cosmic-screenshot", &[], None);
                });
                return self.close();
            }
        }
        Task::none()
    }

    fn send_brightness(&mut self) {
        if let (Some(requests), Some(brightness)) = (&self.brightness_requests, &self.brightness) {
            _ = requests.send(settings_daemon::Request::SetDisplayBrightness(
                brightness.level,
            ));
            self.brightness_sent = Some(Instant::now());
        }
    }

    fn request_volume(&mut self, request: VolumeRequest) {
        self.volume_sent = Some(Instant::now());
        if let Some(requests) = &self.volume_requests {
            requests.send_replace(Some(request));
        }
    }

    pub fn has_notification_service(&self) -> bool {
        self.applet.is_some()
    }

    fn invoke(&mut self, id: u32, action: String) -> Task<Message> {
        if let Some(applet) = self.applet.clone() {
            tokio::spawn(async move {
                if let Err(err) = applet.invoke_action(id, action).await {
                    tracing::error!("notification action: {err}");
                }
            });
        }
        self.close()
    }

    fn system_event(&mut self, event: system::Event) {
        match event {
            system::Event::Wifi(radio) => self.wifi = Some(radio),
            system::Event::Bluetooth(radio) => self.bluetooth = Some(radio),
            system::Event::MotionSensor(present) => self.motion_sensor = Some(present),
        }
    }

    /// Takes notifications off the list. If the user can see them, their cards leave first.
    fn remove(&mut self, ids: &[u32]) {
        if !self.is_open() || !self.motion {
            return self.notifications.retain(|n| !ids.contains(&n.id));
        }
        for id in ids {
            if !self.leaving.contains(id) && self.notifications.iter().any(|n| n.id == *id) {
                self.leaving.push(*id);
            }
        }
    }

    fn notification_event(&mut self, event: notifications::Event) {
        match event {
            notifications::Event::Connected(applet) => self.applet = Some(applet),
            notifications::Event::New(notification) => {
                self.leaving.retain(|id| *id != notification.id);
                notifications::insert(&mut self.notifications, *notification);
            }
            notifications::Event::Closed(id) => self.remove(&[id]),
            notifications::Event::Disconnected => {
                self.applet = None;
                if self.panel {
                    // Only the panel can get a new socket. cosmic-session restarts the panel together with the
                    // notification service, and the new panel starts a new shade.
                    std::process::exit(0);
                }
            }
        }
    }
}

impl cosmic::Application for Shade {
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = Flags;
    type Message = Message;
    const APP_ID: &'static str = APP_ID;

    fn init(core: Core, flags: Flags) -> (Self, Task<Message>) {
        crate::localize::localize();
        let theme_mode = cosmic::cosmic_theme::ThemeMode::config();
        let mut shade = Self {
            core,
            surface: None,
            power_menu: false,
            wifi: None,
            bluetooth: None,
            motion_sensor: None,
            rotation_lock: Switch::new(Config::new(TABLET_CONFIG, 1), "rotation_lock"),
            dark_mode: Switch::new(theme_mode, "is_dark"),
            do_not_disturb: Switch::new(
                Config::new(
                    cosmic_notifications_config::ID,
                    cosmic_notifications_config::NotificationsConfig::VERSION,
                ),
                "do_not_disturb",
            ),
            night_light: Switch::new(Config::new(NIGHT_LIGHT_CONFIG, 1), "enabled"),
            desktop_mode: Switch::new(Config::new(TABLET_CONFIG, 1), "desktop_mode"),
            keyboard: Switch::new(cosmic_osk_config::Config::handler(), "always_shown"),
            has_night_light: has_gamma_control(),
            has_keyboard: in_path("cosmic-osk"),
            has_screenshot: in_path("cosmic-screenshot"),
            has_tailscale: in_path(tailscale::APP),
            tailscale: None,
            has_osd: in_path("cosmic-osd"),
            battery: None,
            brightness: None,
            brightness_requests: None,
            brightness_sent: None,
            volume: None,
            volume_requests: None,
            clock_24h: false,
            motion: true,
            applet: None,
            notifications: Vec::new(),
            leaving: Vec::new(),
            media: Deck::default(),
            session_bus: None,
            volume_sent: None,
            volume_sound: None,
            announced: None,
            panel: flags.panel,
        };
        let bus = cosmic::task::future(async {
            Message::SessionBus(zbus::Connection::session().await.ok())
        });
        let open = if flags.panel || flags.command == Some(Command::Close) {
            Task::none()
        } else {
            shade.open()
        };
        (shade, Task::batch([bus, open]))
    }

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn dbus_activation(&mut self, message: dbus_activation::Message) -> Task<Message> {
        match message.msg {
            dbus_activation::Details::Activate if self.is_open() => self.close(),
            dbus_activation::Details::Activate => self.open(),
            dbus_activation::Details::ActivateAction { action, .. } => {
                if action == Command::Open.to_string() {
                    self.open()
                } else if action == Command::Close.to_string() {
                    self.close()
                } else if action == Command::MakeWay.to_string() && !self.panel {
                    std::process::exit(0);
                } else {
                    Task::none()
                }
            }
            dbus_activation::Details::Open { .. } => Task::none(),
        }
    }

    fn on_escape(&mut self) -> Task<Message> {
        self.close()
    }

    fn on_close_requested(&self, id: SurfaceId) -> Option<Message> {
        (self.surface == Some(id)).then_some(Message::Close)
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subscriptions = vec![
            notifications::subscription().map(Message::Notifications),
            mpris::subscription().map(|event| Message::Media(deck::Message::Player(event))),
        ];
        // Also ask once before the first use, so that the first shade already has the right tiles.
        let services_known =
            self.wifi.is_some() && self.bluetooth.is_some() && self.motion_sensor.is_some();
        if self.is_open() || !services_known {
            subscriptions.push(system::services().map(Message::System));
        }
        if self.is_open() {
            subscriptions.extend([
                system::volume().map(Message::VolumeEvent),
                device_subscription("shade-battery").map(Message::Battery),
                Subscription::run(minutes),
            ]);
            if self.media.moves() {
                subscriptions.push(Subscription::run(seconds));
            }
            if self.has_tailscale {
                subscriptions.push(tailscale::status().map(Message::Tailscale));
            }
            if let Some(bus) = &self.session_bus {
                subscriptions
                    .push(settings_daemon::subscription(bus.clone()).map(Message::SettingsDaemon));
            }
        }
        Subscription::batch(subscriptions)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Close => return self.close(),
            Message::Tile(tile) => return self.press_tile(tile),
            Message::Settings(page) => {
                return request_token(Some(APP_ID.into()), self.surface).map(move |token| {
                    cosmic::action::app(Message::Token(page.unwrap_or_default(), token))
                });
            }
            Message::Token(page, token) => {
                let page = [page];
                spawn(
                    "cosmic-settings",
                    if page[0].is_empty() { &[] } else { &page },
                    token,
                );
                return self.close();
            }
            Message::Tailscale(status) => self.tailscale = status,
            Message::TailscaleToggled(true) => {}
            Message::TailscaleToggled(false) | Message::OpenTailscale => {
                return request_token(Some(APP_ID.into()), self.surface)
                    .map(|token| cosmic::action::app(Message::TailscaleToken(token)));
            }
            Message::TailscaleToken(token) => {
                spawn(tailscale::APP, &[], token);
                return self.close();
            }
            Message::TogglePowerMenu => self.power_menu = !self.power_menu,
            Message::Lock => {
                tokio::spawn(system::lock());
                return self.close();
            }
            Message::Power(action) => {
                match action {
                    PowerAction::Suspend => _ = tokio::spawn(system::suspend()),
                    // These ask for confirmation, with a countdown.
                    PowerAction::Restart => spawn("cosmic-osd", &["restart"], None),
                    PowerAction::ShutDown => spawn("cosmic-osd", &["shutdown"], None),
                    PowerAction::LogOut => spawn("cosmic-osd", &["log-out"], None),
                }
                return self.close();
            }
            Message::Brightness(level) => {
                if let Some(brightness) = &mut self.brightness {
                    brightness.level = level;
                }
                let due = self
                    .brightness_sent
                    .is_none_or(|at| at.elapsed().as_millis() >= 50);
                if due {
                    self.send_brightness();
                }
            }
            Message::BrightnessReleased => self.send_brightness(),
            Message::Volume(level) => {
                self.volume = Some(Volume {
                    level,
                    muted: false,
                });
                self.request_volume(VolumeRequest::Set(level));
            }
            Message::VolumeReleased => self.volume_sound(),
            Message::RadiosFailed { wifi, bluetooth } => {
                for (radio, before) in [(&mut self.wifi, wifi), (&mut self.bluetooth, bluetooth)] {
                    if let (Some(Some(radio)), Some(on)) = (radio, before) {
                        radio.on = on;
                    }
                }
            }
            Message::ToggleMute => {
                if let Some(volume) = &mut self.volume {
                    volume.muted = !volume.muted;
                }
                self.request_volume(VolumeRequest::ToggleMute);
            }
            Message::Activate(id) => {
                let action = self
                    .notifications
                    .iter()
                    .find(|n| n.id == id)
                    .and_then(notifications::default_action)
                    .map(ToString::to_string);
                if let Some(action) = action {
                    return self.invoke(id, action);
                }
            }
            Message::Action(id, action) => return self.invoke(id, action),
            Message::Dismiss(id) => {
                self.remove(&[id]);
                tokio::spawn(notifications::close(vec![id]));
            }
            Message::Gone(id) => {
                self.leaving.retain(|leaving| *leaving != id);
                self.notifications.retain(|n| n.id != id);
            }
            Message::ClearNotifications => {
                let ids: Vec<_> = self.notifications.iter().map(|n| n.id).collect();
                self.remove(&ids);
                tokio::spawn(notifications::close(ids));
            }
            Message::Tick => {}
            Message::System(event) => self.system_event(event),
            Message::Battery(DeviceDbusEvent::NoBattery) => self.battery = None,
            Message::Battery(DeviceDbusEvent::Update {
                on_battery,
                percent,
                ..
            }) => {
                self.battery = Some(Battery {
                    percent,
                    charging: !on_battery,
                });
            }
            Message::SettingsDaemon(event) => match event {
                settings_daemon::Event::Sender(requests) => {
                    self.brightness_requests = Some(requests);
                }
                settings_daemon::Event::MaxDisplayBrightness(max) => {
                    let level = self.brightness.as_ref().map_or(max, |b| b.level);
                    self.brightness = (max > 0).then_some(Brightness { level, max });
                }
                settings_daemon::Event::DisplayBrightness(level) => {
                    // Echoes of our own requests must not move the slider under the finger.
                    let ours = self.brightness_sent.is_some_and(|at| at.elapsed() < ECHO);
                    if let Some(brightness) = &mut self.brightness
                        && !ours
                    {
                        brightness.level = level;
                    }
                }
            },
            Message::VolumeEvent(event) => match event {
                VolumeEvent::Ready(requests) => self.volume_requests = Some(requests),
                VolumeEvent::Changed(volume) => {
                    if self.volume_sent.is_some_and(|at| at.elapsed() < ECHO) {
                        return Task::none();
                    }
                    // Without a value from before, this is the first one after opening.
                    let changed = self.volume.is_some_and(|before| before != volume);
                    self.volume = Some(volume);
                    if changed && self.is_open() {
                        // A volume key. cosmic-osd leaves the sound to the shade.
                        self.volume_sound();
                    }
                }
                VolumeEvent::Gone => self.volume = None,
            },
            Message::Notifications(event) => self.notification_event(event),
            Message::SessionBus(bus) => {
                self.announced = bus.clone().map(|bus| system::announce(bus, OPEN_NAME));
                self.announce();
                self.media.set_bus(bus.clone());
                self.session_bus = bus;
            }
            Message::Media(message) => return media_task(self.media.update(message)),
            Message::OpenPlayer => match self.media.show_player() {
                Way::None => {}
                Way::Done(task) => return Task::batch([media_task(task), self.close()]),
                Way::Start(app) => {
                    return request_token(Some(APP_ID.into()), self.surface).map(move |token| {
                        cosmic::action::app(Message::StartPlayer(app.clone(), token))
                    });
                }
            },
            Message::StartPlayer(app, token) => {
                if let Some(bus) = self.session_bus.clone() {
                    tokio::spawn(async move { app.start(&bus, token).await });
                }
                return self.close();
            }
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        cosmic::widget::space().into()
    }

    fn view_window(&self, _id: SurfaceId) -> Element<'_, Message> {
        self.view_shade()
    }
}

fn media_task(task: Task<deck::Message>) -> Task<Message> {
    task.map(|action| action.map(Message::Media))
}

/// Ticks for the position of what plays. This runs only while that is on screen.
fn seconds() -> impl cosmic::iced::futures::Stream<Item = Message> {
    use cosmic::iced::futures::{SinkExt, channel::mpsc::Sender};
    stream::channel(1, |mut output: Sender<Message>| async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            _ = output.send(Message::Tick).await;
        }
    })
}

/// Ticks at the start of every minute, for the clock.
fn minutes() -> impl cosmic::iced::futures::Stream<Item = Message> {
    use cosmic::iced::futures::{SinkExt, channel::mpsc::Sender};
    stream::channel(1, |mut output: Sender<Message>| async move {
        loop {
            let second = jiff::ZonedDateTime::now()
                .second()
                .clamp(0, 59)
                .unsigned_abs();
            tokio::time::sleep(Duration::from_secs(60 - u64::from(second))).await;
            _ = output.send(Message::Tick).await;
        }
    })
}
