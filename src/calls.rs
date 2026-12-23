// SPDX-License-Identifier: GPL-3.0-only

//! When a call begins and ends. No clocks and no system calls in here: the time is passed in.

use crate::config::Config;
use crate::streams::{Kind, Stream};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

/// The session manager restores the mute state of a new stream shortly after it appears.
const SETTLE: Duration = Duration::from_secs(3);
/// How long a choice made here is shown before PipeWire has to have confirmed it.
const CONFIRM: Duration = Duration::from_secs(1);

/// A stream together with the application it belongs to. All streams of one application are one call.
#[derive(Clone, Debug)]
pub struct Active {
    pub app: String,
    pub stream: Stream,
}

#[derive(Clone, Debug)]
struct Member {
    stream: Stream,
    since: Instant,
}

#[derive(Clone, Debug)]
pub struct Call {
    pub app: String,
    pub since: Instant,
    pub on: bool,
    pub sharing: bool,
    /// Has a microphone, so that it can be muted.
    pub microphone: bool,
    pub muted: bool,
    streams: Vec<Member>,
    gone: Option<Instant>,
    /// What was chosen here. New streams of the call follow it.
    wanted: Option<bool>,
    /// Until then `muted` is the choice, not what the streams say.
    unconfirmed: Option<Instant>,
}

impl Call {
    fn microphones(&self) -> impl Iterator<Item = &Stream> {
        self.streams
            .iter()
            .map(|member| &member.stream)
            .filter(|stream| stream.kind == Kind::Microphone)
    }

    /// While there is no stream, the last state stays.
    fn refresh(&mut self) {
        if self.streams.is_empty() {
            return;
        }
        self.sharing = self
            .streams
            .iter()
            .any(|member| member.stream.kind == Kind::Screen);
        let microphones = self.microphones().count();
        self.microphone = microphones > 0;
        if self.unconfirmed.is_none() {
            self.muted = self.microphone && self.microphones().all(|stream| stream.muted);
        }
    }
}

/// Mute or unmute this stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetMute {
    pub stream: u32,
    pub muted: bool,
}

#[derive(Debug, Default)]
pub struct Tracker {
    calls: Vec<Call>,
    /// Applications whose call ended while it was muted here. WirePlumber remembers that and would start the next call
    /// muted, which nobody expects, so that one is unmuted.
    pub left_muted: BTreeSet<String>,
}

impl Tracker {
    pub fn new(left_muted: impl IntoIterator<Item = String>) -> Self {
        Self {
            calls: Vec::new(),
            left_muted: left_muted.into_iter().collect(),
        }
    }

    /// Calls that are on, newest first.
    pub fn on(&self) -> impl Iterator<Item = &Call> {
        self.calls.iter().rev().filter(|call| call.on)
    }

    /// Also those that are too young to be shown.
    pub fn all(&self) -> impl Iterator<Item = &Call> {
        self.calls.iter()
    }

    /// Takes in all streams that record now.
    pub fn update(&mut self, active: Vec<Active>, now: Instant) -> Vec<SetMute> {
        let mut changes = Vec::new();
        let mut before: Vec<Vec<Member>> = self
            .calls
            .iter_mut()
            .map(|call| std::mem::take(&mut call.streams))
            .collect();

        for Active { app, stream } in active {
            let index = match self.calls.iter().position(|call| call.app == app) {
                Some(index) => index,
                None => {
                    // A call that starts muted although it was only muted here is unmuted again.
                    let wanted = self.left_muted.remove(&app).then_some(false);
                    self.calls.push(Call {
                        app,
                        since: now,
                        on: false,
                        sharing: false,
                        microphone: false,
                        muted: false,
                        streams: Vec::new(),
                        gone: None,
                        wanted,
                        unconfirmed: None,
                    });
                    before.push(Vec::new());
                    self.calls.len() - 1
                }
            };
            let call = &mut self.calls[index];
            let known = before[index]
                .iter()
                .find(|member| member.stream.id == stream.id);
            let since = known.map_or(now, |member| member.since);
            if stream.kind == Kind::Microphone
                && let Some(wanted) = call.wanted
                && stream.muted != wanted
            {
                if now.duration_since(since) < SETTLE {
                    changes.push(SetMute {
                        stream: stream.id,
                        muted: wanted,
                    });
                } else if known.is_some_and(|member| member.stream.muted == wanted) {
                    // Somebody else changed it, for example the sound settings.
                    call.wanted = None;
                }
            }
            call.streams.push(Member { stream, since });
        }

        for call in &mut self.calls {
            call.gone = if call.streams.is_empty() {
                call.gone.or(Some(now))
            } else {
                None
            };
            call.refresh();
        }
        // Too short to have been a call.
        self.calls.retain(|call| call.on || call.gone.is_none());
        changes
    }

    /// Starts and ends the calls whose time has come.
    pub fn advance(&mut self, config: &Config, now: Instant) {
        for call in &mut self.calls {
            call.on |= now >= call.since + config.start_after;
            if call.unconfirmed.is_some_and(|until| now >= until) {
                call.unconfirmed = None;
                call.refresh();
            }
        }
        let left_muted = &mut self.left_muted;
        self.calls.retain(|call| {
            let ended = call.gone.is_some_and(|gone| now >= gone + config.end_after);
            if ended && call.muted && call.wanted == Some(true) {
                left_muted.insert(call.app.clone());
            }
            !ended
        });
    }

    /// When `advance` has to be called next, if nothing else happens.
    pub fn deadline(&self, config: &Config) -> Option<Instant> {
        self.calls
            .iter()
            .flat_map(|call| {
                let change = match call.gone {
                    Some(gone) => Some(gone + config.end_after),
                    None if !call.on => Some(call.since + config.start_after),
                    None => None,
                };
                change.into_iter().chain(call.unconfirmed)
            })
            .min()
    }

    pub fn set_muted(&mut self, app: &str, muted: bool, now: Instant) -> Vec<SetMute> {
        let Some(call) = self.calls.iter_mut().find(|call| call.app == app) else {
            return Vec::new();
        };
        call.wanted = Some(muted);
        // Shown at once. If PipeWire does not confirm it, the pill must not claim it.
        call.muted = muted;
        call.unconfirmed = Some(now + CONFIRM);
        call.microphones()
            .map(|stream| SetMute {
                stream: stream.id,
                muted,
            })
            .collect()
    }
}

/// `m:ss`, from an hour on `h:mm:ss`.
pub fn timer(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn stream(app: &str, id: u32, kind: Kind, muted: bool) -> Active {
        Active {
            app: app.into(),
            stream: Stream {
                id,
                kind,
                muted,
                node_name: String::new(),
                app_name: app.into(),
                binary: String::new(),
                portal_app: String::new(),
                pid: None,
            },
        }
    }

    fn mic(app: &str, id: u32) -> Active {
        stream(app, id, Kind::Microphone, false)
    }

    struct Bed {
        tracker: Tracker,
        config: Config,
        start: Instant,
    }

    impl Bed {
        fn new() -> Self {
            Self {
                tracker: Tracker::default(),
                config: Config::default(),
                start: Instant::now(),
            }
        }

        fn update(&mut self, at: u64, active: Vec<Active>) -> Vec<SetMute> {
            let changes = self.tracker.update(active, self.start + ms(at));
            self.tracker.advance(&self.config, self.start + ms(at));
            changes
        }

        fn set_muted(&mut self, at: u64, muted: bool) -> Vec<SetMute> {
            self.tracker.set_muted("a", muted, self.start + ms(at))
        }

        fn muted(&self) -> bool {
            self.tracker.on().next().unwrap().muted
        }

        fn on(&mut self, at: u64) -> Vec<String> {
            self.tracker.advance(&self.config, self.start + ms(at));
            self.tracker.on().map(|call| call.app.clone()).collect()
        }

        fn deadline(&self) -> Option<Duration> {
            self.tracker
                .deadline(&self.config)
                .map(|deadline| deadline - self.start)
        }
    }

    #[test]
    fn starts_after_two_seconds() {
        let mut bed = Bed::new();
        assert_eq!(bed.deadline(), None);
        bed.update(0, vec![mic("a", 1)]);
        assert_eq!(bed.deadline(), Some(ms(2000)));
        assert!(bed.on(1999).is_empty());
        assert_eq!(bed.on(2000), ["a"]);
        assert_eq!(bed.deadline(), None);
    }

    #[test]
    fn short_recording_is_not_a_call() {
        let mut bed = Bed::new();
        bed.update(0, vec![mic("a", 1)]);
        bed.update(1500, vec![]);
        assert_eq!(bed.deadline(), None);
        bed.update(1800, vec![mic("a", 2)]);
        assert!(bed.on(3000).is_empty());
        assert_eq!(bed.on(3800), ["a"]);
    }

    #[test]
    fn ends_four_seconds_after_the_stream() {
        let mut bed = Bed::new();
        bed.update(0, vec![mic("a", 1)]);
        bed.on(2000);
        bed.update(10_000, vec![]);
        assert_eq!(bed.deadline(), Some(ms(14_000)));
        assert_eq!(bed.on(13_999), ["a"]);
        assert!(bed.on(14_000).is_empty());
        assert_eq!(bed.deadline(), None);
    }

    #[test]
    fn restarted_stream_continues_the_call() {
        let mut bed = Bed::new();
        bed.update(0, vec![mic("a", 1)]);
        bed.on(2000);
        bed.update(10_000, vec![]);
        // Other changes meanwhile do not prolong it.
        bed.update(12_000, vec![]);
        assert_eq!(bed.deadline(), Some(ms(14_000)));
        bed.update(13_000, vec![mic("a", 2)]);
        assert_eq!(bed.on(60_000), ["a"]);
        assert_eq!(bed.tracker.on().next().unwrap().since, bed.start);
    }

    #[test]
    fn newest_call_comes_first() {
        let mut bed = Bed::new();
        bed.update(0, vec![mic("a", 1)]);
        bed.update(5000, vec![mic("a", 1), mic("b", 2)]);
        assert_eq!(bed.on(6000), ["a"]);
        assert_eq!(bed.on(7000), ["b", "a"]);
    }

    #[test]
    fn microphone_and_screen_of_an_application_are_one_call() {
        let mut bed = Bed::new();
        bed.update(0, vec![mic("a", 1), stream("a", 2, Kind::Screen, false)]);
        assert_eq!(bed.on(2000), ["a"]);
        let call = bed.tracker.on().next().unwrap();
        assert!(call.sharing && call.microphone && !call.muted);
        bed.update(3000, vec![mic("a", 1)]);
        assert!(!bed.tracker.on().next().unwrap().sharing);
    }

    #[test]
    fn restarted_stream_of_a_muted_call_is_muted() {
        let mut bed = Bed::new();
        bed.update(0, vec![mic("a", 1)]);
        bed.on(2000);
        let muted = |stream| SetMute {
            stream,
            muted: true,
        };
        assert_eq!(bed.set_muted(3000, true), [muted(1)]);
        bed.update(3010, vec![stream("a", 1, Kind::Microphone, true)]);
        bed.update(9000, vec![]);
        assert!(bed.muted());
        assert_eq!(bed.update(10_000, vec![mic("a", 2)]), [muted(2)]);
    }

    #[test]
    fn mute_is_shown_at_once_but_has_to_be_confirmed() {
        let mut bed = Bed::new();
        bed.update(0, vec![mic("a", 1)]);
        bed.on(2000);
        bed.set_muted(3000, true);
        assert!(bed.muted());
        assert_eq!(bed.deadline(), Some(ms(4000)));
        // An older report does not make it flicker.
        bed.update(3005, vec![mic("a", 1)]);
        assert!(bed.muted());
        bed.on(4000);
        assert!(!bed.muted());
    }

    #[test]
    fn mute_changed_elsewhere_is_accepted() {
        let mut bed = Bed::new();
        bed.update(0, vec![mic("a", 1)]);
        bed.on(2000);
        bed.set_muted(3000, true);
        bed.update(5000, vec![stream("a", 1, Kind::Microphone, true)]);
        assert!(bed.update(9000, vec![mic("a", 1)]).is_empty());
        assert!(!bed.muted());
        // Without a choice here, a new stream is left alone.
        assert!(
            bed.update(9500, vec![stream("a", 2, Kind::Microphone, true)])
                .is_empty()
        );
    }

    #[test]
    fn next_call_does_not_start_muted() {
        let mut bed = Bed::new();
        bed.update(0, vec![mic("a", 1)]);
        bed.on(2000);
        bed.set_muted(3000, true);
        bed.update(3010, vec![stream("a", 1, Kind::Microphone, true)]);
        bed.update(5000, vec![]);
        assert!(bed.on(9000).is_empty());
        assert!(bed.tracker.left_muted.contains("a"));
        // The new stream appears, then the session manager mutes it.
        assert!(bed.update(20_000, vec![mic("a", 2)]).is_empty());
        assert_eq!(
            bed.update(20_100, vec![stream("a", 2, Kind::Microphone, true)]),
            [SetMute {
                stream: 2,
                muted: false
            }]
        );
        assert!(bed.tracker.left_muted.is_empty());
    }

    #[test]
    fn timer_text() {
        assert_eq!(timer(ms(0)), "0:00");
        assert_eq!(timer(ms(9_999)), "0:09");
        assert_eq!(timer(ms(61_000)), "1:01");
        assert_eq!(timer(ms(3_599_000)), "59:59");
        assert_eq!(timer(ms(3_600_000)), "1:00:00");
        assert_eq!(timer(ms(36_061_000)), "10:01:01");
    }
}
