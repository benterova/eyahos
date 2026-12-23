// SPDX-License-Identifier: GPL-3.0-only

//! Settings, read with cosmic-config from `io.github.cosmic_ext.TabletCall`, version 1.
//!
//! They are read again whenever a call may start, so no file watch is needed.

use cosmic::cosmic_config::{Config as Store, ConfigGet, ConfigSet};
use std::time::Duration;

pub const APP_ID: &str = "io.github.cosmic_ext.TabletCall";
const VERSION: u64 = 1;

/// Programs that record without this being a call. An entry also covers longer names after a separator:
/// `whisper` covers `whisper-server`, and `cosmic` covers every part of the desktop.
const IGNORED_APPS: &[&str] = &[
    "tablet-dictate",
    "parakeet",
    "whisper",
    "pw-record",
    "pw-cat",
    "arecord",
    "parec",
    "parecord",
    "pacat",
    "pipewire",
    "wireplumber",
    "xdg-desktop-portal",
    "cosmic",
];

/// Starts of the node names of our own microphone filter.
const IGNORED_NODES: &[&str] = &["tablet_"];

#[derive(Clone, Debug)]
pub struct Config {
    /// Key `ignored_apps`: application or program names.
    pub ignored_apps: Vec<String>,
    /// Key `ignored_nodes`: beginnings of PipeWire node names.
    pub ignored_nodes: Vec<String>,
    /// Key `start_after_ms`: how long an application has to record before it counts as a call.
    pub start_after: Duration,
    /// Key `end_after_ms`: how long a call survives without a stream.
    pub end_after: Duration,
}

impl Default for Config {
    fn default() -> Self {
        let owned = |list: &[&str]| list.iter().map(ToString::to_string).collect();
        Self {
            ignored_apps: owned(IGNORED_APPS),
            ignored_nodes: owned(IGNORED_NODES),
            start_after: Duration::from_secs(2),
            end_after: Duration::from_secs(4),
        }
    }
}

impl Config {
    pub fn load() -> Self {
        let mut config = Self::default();
        let Ok(store) = Store::new(APP_ID, VERSION) else {
            return config;
        };
        if let Ok(list) = store.get("ignored_apps") {
            config.ignored_apps = list;
        }
        if let Ok(list) = store.get("ignored_nodes") {
            config.ignored_nodes = list;
        }
        if let Ok(ms) = store.get("start_after_ms") {
            config.start_after = Duration::from_millis(ms);
        }
        if let Ok(ms) = store.get("end_after_ms") {
            config.end_after = Duration::from_millis(ms);
        }
        config
    }
}

const MUTED_APPS: &str = "muted_apps";

/// Applications whose last call ended while it was muted here. See `calls::Tracker`.
pub fn load_muted() -> Vec<String> {
    Store::new_state(APP_ID, VERSION)
        .and_then(|state| state.get(MUTED_APPS))
        .unwrap_or_default()
}

pub fn save_muted(apps: &[String]) {
    let saved =
        Store::new_state(APP_ID, VERSION).and_then(|state| state.set(MUTED_APPS, apps.to_vec()));
    if let Err(err) = saved {
        tracing::warn!("cannot save the muted applications: {err}");
    }
}
