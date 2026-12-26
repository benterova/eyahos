// SPDX-License-Identifier: GPL-3.0-only

//! Talks to the media players on the session bus.
//!
//! The players are followed also while the shade is closed, so that it opens with the right card. That is nothing but
//! signals: it costs a moment when a player starts, stops or goes to another track, and nothing in between.

use crate::media::{Media, Properties, Seek};
use crate::player::process_names;
use cosmic::iced::futures::channel::mpsc;
use cosmic::iced::futures::stream::FuturesUnordered;
use cosmic::iced::futures::{FutureExt, SinkExt, StreamExt, future, future::BoxFuture};
use cosmic::iced::{Subscription, stream};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use zbus::fdo::DBusProxy;
use zbus::message::Type;
use zbus::names::BusName;
use zbus::{Connection, DynamicType, MatchRule, MessageStream, OwnedObjectPath};

const PREFIX: &str = "org.mpris.MediaPlayer2.";
/// Repeats what the other players say.
const PROXY: &str = "org.mpris.MediaPlayer2.playerctld";
const PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
/// Has the property `Liked`, a track and `yes`, `no`, `unknown` or `unsupported`, and the method `SetLiked`. MPRIS has
/// nothing like it, so this is our own, and our Spotifast offers it.
const LIKE: &str = "io.github.cosmic_ext.MediaLike1";
/// Players are other programs, and some of them hang.
const ANSWER: Duration = Duration::from_secs(2);
/// When a player is asked whether it did what it was told. Longer than the time for which taps count more than answers.
const CHECK: Duration = Duration::from_millis(1200);

#[derive(Debug, Clone)]
pub enum Event {
    /// Ask a player for its state by sending its name here.
    Ready(UnboundedSender<String>),
    /// All that a player says. The first part has only what does not change.
    State(Box<Media>, Arc<Properties>),
    Changed(String, Arc<Properties>),
    Moved(String, i64),
    Gone(String),
    /// The bus is gone, and all players with it.
    Lost,
}

pub fn subscription() -> Subscription<Event> {
    Subscription::run(|| {
        stream::channel(16, |mut output: mpsc::Sender<Event>| async move {
            if let Err(err) = follow(&mut output).await {
                tracing::warn!("cannot follow the media players: {err}");
            }
            _ = output.send(Event::Lost).await;
            future::pending().await
        })
    })
}

struct Player {
    name: String,
    owner: String,
    process: Option<Vec<String>>,
    asked: bool,
    /// Something happened after it was asked, so the answer may be old.
    again: bool,
}

type Answer = (String, Option<(Media, Properties)>);
type Answers = FuturesUnordered<BoxFuture<'static, Answer>>;

impl Player {
    fn ask(&mut self, bus: &Connection, answers: &Answers) {
        if self.asked {
            self.again = true;
            return;
        }
        (self.asked, self.again) = (true, false);
        let bus = bus.clone();
        let (name, owner, process) = (self.name.clone(), self.owner.clone(), self.process.clone());
        let answer = async move {
            let answer = tokio::time::timeout(ANSWER, read(&bus, &name, &owner, process)).await;
            (owner, answer.ok().flatten())
        };
        answers.push(answer.boxed());
    }
}

async fn follow(output: &mut mpsc::Sender<Event>) -> zbus::Result<()> {
    let bus = Connection::session().await?;
    let dbus = DBusProxy::new(&bus).await?;
    let rule = |interface: &'static str, member: &'static str| {
        MatchRule::builder()
            .msg_type(Type::Signal)
            .path(PATH)
            .interface(interface)
            .member(member)
            .build()
    };
    let changed = rule("org.freedesktop.DBus.Properties", "PropertiesChanged")?;
    let mut changes = MessageStream::for_match_rule(changed, &bus, None).await?;
    let mut seeks = MessageStream::for_match_rule(rule(PLAYER, "Seeked")?, &bus, None).await?;
    // Only the names of players, not every program that comes and goes.
    let owners = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.DBus")
        .interface("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .arg0ns(ROOT)
        .build()?;
    let mut owners = MessageStream::for_match_rule(owners, &bus, None).await?;

    let (sender, mut questions): (_, UnboundedReceiver<String>) = unbounded_channel();
    _ = output.send(Event::Ready(sender)).await;
    let mut answers = Answers::new();
    let mut players: Vec<Player> = Vec::new();
    for name in dbus.list_names().await? {
        if is_player(&name)
            && let Ok(owner) = dbus.get_name_owner(name.as_ref()).await
        {
            appeared(&mut players, &name, &owner, &bus, &answers);
        }
    }

    loop {
        tokio::select! {
            message = owners.next() => {
                let Some(message) = message else { return Ok(()) };
                let Ok(message) = message else { continue };
                let body = message.body();
                let Ok((name, _, owner)) = body.deserialize::<(&str, &str, &str)>() else { continue };
                if !is_player(name) {
                    continue;
                }
                if let Some(at) = players.iter().position(|player| player.name == name) {
                    players.remove(at);
                    _ = output.send(Event::Gone(name.to_owned())).await;
                }
                if !owner.is_empty() {
                    appeared(&mut players, name, owner, &bus, &answers);
                }
            }
            message = changes.next() => {
                let Some(message) = message else { return Ok(()) };
                let Ok(message) = message else { continue };
                let header = message.header();
                let Some(sender) = header.sender().map(|name| name.as_str()) else { continue };
                let Some(player) = players.iter_mut().find(|player| player.owner == sender) else { continue };
                type Body = (String, Properties, Vec<String>);
                let Ok((interface, mut changed, missing)) = message.body().deserialize::<Body>() else { continue };
                if interface == LIKE {
                    changed.retain(|name, _| name == "Liked");
                } else if interface != PLAYER {
                    continue;
                }
                // The position must not be sent, and a player that does it all the time must not keep the shade awake.
                changed.remove("Position");
                if !missing.iter().all(|name| name == "Position") || player.asked {
                    player.ask(&bus, &answers);
                }
                if !changed.is_empty() {
                    _ = output.send(Event::Changed(sender.to_owned(), Arc::new(changed))).await;
                }
            }
            message = seeks.next() => {
                let Some(message) = message else { return Ok(()) };
                let Ok(message) = message else { continue };
                let header = message.header();
                if let (Some(sender), Ok(position)) = (header.sender(), message.body().deserialize::<i64>()) {
                    _ = output.send(Event::Moved(sender.to_string(), position)).await;
                }
            }
            Some((owner, answer)) = answers.next(), if !answers.is_empty() => {
                let Some(player) = players.iter_mut().find(|player| player.owner == owner) else { continue };
                player.asked = false;
                if player.again {
                    player.ask(&bus, &answers);
                }
                if let Some((media, properties)) = answer {
                    player.process = Some(media.process.clone());
                    _ = output.send(Event::State(Box::new(media), Arc::new(properties))).await;
                }
            }
            Some(name) = questions.recv() => {
                if let Some(player) = players.iter_mut().find(|player| player.name == name) {
                    player.ask(&bus, &answers);
                }
            }
        }
    }
}

fn is_player(name: &str) -> bool {
    name.starts_with(PREFIX) && name != PROXY
}

fn appeared(
    players: &mut Vec<Player>,
    name: &str,
    owner: &str,
    bus: &Connection,
    answers: &Answers,
) {
    // Some programs have two names for the same player.
    if players.iter().any(|player| player.owner == owner) {
        return;
    }
    let mut player = Player {
        name: name.to_owned(),
        owner: owner.to_owned(),
        process: None,
        asked: false,
        again: false,
    };
    player.ask(bus, answers);
    players.push(player);
}

async fn read(
    bus: &Connection,
    name: &str,
    owner: &str,
    process: Option<Vec<String>>,
) -> Option<(Media, Properties)> {
    let all = |interface: &'static str| async move {
        let properties = Some("org.freedesktop.DBus.Properties");
        let reply = bus
            .call_method(Some(owner), PATH, properties, "GetAll", &interface)
            .await
            .inspect_err(|err| tracing::debug!("{name}: {err}"))
            .ok()?;
        reply.body().deserialize::<Properties>().ok()
    };
    let process = match process {
        Some(process) => process,
        None => {
            let dbus = DBusProxy::new(bus).await.ok()?;
            let owner = BusName::try_from(owner.to_owned()).ok()?;
            let pid = dbus.get_connection_unix_process_id(owner).await;
            pid.map(process_names).unwrap_or_default()
        }
    };
    // What plays comes last, so that it is as new as possible.
    let root = all(ROOT).await.unwrap_or_default();
    // Nearly every player says at once that it does not know this. One that says nothing is not lost for it.
    let like = tokio::time::timeout(ANSWER / 4, all(LIKE)).await;
    let mut player = all(PLAYER).await?;
    if let Some(liked) = like.ok().flatten().and_then(|mut like| like.remove("Liked")) {
        player.insert("Liked".into(), liked);
    }
    let text = |key: &str| {
        root.get(key)
            .and_then(|value| value.downcast_ref::<&str>().ok())
            .unwrap_or_default()
            .to_owned()
    };
    let media = Media {
        player: name.to_owned(),
        owner: owner.to_owned(),
        names: [text("DesktopEntry"), text("Identity")],
        process,
        can_raise: root
            .get("CanRaise")
            .is_some_and(|value| value.downcast_ref().unwrap_or(false)),
        ..Media::default()
    };
    Some((media, player))
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    PlayPause,
    Next,
    Previous,
    Seek(Seek),
    /// Like this track or not. A state and not a change, so that nothing goes wrong if the track changes meanwhile.
    Like(OwnedObjectPath, bool),
    /// Show the window of the player.
    Raise,
}

/// Tells a player what to do, and has it asked soon after whether it did.
pub async fn control(
    bus: Connection,
    player: String,
    command: Command,
    questions: Option<UnboundedSender<String>>,
) {
    let owner = player.as_str();
    let result = match &command {
        Command::PlayPause => call(&bus, owner, PLAYER, "PlayPause", &()).await,
        Command::Next => call(&bus, owner, PLAYER, "Next", &()).await,
        Command::Previous => call(&bus, owner, PLAYER, "Previous", &()).await,
        Command::Seek(Seek::To(track, position)) => {
            call(&bus, owner, PLAYER, "SetPosition", &(track, position)).await
        }
        Command::Seek(Seek::By(distance)) => call(&bus, owner, PLAYER, "Seek", distance).await,
        Command::Like(track, like) => call(&bus, owner, LIKE, "SetLiked", &(track, like)).await,
        Command::Raise => call(&bus, owner, ROOT, "Raise", &()).await,
    };
    if let Err(err) = result {
        tracing::warn!("{player} {command:?}: {err}");
    }
    if let Some(questions) = questions {
        tokio::time::sleep(CHECK).await;
        _ = questions.send(player);
    }
}

async fn call<B: zbus::export::serde::Serialize + DynamicType>(
    bus: &Connection,
    player: &str,
    interface: &str,
    method: &str,
    arguments: &B,
) -> Result<(), String> {
    let call = bus.call_method(Some(player), PATH, Some(interface), method, arguments);
    match tokio::time::timeout(ANSWER, call).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(err)) => Err(err.to_string()),
        Err(_) => Err("no answer".into()),
    }
}
