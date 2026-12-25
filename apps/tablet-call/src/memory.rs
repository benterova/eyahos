// SPDX-License-Identifier: GPL-3.0-only

//! Remembers which applications were muted with the pill, so that their microphone stays off when they record again.
//!
//! An application that reconnects during a call looks like one that begins a new call. In doubt it stays muted.

use std::time::{Duration, Instant};

/// How long a mute is remembered after the stream is gone and the window of the call is closed.
pub const KEEP: Duration = Duration::from_secs(10 * 60);

/// As it is stored: application, window, and seconds since 1970 when the call ended.
pub type Saved = (String, Option<String>, Option<u64>);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    app: String,
    /// The window that the call had when it was muted.
    window: Option<String>,
    /// Nothing while the call is running.
    ended: Option<Instant>,
}

#[derive(Debug, Default)]
pub struct Memory {
    entries: Vec<Entry>,
    /// Has to be saved.
    changed: bool,
}

impl Memory {
    /// `clock` is the time in seconds since 1970 that belongs to `now`.
    pub fn load(saved: Vec<Saved>, now: Instant, clock: u64) -> Self {
        let entries = saved
            .into_iter()
            .map(|(app, window, ended)| {
                // If the applet was stopped during the call, nobody knows when that ended.
                let age = ended.map_or(0, |ended| clock.saturating_sub(ended));
                let ended = now.checked_sub(Duration::from_secs(age)).unwrap_or(now);
                Entry {
                    app,
                    window,
                    ended: Some(ended),
                }
            })
            .collect();
        Self {
            entries,
            changed: false,
        }
    }

    /// What has to be written, if anything changed since the last time.
    pub fn save(&mut self, now: Instant, clock: u64) -> Option<Vec<Saved>> {
        if !std::mem::take(&mut self.changed) {
            return None;
        }
        let saved = self.entries.iter().map(|entry| {
            let ended = entry
                .ended
                .map(|ended| clock.saturating_sub(now.duration_since(ended).as_secs()));
            (entry.app.clone(), entry.window.clone(), ended)
        });
        Some(saved.collect())
    }

    /// Muted with the pill.
    pub fn remember(&mut self, app: &str, window: Option<String>) {
        self.entries.retain(|entry| entry.app != app);
        self.entries.push(Entry {
            app: app.to_owned(),
            window,
            ended: None,
        });
        self.changed = true;
    }

    /// Unmuted by the user.
    pub fn forget(&mut self, app: &str) {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.app != app);
        self.changed |= self.entries.len() != before;
    }

    /// The call is over, or only interrupted.
    pub fn ended(&mut self, app: &str, now: Instant) {
        for entry in self.entries.iter_mut().filter(|entry| entry.app == app) {
            entry.ended = Some(now);
            self.changed = true;
        }
    }

    /// An application begins to record. Returns whether it has to be muted.
    ///
    /// `open` are all open windows. If there are none, the list has not arrived yet.
    pub fn begins(
        &mut self,
        app: &str,
        window: Option<&str>,
        open: &[String],
        now: Instant,
    ) -> bool {
        let is_open = |window: &Option<String>| {
            window
                .as_ref()
                .is_some_and(|window| open.is_empty() || open.contains(window))
        };
        let before = self.entries.len();
        self.entries.retain(|entry| {
            is_open(&entry.window)
                || entry
                    .ended
                    .is_none_or(|ended| now.duration_since(ended) < KEEP)
        });
        self.changed |= self.entries.len() != before;

        let Some(index) = self.entries.iter().position(|entry| {
            entry.app == app || (window.is_some() && entry.window.as_deref() == window)
        }) else {
            return false;
        };
        let entry = self.entries.remove(index);
        let window = if is_open(&entry.window) {
            entry.window
        } else {
            window.map(ToOwned::to_owned)
        };
        self.remember(app, window);
        true
    }
}
