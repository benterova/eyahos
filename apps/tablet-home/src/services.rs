// SPDX-License-Identifier: GPL-3.0-only

//! Everything that talks to other programs over D-Bus. It runs in a thread of its own and sleeps until something happens.

use crate::apps::App;
use crate::config::APP_ID;
use crate::notices::plain;
use crate::player::process_names;
use calloop::channel;
use futures_util::StreamExt;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use zbus::fdo::{DBusProxy, MonitoringProxy, PropertiesProxy, RequestNameFlags, RequestNameReply};
use zbus::message::Type;
use zbus::names::{BusName, InterfaceName};
use zbus::{Connection, MatchRule, MessageStream};
use zbus::{OwnedObjectPath, OwnedVariant, Variant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Go back to the start view.
    Home,
    /// Open the list of all applications.
    Apps,
    Search,
}

impl Command {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "home" => Self::Home,
            "apps" => Self::Apps,
            "search" => Self::Search,
            _ => return None,
        })
    }
}

/// Whether the user likes a track. Only some players say, on an interface of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Liked {
    /// The player does not know yet.
    Unknown,
    No,
    Yes,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Media {
    /// Bus name of the player.
    pub player: String,
    /// What the player calls itself: the id of its desktop file, and its name.
    pub names: [String; 2],
    /// Names of its process.
    pub process: Vec<String>,
    /// It can show its window itself.
    pub can_raise: bool,
    pub title: String,
    pub artist: String,
    pub art: Option<PathBuf>,
    pub playing: bool,
    pub can_next: bool,
    pub can_previous: bool,
    pub track: Option<OwnedObjectPath>,
    /// About this track. `None` if the player has nothing to say about that.
    pub liked: Option<Liked>,
}

impl Media {
    /// What may name the application, the surest first.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        let [entry, name] = &self.names;
        // A sandbox knows best which application it is. Inside of it, players may use other names.
        let (sandbox, process) = match self.process.split_first() {
            Some((first, rest)) if first.contains('.') => (Some(first), rest),
            _ => (None, &self.process[..]),
        };
        sandbox
            .into_iter()
            .chain([entry])
            .chain(process)
            .chain([name])
            .map(String::as_str)
            .filter(|name| !name.is_empty())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaCommand {
    /// Show the window of the player.
    Raise,
    PlayPause,
    Next,
    Previous,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub id: u32,
    /// The desktop file id and the name that came with the notification.
    pub names: [String; 2],
    pub summary: String,
    pub body: String,
    pub at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

#[derive(Debug)]
pub enum Event {
    Command(Command),
    /// Open the card of the application with this id, for the dock. The answer tells whether there is such an application.
    Card(String, tokio::sync::oneshot::Sender<bool>),
    /// The processes of the application with this id.
    Running(String, crate::who::Running),
    Media(Option<Media>),
    Notices(Vec<Notice>),
    Battery(Option<Battery>),
    /// A memory card or a stick was mounted here.
    Mounted(PathBuf),
    /// It was removed.
    Unmounted(PathBuf),
}

pub enum Request {
    Launch {
        app: Arc<App>,
        action: Option<String>,
        token: Option<String>,
    },
    /// Run a program that is not in the list of applications.
    Run {
        command: Vec<String>,
        token: Option<String>,
    },
    Media(MediaCommand),
    /// Like this track of the player on the card, or not any more.
    Like(OwnedObjectPath, bool),
    /// Open the overview of recent applications.
    Recents,
    /// Dismiss notifications.
    Dismiss(Vec<u32>),
}

/// Starts the services. Returns `None` if another instance runs, after passing `command` on to it.
pub fn start(
    command: Option<Command>,
    events: channel::Sender<Event>,
) -> Option<UnboundedSender<Request>> {
    let (requests, queue) = unbounded_channel();
    let (started, is_first) = mpsc::channel();
    std::thread::Builder::new()
        .name("services".into())
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("cannot start the runtime")
                .block_on(run(command, events, queue, started));
        })
        .expect("cannot start a thread");
    is_first.recv().unwrap_or(false).then_some(requests)
}

async fn run(
    command: Option<Command>,
    events: channel::Sender<Event>,
    queue: UnboundedReceiver<Request>,
    started: mpsc::Sender<bool>,
) {
    let session = match Connection::session().await {
        Ok(session) => match become_the_instance(&session, command, &events).await {
            Ok(first) => {
                _ = started.send(first);
                if !first {
                    return;
                }
                Some(session)
            }
            Err(err) => {
                tracing::error!("cannot offer the D-Bus service: {err}");
                _ = started.send(true);
                Some(session)
            }
        },
        Err(err) => {
            tracing::error!("no session bus: {err}");
            _ = started.send(true);
            None
        }
    };

    let log = |what: &'static str, result: zbus::Result<()>| {
        if let Err(err) = result {
            tracing::warn!("{what}: {err}");
        }
    };
    let (media_commands, media_queue) = unbounded_channel::<MediaRequest>();
    tokio::join!(
        async {
            if let Some(session) = &session {
                log("media players", media(session, &events, media_queue).await);
            }
        },
        async { log("notifications", notifications(&events).await) },
        async { log("battery", battery(&events).await) },
        async { log("storage", mounts(&events).await.map_err(Into::into)) },
        requests(session.as_ref(), queue, media_commands),
    );
}

/// The interface that libcosmic uses for its single instance applications.
struct Activation(channel::Sender<Event>);

#[zbus::interface(name = "org.freedesktop.DbusActivation")]
impl Activation {
    fn activate(&self, _platform_data: HashMap<&str, Variant<'_>>) {
        _ = self.0.send(Event::Command(Command::Home));
    }

    /// `card` takes the id of an application, and fails if it is not known.
    async fn activate_action(
        &self,
        action_name: &str,
        parameter: Vec<&str>,
        _platform_data: HashMap<&str, Variant<'_>>,
    ) -> zbus::fdo::Result<()> {
        if action_name == "card" {
            let (answer, known) = tokio::sync::oneshot::channel();
            let id = parameter.first().copied().unwrap_or_default().to_owned();
            _ = self.0.send(Event::Card(id, answer));
            return match known.await {
                Ok(true) => Ok(()),
                _ => Err(zbus::fdo::Error::InvalidArgs("no such application".into())),
            };
        }
        if let Some(command) = Command::parse(action_name) {
            _ = self.0.send(Event::Command(command));
        }
        Ok(())
    }
}

async fn become_the_instance(
    session: &Connection,
    command: Option<Command>,
    events: &channel::Sender<Event>,
) -> zbus::Result<bool> {
    let path = format!("/{}", APP_ID.replace('.', "/"));
    session
        .object_server()
        .at(path.as_str(), Activation(events.clone()))
        .await?;
    let reply = DBusProxy::new(session)
        .await?
        .request_name(APP_ID.try_into()?, RequestNameFlags::DO_NOT_QUEUE)
        .await?;
    if reply != RequestNameReply::Exists {
        return Ok(true);
    }
    let action = match command {
        Some(Command::Apps) => "apps",
        Some(Command::Search) => "search",
        Some(Command::Home) | None => "home",
    };
    let no_data = HashMap::<&str, Variant<'_>>::new();
    session
        .call_method(
            Some(APP_ID),
            path,
            Some("org.freedesktop.DbusActivation"),
            "ActivateAction",
            &(action, Vec::<&str>::new(), no_data),
        )
        .await?;
    Ok(false)
}

async fn requests(
    session: Option<&Connection>,
    mut queue: UnboundedReceiver<Request>,
    media: UnboundedSender<MediaRequest>,
) {
    while let Some(request) = queue.recv().await {
        let environment = |token: Option<String>| {
            token.map_or_else(Vec::new, |token| {
                vec![
                    ("XDG_ACTIVATION_TOKEN".to_owned(), token.clone()),
                    ("DESKTOP_STARTUP_ID".to_owned(), token),
                ]
            })
        };
        match request {
            Request::Launch { app, action, token } => {
                let Some(session) = session.cloned() else {
                    continue;
                };
                tokio::spawn(async move {
                    let no_files: &[&str] = &[];
                    let result = cosmic_launch::spawn(
                        &session,
                        &*app,
                        action.as_deref(),
                        &[],
                        None,
                        environment(token),
                        no_files,
                    )
                    .await;
                    if let Err(err) = result {
                        tracing::error!("cannot start {}: {err:?}", app.id);
                    }
                });
            }
            Request::Run { command, token } => {
                let Some((program, arguments)) = command.split_first() else {
                    continue;
                };
                let mut process = std::process::Command::new(program);
                process.args(arguments).envs(environment(token));
                tokio::spawn(cosmic_launch::process::spawn(process));
            }
            Request::Media(command) => _ = media.send(MediaRequest::Command(command)),
            Request::Like(track, like) => _ = media.send(MediaRequest::Like(track, like)),
            Request::Recents => {
                if let Some(session) = session.cloned() {
                    tokio::spawn(show_recents(session));
                }
            }
            Request::Dismiss(ids) => {
                let Some(session) = session.cloned() else {
                    continue;
                };
                tokio::spawn(async move {
                    let name = "org.freedesktop.Notifications";
                    let path = "/org/freedesktop/Notifications";
                    for id in ids {
                        let method = "CloseNotification";
                        let result = session
                            .call_method(Some(name), path, Some(name), method, &id)
                            .await;
                        if let Err(err) = result {
                            tracing::warn!("cannot dismiss a notification: {err}");
                        }
                    }
                });
            }
        }
    }
}

/// Asks the compositor for its overview. An older one does not have it, and then nothing happens.
async fn show_recents(session: Connection) {
    const NAME: &str = "io.github.cosmic_ext.TabletCompositor";
    const PATH: &str = "/io/github/cosmic_ext/TabletCompositor";
    let call = session.call_method(Some(NAME), PATH, Some(NAME), "ShowRecents", &());
    match tokio::time::timeout(std::time::Duration::from_secs(2), call).await {
        Ok(Ok(_)) => {}
        Ok(Err(err)) => tracing::warn!("cannot open the overview: {err}"),
        Err(_) => tracing::warn!("cannot open the overview: no answer"),
    }
}

const PLAYER_PREFIX: &str = "org.mpris.MediaPlayer2.";
const PLAYER_PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
/// Has the property `Liked`, a track and `yes`, `no`, `unknown` or `unsupported`, and the method `SetLiked`. MPRIS has
/// nothing like it, so this is our own, and our Spotifast offers it.
const LIKE: &str = "io.github.cosmic_ext.MediaLike1";
/// When a player is asked whether it did what the heart says. The home screen shows the tap, whatever the player says,
/// for less than this.
const CHECK: Duration = Duration::from_millis(1200);

enum MediaRequest {
    Command(MediaCommand),
    Like(OwnedObjectPath, bool),
    /// Tell the home screen again how it is with this player, also if that is no news.
    Check(String),
}

/// Follows the media players on the bus and reports the one that matters.
async fn media(
    session: &Connection,
    events: &channel::Sender<Event>,
    mut commands: UnboundedReceiver<MediaRequest>,
) -> zbus::Result<()> {
    let dbus = DBusProxy::new(session).await?;
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.DBus.Properties")
        .member("PropertiesChanged")
        .path(PLAYER_PATH)
        .build()?;
    let mut changes = MessageStream::for_match_rule(rule, session, None).await?;
    let mut owners = dbus.receive_name_owner_changed().await?;

    // The player that changed last is at the end. The key is its unique name.
    let mut players: Vec<(String, Media)> = Vec::new();
    for name in dbus.list_names().await? {
        if name.starts_with(PLAYER_PREFIX)
            && let Ok(owner) = dbus.get_name_owner(name.as_ref()).await
            && let Some(player) = read_player(session, name.as_str(), None).await
        {
            players.push((owner.to_string(), player));
        }
    }
    let mut shown = None;
    let mut again = false;
    let (check, mut checks) = unbounded_channel();
    loop {
        // What plays wins, and among those the latest.
        let current = players
            .iter()
            .rev()
            .find(|(_, player)| player.playing)
            .or_else(|| players.last())
            .map(|(_, player)| player.clone())
            .filter(|player| !player.title.is_empty());
        if current != shown || std::mem::take(&mut again) {
            shown.clone_from(&current);
            _ = events.send(Event::Media(current));
        }

        tokio::select! {
            Some(change) = owners.next() => {
                let Ok(args) = change.args() else { continue };
                let name = args.name().as_str();
                if !name.starts_with(PLAYER_PREFIX) {
                    continue;
                }
                players.retain(|(_, player)| player.player != name);
                if let Some(owner) = args.new_owner().as_ref()
                    && let Some(player) = read_player(session, name, None).await
                {
                    players.push((owner.to_string(), player));
                }
            }
            Some(Ok(change)) = changes.next() => {
                let Some(sender) = change.header().sender().map(ToString::to_string) else { continue };
                let Some(at) = players.iter().position(|(owner, _)| *owner == sender) else { continue };
                type Body = (String, HashMap<String, OwnedVariant>, Vec<String>);
                let Ok((interface, changed, missing)) = change.body().deserialize::<Body>() else { continue };
                if !worth_reading(&interface, changed.keys().chain(&missing)) {
                    continue;
                }
                let (owner, old) = players.remove(at);
                match read_player(session, &old.player, Some(&old)).await {
                    Some(player) if player.playing => players.push((owner, player)),
                    Some(player) => players.insert(at, (owner, player)),
                    None => {}
                }
            }
            Some(MediaRequest::Check(name)) = checks.recv() => {
                let Some(at) = players.iter().position(|(_, player)| player.player == name) else { continue };
                if let Some(player) = read_player(session, &name, Some(&players[at].1)).await {
                    players[at].1 = player;
                }
                again = true;
            }
            Some(request) = commands.recv() => {
                let Some(player) = &shown else { continue };
                let (interface, method) = match request {
                    MediaRequest::Command(MediaCommand::Raise) => (ROOT, "Raise"),
                    MediaRequest::Command(MediaCommand::PlayPause) => (PLAYER, "PlayPause"),
                    MediaRequest::Command(MediaCommand::Next) => (PLAYER, "Next"),
                    MediaRequest::Command(MediaCommand::Previous) => (PLAYER, "Previous"),
                    MediaRequest::Like(track, like) => {
                        tokio::spawn(set_liked(session.clone(), player.player.clone(), track, like, check.clone()));
                        continue;
                    }
                    MediaRequest::Check(_) => continue,
                };
                // A player that hangs must not hold up the others.
                let (session, player) = (session.clone(), player.player.clone());
                tokio::spawn(async move {
                    let result = session.call_method(Some(player.as_str()), PLAYER_PATH, Some(interface), method, &()).await;
                    if let Err(err) = result {
                        tracing::warn!("{player}: {err}");
                    }
                });
            }
            else => return Ok(()),
        }
    }
}

/// Names the state and not a change, so that nothing goes wrong if the track changes meanwhile.
async fn set_liked(
    session: Connection,
    player: String,
    track: OwnedObjectPath,
    like: bool,
    check: UnboundedSender<MediaRequest>,
) {
    let name = Some(player.as_str());
    let arguments = (track, like);
    let call = session.call_method(name, PLAYER_PATH, Some(LIKE), "SetLiked", &arguments);
    match tokio::time::timeout(CHECK, call).await {
        Ok(Ok(_)) => {}
        Ok(Err(err)) => tracing::warn!("{player}: {err}"),
        Err(_) => tracing::warn!("{player}: no answer"),
    }
    tokio::time::sleep(CHECK).await;
    _ = check.send(MediaRequest::Check(player));
}

/// Whether a change of a player matters here. Some players announce their position all the time while they play, which
/// is not shown. The name of the player and whether it can show its window are on the other interface.
fn worth_reading<'a>(interface: &str, mut names: impl Iterator<Item = &'a String>) -> bool {
    interface == ROOT || interface == LIKE || (interface == PLAYER && names.any(|name| name != "Position"))
}

/// `old` is what was known of the player before.
async fn read_player(session: &Connection, name: &str, old: Option<&Media>) -> Option<Media> {
    let process = match old {
        Some(old) => old.process.clone(),
        None => {
            let name = BusName::try_from(name.to_owned()).ok()?;
            let bus = DBusProxy::new(session).await.ok()?;
            let pid = bus.get_connection_unix_process_id(name).await;
            pid.map(process_names).unwrap_or_default()
        }
    };
    let properties = PropertiesProxy::builder(session)
        .destination(BusName::try_from(name.to_owned()).ok()?)
        .path(PLAYER_PATH)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
        .ok()?;
    let read = async {
        let player = properties
            .get_all(InterfaceName::from_static_str(PLAYER).ok()?)
            .await
            .ok()?;
        let root = properties
            .get_all(InterfaceName::from_static_str(ROOT).ok()?)
            .await
            .unwrap_or_default();
        Some((player, root))
    };
    let (player, root) = tokio::time::timeout(std::time::Duration::from_secs(2), read)
        .await
        .ok()??;

    // Nearly every player says at once that it does not know this. One that says nothing is not lost for it.
    let like = properties.get_all(InterfaceName::from_static_str(LIKE).ok()?);
    let like = tokio::time::timeout(Duration::from_millis(500), like).await;

    let text = |map: &HashMap<String, OwnedVariant>, key: &str| {
        map.get(key)
            .and_then(|value| value.downcast_ref::<&str>().ok())
            .unwrap_or_default()
            .to_owned()
    };
    let flag = |key: &str| {
        player
            .get(key)
            .is_some_and(|value| value.downcast_ref::<bool>().unwrap_or(false))
    };
    let metadata: HashMap<String, OwnedVariant> = player
        .get("Metadata")
        .and_then(|value| value.try_clone().ok())
        .and_then(|value| value.try_into().ok())
        .unwrap_or_default();
    let artists: Vec<String> = metadata
        .get("xesam:artist")
        .and_then(|value| value.try_clone().ok())
        .and_then(|value| value.try_into().ok())
        .unwrap_or_default();
    let track = metadata
        .get("mpris:trackid")
        .and_then(|value| OwnedObjectPath::try_from(value.try_clone().ok()?).ok());
    let like = like.ok().and_then(Result::ok);
    let liked = like.and_then(|like| liked(like.get("Liked")?, track.as_ref()));
    let status = text(&player, "PlaybackStatus");
    Some(Media {
        player: name.to_owned(),
        process,
        can_raise: root
            .get("CanRaise")
            .is_some_and(|value| value.downcast_ref::<bool>().unwrap_or(false)),
        names: [text(&root, "DesktopEntry"), text(&root, "Identity")],
        title: if status == "Stopped" {
            String::new()
        } else {
            text(&metadata, "xesam:title")
        },
        artist: artists.join(", "),
        art: file_path(&text(&metadata, "mpris:artUrl")),
        playing: status == "Playing",
        can_next: flag("CanGoNext"),
        can_previous: flag("CanGoPrevious"),
        track,
        liked,
    })
}

/// What the property `Liked` says about this track. `None` if it cannot be liked.
fn liked(value: &OwnedVariant, track: Option<&OwnedObjectPath>) -> Option<Liked> {
    let (about, liked) = <(OwnedObjectPath, String)>::try_from(value.try_clone().ok()?).ok()?;
    let liked = match liked.as_str() {
        "yes" => Liked::Yes,
        "no" => Liked::No,
        "unknown" => Liked::Unknown,
        _ => return None,
    };
    // Right after a change of the track the player may speak about another one.
    Some(if track == Some(&about) {
        liked
    } else {
        Liked::Unknown
    })
}

/// The path of a `file://` address. Covers from the network are not loaded.
pub fn file_path(url: &str) -> Option<PathBuf> {
    let path = url.strip_prefix("file://")?;
    let mut bytes = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let Some((first, tail)) = rest.split_first() {
        let code = (*first == b'%')
            .then(|| tail.get(..2))
            .flatten()
            .and_then(|code| u8::from_str_radix(std::str::from_utf8(code).ok()?, 16).ok());
        bytes.push(code.unwrap_or(*first));
        rest = if code.is_some() { &tail[2..] } else { tail };
    }
    Some(PathBuf::from(String::from_utf8(bytes).ok()?))
}

/// Keeps the list of notifications that were not dismissed yet.
///
/// cosmic-notifications hands notifications only to applets of the panel. The home screen is none, so it asks the bus for
/// a copy of the calls that applications make to the notification service, and of nothing else.
async fn notifications(events: &channel::Sender<Event>) -> zbus::Result<()> {
    const NAME: &str = "org.freedesktop.Notifications";
    let bus = Connection::session().await?;
    let rules = [
        MatchRule::builder()
            .msg_type(Type::MethodCall)
            .interface(NAME)
            .member("Notify")
            .build()?,
        MatchRule::builder()
            .msg_type(Type::MethodReturn)
            .sender(NAME)
            .build()?,
        MatchRule::builder()
            .msg_type(Type::Signal)
            .interface(NAME)
            .member("NotificationClosed")
            .build()?,
    ];
    let mut messages = MessageStream::from(&bus);
    MonitoringProxy::new(&bus)
        .await?
        .become_monitor(&rules, 0)
        .await?;

    let mut list: Vec<Notice> = Vec::new();
    // Calls without an answer: the caller, the number of the call, and the notification.
    let mut pending: Vec<(String, u32, Notice)> = Vec::new();
    while let Some(message) = messages.next().await {
        let Ok(message) = message else { continue };
        let header = message.header();
        match message.message_type() {
            Type::MethodCall if header.member().is_some_and(|member| member == "Notify") => {
                type Body<'a> = (
                    &'a str,
                    u32,
                    &'a str,
                    &'a str,
                    &'a str,
                    Vec<&'a str>,
                    HashMap<&'a str, Variant<'a>>,
                    i32,
                );
                let body = message.body();
                let Ok((app, id, _icon, summary, text, _actions, hints, _timeout)) =
                    body.deserialize::<Body<'_>>()
                else {
                    continue;
                };
                if matches!(hints.get("transient"), Some(Variant::Bool(true))) {
                    continue;
                }
                // Such as the volume: shown once and not kept.
                if matches!(hints.get("transient"), Some(Variant::Bool(true))) {
                    continue;
                }
                let entry = match hints.get("desktop-entry") {
                    Some(Variant::Str(entry)) => entry.trim_end_matches(".desktop").to_owned(),
                    _ => String::new(),
                };
                let notice = Notice {
                    id,
                    names: [entry, app.to_owned()],
                    summary: plain(summary),
                    body: plain(text),
                    at: Instant::now(),
                };
                let sender = header.sender().map(ToString::to_string).unwrap_or_default();
                if pending.len() > 32 {
                    pending.remove(0);
                }
                pending.push((sender, message.primary_header().serial_num().get(), notice));
            }
            Type::MethodReturn => {
                let (Some(to), Some(serial)) = (header.destination(), header.reply_serial()) else {
                    continue;
                };
                let Some(at) = pending
                    .iter()
                    .position(|(sender, call, _)| to.as_str() == sender && *call == serial.get())
                else {
                    continue;
                };
                let (.., mut notice) = pending.remove(at);
                let Ok(id) = message.body().deserialize::<u32>() else {
                    continue;
                };
                notice.id = id;
                list.retain(|old| old.id != id);
                list.push(notice);
                if list.len() > 100 {
                    list.remove(0);
                }
                _ = events.send(Event::Notices(list.clone()));
            }
            Type::Signal => {
                let Ok((id, _reason)) = message.body().deserialize::<(u32, u32)>() else {
                    continue;
                };
                let count = list.len();
                list.retain(|notice| notice.id != id);
                if list.len() != count {
                    _ = events.send(Event::Notices(list.clone()));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

async fn battery(events: &channel::Sender<Event>) -> zbus::Result<()> {
    const PATH: &str = "/org/freedesktop/UPower/devices/DisplayDevice";
    let system = Connection::system().await?;
    let properties = PropertiesProxy::builder(&system)
        .destination("org.freedesktop.UPower")
        .path(PATH)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?;
    let mut changes = properties.receive_properties_changed().await?;
    let mut shown = None;
    loop {
        let device = InterfaceName::from_static_str("org.freedesktop.UPower.Device")?;
        let device = properties.get_all(device).await?;
        let get = |key: &str| device.get(key);
        let present =
            get("IsPresent").is_some_and(|value| value.downcast_ref::<bool>().unwrap_or(false));
        let percent = get("Percentage").and_then(|value| value.downcast_ref::<f64>().ok());
        // 1 is charging, 4 is full, 5 is waiting to charge.
        let state = get("State")
            .and_then(|value| value.downcast_ref::<u32>().ok())
            .unwrap_or(0);
        let battery = percent.filter(|_| present).map(|percent| Battery {
            percent: percent.round().clamp(0.0, 100.0) as u8,
            charging: matches!(state, 1 | 4 | 5),
        });
        if battery != shown {
            shown = battery;
            _ = events.send(Event::Battery(battery));
        }
        if changes.next().await.is_none() {
            return Ok(());
        }
    }
}

/// The kernel reports changes of the mount table through a file, so this needs no other service and no polling.
async fn mounts(events: &channel::Sender<Event>) -> std::io::Result<()> {
    let read = || -> std::io::Result<Vec<PathBuf>> {
        Ok(removable(&std::fs::read_to_string("/proc/self/mountinfo")?))
    };
    let table = std::fs::File::open("/proc/self/mountinfo")?;
    // SAFETY: The file stays open and the same for as long as the `AsyncFd` owns it.
    let table = unsafe { AsyncFd::register_with_interest(table, Interest::PRIORITY) }?;
    let mut known = read()?;
    loop {
        table.ready(Interest::PRIORITY).await?.clear_ready();
        let now = read()?;
        for path in now.iter().filter(|path| !known.contains(path)) {
            _ = events.send(Event::Mounted(path.clone()));
        }
        for path in known.iter().filter(|path| !now.contains(path)) {
            _ = events.send(Event::Unmounted(path.clone()));
        }
        known = now;
    }
}

/// The mount points of memory cards and sticks.
fn removable(mountinfo: &str) -> Vec<PathBuf> {
    mountinfo
        .lines()
        .filter_map(|line| line.split(' ').nth(4))
        .filter(|path| path.starts_with("/run/media/") || path.starts_with("/media/"))
        .map(|path| PathBuf::from(path.replace("\\040", " ")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_alone_is_not_worth_reading() {
        let names = |names: &[&str]| {
            names
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>()
        };
        assert!(!worth_reading(PLAYER, names(&["Position"]).iter()));
        assert!(!worth_reading(
            "org.mpris.MediaPlayer2.TrackList",
            names(&["Tracks"]).iter()
        ));
        assert!(worth_reading(ROOT, names(&["CanRaise"]).iter()));
        assert!(worth_reading(LIKE, names(&["Liked"]).iter()));
        assert!(worth_reading(
            PLAYER,
            names(&["Position", "Metadata"]).iter()
        ));
    }

    #[test]
    fn a_like_belongs_to_one_track() {
        let track = |name: &str| OwnedObjectPath::try_from(name).unwrap();
        let (a, b) = (track("/track/a"), track("/track/b"));
        let about = |state: &str, on: Option<&OwnedObjectPath>| {
            let value = Variant::from((a.clone(), state.to_owned()));
            liked(&value.try_to_owned().unwrap(), on)
        };
        assert_eq!(about("yes", Some(&a)), Some(Liked::Yes));
        assert_eq!(about("no", Some(&a)), Some(Liked::No));
        assert_eq!(about("unknown", Some(&a)), Some(Liked::Unknown));
        assert_eq!(about("yes", Some(&b)), Some(Liked::Unknown));
        assert_eq!(about("yes", None), Some(Liked::Unknown));
        assert_eq!(about("unsupported", Some(&a)), None);
        let text = Variant::from("yes").try_to_owned().unwrap();
        assert_eq!(liked(&text, Some(&a)), None);
    }

    #[test]
    fn addresses_become_paths() {
        let path = file_path("file:///tmp/Album%20Art/a%C3%A9.png").unwrap();
        assert_eq!(path, PathBuf::from("/tmp/Album Art/aé.png"));
        assert_eq!(file_path("file:///a%zz"), Some(PathBuf::from("/a%zz")));
        assert_eq!(file_path("https://example.org/a.png"), None);
    }

    #[test]
    fn removable_media_are_found_in_the_mount_table() {
        let table = "36 35 98:0 / / rw shared:1 - ext4 /dev/root rw\n\
                     90 36 179:1 / /run/media/sam/SD\\040CARD rw,nosuid shared:5 - exfat /dev/mmcblk1p1 rw\n";
        assert_eq!(removable(table), [PathBuf::from("/run/media/sam/SD CARD")]);
    }
}
