// SPDX-License-Identifier: GPL-3.0-only

//! What media players say about themselves, and which one the shade shows. The parts here that decide something do not
//! talk to anything, `mpris.rs` does that.

use crate::cover::file_path;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use zbus::{OwnedObjectPath, OwnedVariant};

/// For this long after a tap an answer that a player gave to a question may be older than the tap.
const ECHO: Duration = Duration::from_millis(1000);
/// Longer texts than this are not shown completely anyway.
const MAX_TEXT: usize = 300;

pub type Properties = HashMap<String, OwnedVariant>;

/// The position in a track, in microseconds. Players do not report it while it moves, so it is calculated.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clock {
    base: i64,
    /// When `base` was right. `None` while the clock stands.
    since: Option<Instant>,
    rate: f64,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            base: 0,
            since: None,
            rate: 1.0,
        }
    }
}

impl Clock {
    pub fn position(&self, now: Instant) -> i64 {
        let moved = self.since.map_or(0.0, |since| {
            now.saturating_duration_since(since).as_secs_f64() * self.rate * 1e6
        });
        self.base.saturating_add(moved as i64).max(0)
    }

    fn set(&mut self, position: i64, now: Instant) {
        self.base = position.max(0);
        self.since = self.since.map(|_| now);
    }

    fn run(&mut self, running: bool, now: Instant) {
        self.base = self.position(now);
        self.since = running.then_some(now);
    }

    fn set_rate(&mut self, rate: f64, now: Instant) {
        self.set(self.position(now), now);
        // Some players say 0 while they are paused.
        self.rate = if rate.is_finite() && rate > 0.0 {
            rate
        } else {
            1.0
        };
    }
}

/// How a player is told to go to another position.
#[derive(Debug, Clone, PartialEq)]
pub enum Seek {
    To(OwnedObjectPath, i64),
    /// For players that do not name their tracks: the distance from here.
    By(i64),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Media {
    /// Bus name of the player.
    pub player: String,
    /// Its unique name, which is the sender of its signals.
    pub owner: String,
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
    pub stopped: bool,
    pub controls: Controls,
    /// In microseconds, if it is known.
    pub length: Option<i64>,
    pub track: Option<OwnedObjectPath>,
    pub clock: Clock,
    /// When the user last pressed play or pause, and moved the position.
    pub toggled: Option<Instant>,
    pub sought: Option<Instant>,
    /// Grows with every start of a player: the highest number is the one used last.
    pub used: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Controls {
    /// Without this none of the others count.
    locked: bool,
    play: bool,
    pause: bool,
    next: bool,
    previous: bool,
    seek: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A signal: this is new.
    Signal,
    /// An answer to a question, which may have crossed with a tap.
    Answer,
}

fn text(map: &Properties, key: &str) -> Option<String> {
    let text = map.get(key)?.downcast_ref::<&str>().ok()?;
    Some(one_line(text))
}

fn one_line(text: &str) -> String {
    let words: Vec<_> = text
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    words.join(" ").chars().take(MAX_TEXT).collect()
}

/// Numbers have a type of their own in the specification, but not every player keeps to it.
fn number(value: &OwnedVariant) -> Option<i64> {
    value
        .downcast_ref::<i64>()
        .ok()
        .or_else(|| i64::try_from(value.downcast_ref::<u64>().ok()?).ok())
        .or_else(|| value.downcast_ref::<i32>().ok().map(i64::from))
        .or_else(|| value.downcast_ref::<u32>().ok().map(i64::from))
        .or_else(|| value.downcast_ref::<f64>().ok().map(|value| value as i64))
}

fn track(metadata: &Properties) -> Option<OwnedObjectPath> {
    let value = metadata.get("mpris:trackid")?.try_clone().ok()?;
    let path = value.try_into().ok().or_else(|| {
        let name = metadata["mpris:trackid"].downcast_ref::<&str>().ok()?;
        OwnedObjectPath::try_from(name).ok()
    });
    path.filter(|path: &OwnedObjectPath| !path.as_str().ends_with("/NoTrack"))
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

    /// Takes over what the `org.mpris.MediaPlayer2.Player` interface says: all of it, or only what changed.
    pub fn apply(&mut self, properties: &Properties, source: Source, now: Instant) {
        // An answer that is older than a tap must not take the tap back.
        let fresh = |tap: Option<Instant>| {
            source == Source::Signal || tap.is_none_or(|at| now.duration_since(at) >= ECHO)
        };
        if let Some(status) = text(properties, "PlaybackStatus") {
            let playing = status == "Playing";
            if fresh(self.toggled) || playing == self.playing {
                self.playing = playing;
                self.stopped = status == "Stopped";
                self.clock.run(playing, now);
            }
        }
        if let Some(rate) = properties.get("Rate") {
            self.clock
                .set_rate(rate.downcast_ref::<f64>().unwrap_or(1.0), now);
        }
        let metadata = properties.get("Metadata");
        let metadata =
            metadata.and_then(|value| Properties::try_from(value.try_clone().ok()?).ok());
        if let Some(metadata) = metadata {
            self.describe(&metadata, now);
        }
        for (key, control) in [
            ("CanPlay", &mut self.controls.play),
            ("CanPause", &mut self.controls.pause),
            ("CanGoNext", &mut self.controls.next),
            ("CanGoPrevious", &mut self.controls.previous),
            ("CanSeek", &mut self.controls.seek),
        ] {
            if let Some(value) = properties.get(key) {
                *control = value.downcast_ref().unwrap_or(false);
            }
        }
        if let Some(value) = properties.get("CanControl") {
            self.controls.locked = !value.downcast_ref().unwrap_or(true);
        }
        if let Some(position) = properties.get("Position").and_then(number)
            && fresh(self.sought)
        {
            self.clock.set(position, now);
        }
    }

    fn describe(&mut self, metadata: &Properties, now: Instant) {
        let title = text(metadata, "xesam:title").unwrap_or_default();
        let track = track(metadata);
        if title != self.title || track != self.track {
            // Another track starts at its beginning. If this one does not, the player says so when it is asked.
            self.clock.set(0, now);
            self.sought = None;
        }
        self.title = title;
        self.track = track;
        let artists = metadata
            .get("xesam:artist")
            .and_then(|value| Vec::<String>::try_from(value.try_clone().ok()?).ok());
        self.artist = match artists {
            Some(artists) => one_line(&artists.join(", ")),
            None => text(metadata, "xesam:artist").unwrap_or_default(),
        };
        self.art = metadata
            .get("mpris:artUrl")
            .and_then(|url| file_path(url.downcast_ref::<&str>().ok()?));
        self.length = metadata
            .get("mpris:length")
            .and_then(number)
            .filter(|length| *length > 0);
    }

    pub fn moved(&mut self, position: i64, now: Instant) {
        self.clock.set(position, now);
    }

    /// Something plays or can go on. A player without anything to play is like none.
    fn is_shown(&self) -> bool {
        !self.stopped && (self.playing || !self.title.is_empty())
    }

    pub fn can_toggle(&self) -> bool {
        let can = if self.playing {
            self.controls.pause
        } else {
            self.controls.play
        };
        can && !self.controls.locked
    }

    pub fn can_next(&self) -> bool {
        self.controls.next && !self.controls.locked
    }

    pub fn can_previous(&self) -> bool {
        self.controls.previous && !self.controls.locked
    }

    pub fn can_seek(&self) -> bool {
        self.controls.seek && !self.controls.locked && self.length.is_some()
    }

    /// The position and the length in whole seconds, if the length is known.
    pub fn progress(&self, now: Instant) -> Option<(u32, u32)> {
        let length = self.length?;
        let seconds = |time: i64| u32::try_from(time / 1_000_000).unwrap_or(u32::MAX);
        Some((
            seconds(self.clock.position(now).min(length)),
            // A slider needs some way to go.
            seconds(length).max(1),
        ))
    }

    /// Pause or go on, before the player says that it did.
    pub fn toggle(&mut self, now: Instant) {
        self.playing = !self.playing;
        self.clock.run(self.playing, now);
        self.toggled = Some(now);
    }

    /// Moves the position at once. Returns what to tell the player.
    pub fn seek(&mut self, second: u32, now: Instant) -> Seek {
        let end = self.length.unwrap_or(i64::MAX);
        let to = (i64::from(second) * 1_000_000).min(end);
        let from = self.clock.position(now);
        self.clock.set(to, now);
        self.sought = Some(now);
        match &self.track {
            Some(track) => Seek::To(track.clone(), to),
            None => Seek::By(to - from),
        }
    }
}

/// `3:05` or `1:02:03`
pub fn time(seconds: u32) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// All players on the bus, in the order in which they came.
#[derive(Debug, Default)]
pub struct Players {
    all: Vec<Media>,
    /// The player that the user swiped to or used in this shade.
    chosen: Option<String>,
    count: u64,
}

impl Players {
    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    pub fn get(&self, player: &str) -> Option<&Media> {
        self.all.iter().find(|media| media.player == player)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Media> {
        self.all.iter()
    }

    fn change(&mut self, at: usize, change: impl FnOnce(&mut Media)) {
        let media = &mut self.all[at];
        let played = media.playing;
        change(media);
        if media.playing && !played {
            self.count += 1;
            media.used = self.count;
        }
    }

    /// A player answered: with all of its properties. Returns whether it is new.
    pub fn answered(&mut self, about: Media, properties: &Properties, now: Instant) -> bool {
        let known = self
            .all
            .iter()
            .position(|media| media.player == about.player && media.owner == about.owner);
        let at = known.unwrap_or_else(|| {
            self.all.retain(|media| media.player != about.player);
            self.count += 1;
            self.all.push(Media {
                used: self.count,
                ..about
            });
            self.all.len() - 1
        });
        self.change(at, |media| media.apply(properties, Source::Answer, now));
        known.is_none()
    }

    /// Applies a signal. Returns the name of the player.
    pub fn signal(
        &mut self,
        owner: &str,
        now: Instant,
        change: impl FnOnce(&mut Media, Instant),
    ) -> Option<String> {
        let at = self.all.iter().position(|media| media.owner == owner)?;
        self.change(at, |media| change(media, now));
        Some(self.all[at].player.clone())
    }

    pub fn remove(&mut self, player: &str) {
        self.all.retain(|media| media.player != player);
    }

    pub fn clear(&mut self) {
        self.all.clear();
    }

    fn shown(&self) -> impl Iterator<Item = &Media> {
        self.all.iter().filter(|media| media.is_shown())
    }

    /// The player for the card: the chosen one, else one that plays, else the one used last.
    pub fn current(&self) -> Option<&Media> {
        self.shown()
            .find(|media| self.chosen.as_ref() == Some(&media.player))
            .or_else(|| self.shown().max_by_key(|media| (media.playing, media.used)))
    }

    /// Changes the player on the card because of a tap. It stays on the card then, also if another one plays.
    pub fn use_current<T>(&mut self, tap: impl FnOnce(&mut Media) -> T) -> Option<T> {
        let player = self.current()?.player.clone();
        let at = self.all.iter().position(|media| media.player == player)?;
        self.chosen = Some(player);
        let mut result = None;
        self.change(at, |media| result = Some(tap(media)));
        result
    }

    /// Which of how many players is on the card.
    pub fn place(&self) -> (usize, usize) {
        let current = self.current().map(|media| &media.player);
        let at = self
            .shown()
            .position(|media| Some(&media.player) == current);
        (at.unwrap_or(0), self.shown().count())
    }

    /// Shows the next player or the one before, and starts again at the end.
    pub fn turn(&mut self, forward: bool) {
        let (at, count) = self.place();
        if count > 1 {
            let next = (at + if forward { 1 } else { count - 1 }) % count;
            let player = self.shown().nth(next).map(|media| media.player.clone());
            self.chosen = player;
        }
    }

    pub fn forget_choice(&mut self) {
        self.chosen = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::{ObjectPath, Variant};

    const SECOND: i64 = 1_000_000;

    fn value<'a>(value: impl Into<Variant<'a>>) -> OwnedVariant {
        value.into().try_to_owned().unwrap()
    }

    fn properties<const N: usize>(list: [(&str, OwnedVariant); N]) -> Properties {
        list.into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect()
    }

    fn song(title: &str, seconds: i64) -> OwnedVariant {
        value(HashMap::from([
            ("xesam:title", Variant::from(title)),
            ("mpris:length", Variant::from(seconds * SECOND)),
        ]))
    }

    fn status(status: &str) -> Properties {
        properties([("PlaybackStatus", value(status))])
    }

    fn add(players: &mut Players, name: &str, title: &str, playing: bool, now: Instant) {
        let about = Media {
            player: name.into(),
            owner: format!(":{name}"),
            ..Media::default()
        };
        let state = properties([
            (
                "PlaybackStatus",
                value(if playing { "Playing" } else { "Paused" }),
            ),
            ("Metadata", song(title, 100)),
        ]);
        assert!(players.answered(about, &state, now));
    }

    fn shown(players: &Players) -> Option<&str> {
        players.current().map(|media| media.title.as_str())
    }

    #[test]
    fn the_player_that_plays_or_the_one_used_last() {
        let now = Instant::now();
        let mut players = Players::default();
        assert_eq!(shown(&players), None);
        add(&mut players, "a", "A", true, now);
        add(&mut players, "b", "B", false, now);
        assert_eq!(shown(&players), Some("A"));
        let set = |players: &mut Players, owner: &str, to: &str| {
            players
                .signal(owner, now, |media, now| {
                    media.apply(&status(to), Source::Signal, now);
                })
                .is_some()
        };
        assert!(set(&mut players, ":b", "Playing"));
        assert_eq!(shown(&players), Some("B"), "both play, B started last");
        assert!(set(&mut players, ":b", "Paused"));
        assert_eq!(shown(&players), Some("A"));
        assert!(set(&mut players, ":a", "Paused"));
        assert_eq!(shown(&players), Some("B"), "nothing plays, B started last");
        assert!(set(&mut players, ":b", "Stopped"));
        assert_eq!(shown(&players), Some("A"), "a stopped player is like none");
        assert!(!set(&mut players, ":c", "Playing"));
        players.remove("a");
        assert_eq!((shown(&players), players.place()), (None, (0, 0)));
    }

    #[test]
    fn players_without_a_title() {
        let now = Instant::now();
        let mut players = Players::default();
        add(&mut players, "a", "", false, now);
        assert_eq!(shown(&players), None);
        players.use_current(|media| media.toggle(now));
        assert_eq!(shown(&players), None);
        players.signal(":a", now, |media, now| {
            media.apply(&status("Playing"), Source::Signal, now);
        });
        assert_eq!(shown(&players), Some(""), "it plays, so it can be paused");
    }

    #[test]
    fn swipes_go_round_and_taps_stay() {
        let now = Instant::now();
        let mut players = Players::default();
        for (name, playing) in [("a", false), ("b", true), ("c", false)] {
            add(&mut players, name, name, playing, now);
        }
        assert_eq!((shown(&players), players.place()), (Some("b"), (1, 3)));
        for expected in ["c", "a", "b", "c"] {
            players.turn(true);
            assert_eq!(shown(&players), Some(expected));
        }
        players.turn(false);
        players.turn(false);
        assert_eq!(shown(&players), Some("a"));
        players.forget_choice();
        assert_eq!(shown(&players), Some("b"));
        // Pausing one while another plays must not change the card under the finger.
        players.signal(":c", now, |media, now| {
            media.apply(&status("Playing"), Source::Signal, now);
        });
        players.use_current(|media| media.toggle(now));
        assert_eq!(shown(&players), Some("c"));
        assert!(!players.current().unwrap().playing);
        players.forget_choice();
        assert_eq!(shown(&players), Some("b"));
        let mut one = Players::default();
        add(&mut one, "a", "A", false, now);
        one.turn(true);
        assert_eq!(shown(&one), Some("A"));
    }

    #[test]
    fn the_position_is_calculated() {
        let start = Instant::now();
        let at = |seconds: f64| start + Duration::from_secs_f64(seconds);
        let mut media = Media::default();
        let state = properties([
            ("PlaybackStatus", value("Playing")),
            ("Metadata", song("Song", 60)),
            ("Position", value(10 * SECOND)),
        ]);
        media.apply(&state, Source::Answer, at(0.0));
        let second = |media: &Media, now: f64| media.progress(at(now)).unwrap().0;
        assert_eq!((second(&media, 0.0), second(&media, 5.5)), (10, 15));
        assert_eq!(second(&media, 500.0), 60, "never beyond the end");
        media.apply(&status("Paused"), Source::Signal, at(6.0));
        assert_eq!(second(&media, 30.0), 16);
        media.apply(&status("Playing"), Source::Signal, at(30.0));
        // The same state again does not count twice.
        media.apply(&status("Playing"), Source::Signal, at(32.0));
        assert_eq!(second(&media, 34.0), 20);
        let double = properties([("Rate", value(2.0))]);
        media.apply(&double, Source::Signal, at(34.0));
        assert_eq!(second(&media, 36.0), 24);
        media.moved(5 * SECOND, at(36.0));
        assert_eq!(second(&media, 37.0), 7);
        let next = properties([("Metadata", song("Next", 30))]);
        media.apply(&next, Source::Signal, at(40.0));
        assert_eq!(media.progress(at(40.0)), Some((0, 30)));
        let live = properties([("Metadata", song("Radio", 0))]);
        media.apply(&live, Source::Signal, at(41.0));
        assert_eq!(media.progress(at(42.0)), None);
    }

    #[test]
    fn a_tap_counts_until_the_player_says_something_new() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut media = Media::default();
        media.apply(&status("Playing"), Source::Answer, at(0));
        media.toggle(at(5000));
        assert!(!media.playing);
        media.apply(&status("Playing"), Source::Answer, at(5100));
        assert!(!media.playing, "this answer was on its way already");
        media.apply(&status("Playing"), Source::Answer, at(6200));
        assert!(media.playing, "the player did not do it");
        media.toggle(at(8000));
        media.apply(&status("Playing"), Source::Signal, at(8100));
        assert!(media.playing);
    }

    #[test]
    fn seeking() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut media = Media::default();
        let state = |position: i64| {
            properties([
                ("PlaybackStatus", value("Playing")),
                ("Metadata", song("Song", 60)),
                ("CanSeek", value(true)),
                ("Position", value(position * SECOND)),
            ])
        };
        media.apply(&state(10), Source::Answer, at(0));
        assert!(media.can_seek());
        assert_eq!(media.seek(40, at(2000)), Seek::By(28 * SECOND));
        media.apply(&state(12), Source::Answer, at(2100));
        assert_eq!(media.progress(at(3000)).unwrap().0, 41);
        media.apply(&state(13), Source::Answer, at(3200));
        assert_eq!(media.progress(at(3200)).unwrap().0, 13);

        let path = "/org/example/track/7";
        for id in [
            Variant::from(ObjectPath::try_from(path).unwrap()),
            // Spotify writes it as a text.
            Variant::from(path),
        ] {
            let named = value(HashMap::from([
                ("mpris:trackid", id),
                ("mpris:length", Variant::from(60 * SECOND as u64)),
            ]));
            let named = properties([("Metadata", named)]);
            media.apply(&named, Source::Signal, at(4000));
            let Seek::To(track, position) = media.seek(99, at(4000)) else {
                panic!("the track has a name");
            };
            assert_eq!((track.as_str(), position), (path, 60 * SECOND));
        }
        let none = value(HashMap::from([(
            "mpris:trackid",
            Variant::from(
                ObjectPath::try_from("/org/mpris/MediaPlayer2/TrackList/NoTrack").unwrap(),
            ),
        )]));
        media.apply(&properties([("Metadata", none)]), Source::Signal, at(5000));
        assert!(!media.can_seek(), "the length is gone");
        assert!(matches!(media.seek(1, at(5000)), Seek::By(_)));
    }

    #[test]
    fn only_what_the_player_can_do() {
        let now = Instant::now();
        let mut media = Media::default();
        assert!(!media.can_toggle() && !media.can_next() && !media.can_previous());
        let state = properties([
            ("PlaybackStatus", value("Playing")),
            ("CanPlay", value(true)),
            ("CanPause", value(false)),
            ("CanGoNext", value(true)),
        ]);
        media.apply(&state, Source::Answer, now);
        assert!(!media.can_toggle() && media.can_next() && !media.can_previous());
        media.apply(&status("Paused"), Source::Signal, now);
        assert!(media.can_toggle() && media.can_next(), "the rest stays");
        let locked = properties([("CanControl", value(false))]);
        media.apply(&locked, Source::Signal, now);
        assert!(!media.can_toggle() && !media.can_next());
    }

    #[test]
    fn texts_and_covers() {
        let metadata = |artist: Variant<'static>, art: &'static str| {
            let map = HashMap::from([
                ("xesam:title", Variant::from(" Two\nlines ")),
                ("xesam:artist", artist),
                ("mpris:artUrl", Variant::from(art)),
            ]);
            properties([("Metadata", value(map))])
        };
        let now = Instant::now();
        let mut media = Media::default();
        let list = Variant::from(vec!["One", "Two"]);
        media.apply(&metadata(list, "file:///a%20b.png"), Source::Signal, now);
        assert_eq!((&*media.title, &*media.artist), ("Two lines", "One, Two"));
        assert_eq!(media.art, Some(PathBuf::from("/a b.png")));
        let art = "https://example.org/a.jpg";
        media.apply(&metadata(Variant::from("One"), art), Source::Signal, now);
        assert_eq!((&*media.artist, &media.art), ("One", &None));
    }

    #[test]
    fn times() {
        assert_eq!([0, 65, 3723].map(time), ["0:00", "1:05", "1:02:03"]);
    }
}
