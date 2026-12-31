//! Pauses the players of media while somebody dictates, and lets them go on afterwards.
//!
//! Only a player whose program plays sound on this tablet is paused. One that plays on a TV or another device has no running
//! stream here. A program that also records is in a call and is left alone. Afterwards exactly the paused ones go on, if nobody
//! has touched them and the sound still comes out where it did: after a headset was disconnected, the loudspeakers must
//! not start to play.
use crate::audio::{self, Output, Stream};
use serde_json::{Value as Json, json};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator, connection::Builder},
    message::Type,
    zvariant::Value,
};

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// A player that does not answer must not keep the others waiting, nor the microphone
const ANSWER: Duration = Duration::from_millis(500);
/// The headset takes this long at most until it plays music again. WirePlumber waits two seconds before it begins.
const RETURN: Duration = Duration::from_secs(8);

#[derive(Default)]
struct State {
    /// Unique names on the bus of the players that were paused here, and whether somebody has touched them since
    players: HashMap<String, bool>,
    output: Output,
    bus: Option<Connection>,
    /// Counts the dictations
    turn: u64,
}

#[derive(Clone)]
pub struct Media {
    state: Arc<Mutex<State>>,
    /// What has to survive a crash
    file: PathBuf,
}

/// The process that owns a player's name. For a sandbox this is its bus proxy, which is in the same control group.
/// The rules are those of `btpause`, src/owner.rs.
#[derive(Clone, Debug, Default)]
struct Process {
    pid: u32,
    group: String,
}

fn group(pid: u32) -> String {
    let text = fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap_or_default();
    text.lines().find_map(|line| line.strip_prefix("0::")).unwrap_or_default().to_string()
}

fn descends(mut pid: u32, from: u32) -> bool {
    for _ in 0..32 {
        if pid == from {
            return true;
        }
        // The name in brackets may contain anything, also brackets
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        match stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().nth(1)?.parse().ok()) {
            Some(parent) if parent > 1 => pid = parent,
            _ => return false,
        }
    }
    false
}

fn owns(player: &Process, stream: &Stream) -> bool {
    if !stream.app.is_empty() {
        // `app-flatpak-<name>-<number>.scope`, where a hyphen in the name is written as `\x2d`
        let unit = player.group.rsplit('/').next().unwrap_or_default();
        let name = unit.strip_prefix("app-flatpak-").and_then(|unit| unit.rsplit_once('-'));
        return name.is_some_and(|(name, _)| name.replace("\\x2d", "-") == stream.app);
    }
    if stream.pid == 0 || player.pid == 0 {
        return false;
    }
    let own_group = player.group.split_once("/app.slice/").is_some_and(|(_, rest)| !rest.is_empty());
    descends(stream.pid, player.pid) || descends(player.pid, stream.pid) || own_group && group(stream.pid) == player.group
}

fn status(bus: &Connection, player: &str) -> Option<String> {
    let reply = bus.call_method(Some(player), PATH, Some(PROPERTIES), "Get", &(PLAYER, "PlaybackStatus")).ok()?;
    let value: zbus::zvariant::OwnedValue = reply.body().deserialize().ok()?;
    String::try_from(value).ok()
}

fn tell(bus: &Connection, player: &str, what: &str) -> bool {
    bus.call_method(Some(player), PATH, Some(PLAYER), what, &()).is_ok()
}

/// The players that say that they play, with their unique names
fn players(bus: &Connection) -> Vec<(String, Process)> {
    let dbus = "org.freedesktop.DBus";
    let ask = |method: &str, name: &str| bus.call_method(Some(dbus), "/org/freedesktop/DBus", Some(dbus), method, &name).ok();
    let names = bus.call_method(Some(dbus), "/org/freedesktop/DBus", Some(dbus), "ListNames", &()).ok();
    let names: Vec<String> = names.and_then(|reply| reply.body().deserialize().ok()).unwrap_or_default();
    let names: Vec<String> = names.into_iter().filter(|name| name.starts_with(PREFIX)).collect();
    let one = |name: String| {
        (status(bus, &name)? == "Playing").then_some(())?;
        let unique: String = ask("GetNameOwner", &name)?.body().deserialize().ok()?;
        let pid = ask("GetConnectionUnixProcessID", &name)?.body().deserialize().ok()?;
        Some((unique, Process { pid, group: group(pid) }))
    };
    let mut found: Vec<(String, Process)> = Vec::new();
    // All at once, so that several that hang cost the time for an answer only once
    thread::scope(|scope| {
        let asked: Vec<_> = names.into_iter().map(|name| scope.spawn(|| one(name))).collect();
        found.extend(asked.into_iter().filter_map(|thread| thread.join().ok().flatten()));
    });
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found.dedup_by(|a, b| a.0 == b.0);
    found
}

impl Media {
    pub fn new(dir: &Path) -> Self {
        Self { state: Arc::default(), file: dir.join("media") }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn save(&self, state: &State) {
        if state.players.is_empty() {
            _ = fs::remove_file(&self.file);
            return;
        }
        let names: Vec<&String> = state.players.iter().filter(|(_, touched)| !**touched).map(|(name, _)| name).collect();
        let text = json!({"players": names, "output": state.output.name, "card": state.output.card}).to_string();
        _ = fs::write(&self.file, text);
    }

    /// Connect, and notice when somebody touches a player
    fn connect(&self, state: &mut State) -> zbus::Result<Connection> {
        if let Some(bus) = &state.bus {
            return Ok(bus.clone());
        }
        let bus = Builder::session()?.method_timeout(ANSWER).build()?;
        let rule = MatchRule::builder().msg_type(Type::Signal).interface(PROPERTIES)?.member("PropertiesChanged")?.path(PATH)?.build();
        let signals = MessageIterator::for_match_rule(rule, &bus, Some(64))?;
        let this = self.clone();
        thread::spawn(move || {
            for signal in signals.map_while(Result::ok) {
                let header = signal.header();
                let body = signal.body();
                let Ok((_, changed, _)) = body.deserialize::<(String, HashMap<String, Value>, Vec<String>)>() else { continue };
                // The change to a pause is the one from here
                let plays = matches!(changed.get("PlaybackStatus"), Some(Value::Str(status)) if status == "Playing");
                let Some(sender) = header.sender() else { continue };
                let mut state = this.state();
                if plays && let Some(touched) = state.players.get_mut(sender.as_str()) {
                    *touched = true;
                    this.save(&state);
                }
            }
        });
        state.bus = Some(bus.clone());
        Ok(bus)
    }

    /// Pause what plays. Returns when it is quiet.
    pub fn pause(&self) {
        let mut state = self.state();
        state.turn += 1;
        let start = Instant::now();
        let bus = match self.connect(&mut state) {
            Ok(bus) => bus,
            Err(err) => return eprintln!("no players can be paused: {err}"),
        };
        let found = players(&bus);
        if found.is_empty() {
            return;
        }
        let (playing, recording) = (audio::playing(), audio::recording());
        let of = |process: &Process, streams: &[Stream]| streams.iter().any(|stream| owns(process, stream));
        let mine: Vec<String> =
            found.into_iter().filter(|(_, p)| of(p, &playing) && !of(p, &recording)).map(|(name, _)| name).collect();
        if mine.is_empty() {
            return;
        }
        if state.players.is_empty() {
            state.output = audio::output();
        }
        state.players.extend(mine.iter().map(|name| (name.clone(), false)));
        // Before the pause, in case that this is the moment of a crash
        self.save(&state);
        thread::scope(|scope| {
            for name in &mine {
                scope.spawn(|| tell(&bus, name, "Pause"));
            }
        });
        eprintln!("{} players paused in {} ms", mine.len(), start.elapsed().as_millis());
    }

    /// The microphone is closed: let them go on. Returns at once.
    pub fn go_on(&self) {
        let turn = self.state().turn;
        let this = self.clone();
        thread::spawn(move || this.play(turn));
    }

    /// A service that crashed has left paused players. The dictation goes on at once if a keyboard is there, and they go on
    /// after it. Otherwise nobody records any more.
    pub fn after_crash(&self) {
        let age = fs::metadata(&self.file).and_then(|meta| meta.modified()).ok().and_then(|time| time.elapsed().ok());
        let Some(age) = age else { return };
        // The file is from the start of the dictation. After a long time nobody expects music any more.
        if age > Duration::from_secs(3600) {
            _ = fs::remove_file(&self.file);
        } else {
            self.take_over();
            let this = self.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_secs(3));
                this.play(0);
            });
        }
    }

    fn take_over(&self) {
        let Some(left) = fs::read_to_string(&self.file).ok().and_then(|text| serde_json::from_str::<Json>(&text).ok()) else { return };
        let mut state = self.state();
        if self.connect(&mut state).is_err() {
            return;
        }
        let names = left["players"].as_array().into_iter().flatten().filter_map(Json::as_str);
        state.players = names.map(|name| (name.to_string(), false)).collect();
        state.output = Output { name: left["output"].as_str().unwrap_or_default().into(), card: left["card"].as_u64(), music: true };
    }

    fn play(&self, turn: u64) {
        let output = self.state().output.clone();
        let start = Instant::now();
        let same = loop {
            {
                let state = self.state();
                if state.turn != turn {
                    // The next dictation has begun, and they stay paused for it
                    return;
                }
                if state.players.is_empty() {
                    break false;
                }
            }
            let now = audio::output();
            let same = now.name == output.name && now.card == output.card;
            if same && now.music || output.card.is_none() || start.elapsed() > RETURN {
                break same && now.music;
            }
            if now.card.is_some_and(|card| Some(card) != output.card) {
                break false;
            }
            thread::sleep(Duration::from_millis(150));
        };
        let mut state = self.state();
        if state.turn != turn {
            return;
        }
        let players = std::mem::take(&mut state.players);
        self.save(&state);
        let Some(bus) = state.bus.take() else { return };
        let mut count = 0;
        for (player, touched) in &players {
            if same && !touched && status(&bus, player).as_deref() == Some("Paused") && tell(&bus, player, "Play") {
                count += 1;
            }
        }
        if !players.is_empty() {
            eprintln!("{count} of {} players go on after {} ms", players.len(), start.elapsed().as_millis());
        }
        drop(state);
        _ = bus.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_program_of_a_player() {
        let apps = "/user.slice/user-1000.slice/user@1000.service/app.slice/";
        let player = Process { pid: 12153, group: format!("{apps}app-flatpak-org.a\\x2db.C-38.scope") };
        let stream = |app: &str, pid| Stream { app: app.into(), pid };
        assert!(owns(&player, &stream("org.a-b.C", 58)));
        assert!(!owns(&player, &stream("org.a-b", 58)));
        let me = std::process::id();
        let mut child = std::process::Command::new("sleep").arg("5").spawn().unwrap();
        let player = |pid| Process { pid, group: String::new() };
        assert!(owns(&player(me), &stream("", child.id())));
        assert!(owns(&player(child.id()), &stream("", me)));
        assert!(!owns(&player(me), &stream("", 0)));
        assert!(!owns(&player(me), &stream("", 1)));
        _ = child.kill();
        _ = child.wait();
    }
}
