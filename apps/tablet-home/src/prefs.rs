// SPDX-License-Identifier: GPL-3.0-only

//! What the owner chose for single applications. The only place for such settings, one file:
//! `~/.config/cosmic/io.github.cosmic_ext.AppSettings/v1/apps`.
//!
//! To add an option, add a field here. Files from before stay readable, because every field has a default. The
//! notifications daemon reads `quiet` and `names` from the same file.

use cosmic_config::{Config, ConfigGet, ConfigSet};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const APP_ID: &str = "io.github.cosmic_ext.AppSettings";
const KEY: &str = "apps";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppPrefs {
    /// From 0 to 1 as the ear hears it, like the sliders of the desktop. `None` was never changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<f32>,
    pub muted: bool,
    /// Its notifications do not pop up. They stay in the list.
    pub quiet: bool,
    /// What the application calls itself in notifications.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
    /// Under which names `WirePlumber` remembers the volume of its streams. Several applications may share one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub streams: Vec<String>,
}

impl AppPrefs {
    pub fn has_sound(&self) -> bool {
        self.volume.is_some() || self.muted
    }

    fn is_default(&self) -> bool {
        !self.has_sound() && !self.quiet
    }
}

/// The settings of all applications, by desktop file id.
#[derive(Default)]
pub struct Prefs {
    handler: Option<Config>,
    pub apps: BTreeMap<String, AppPrefs>,
}

impl Prefs {
    pub fn load() -> Self {
        let handler = Config::new(APP_ID, 1)
            .inspect_err(|err| tracing::error!("cannot open the settings of applications: {err}"))
            .ok();
        Self::from(handler)
    }

    fn from(handler: Option<Config>) -> Self {
        let apps = handler.as_ref().map(|handler| handler.get(KEY));
        let apps = match apps {
            Some(Ok(apps)) => apps,
            Some(Err(cosmic_config::Error::NotFound | cosmic_config::Error::NoConfigDirectory)) => {
                BTreeMap::new()
            }
            Some(Err(err)) => {
                tracing::debug!("no settings of applications: {err}");
                BTreeMap::new()
            }
            None => BTreeMap::new(),
        };
        Self { handler, apps }
    }

    pub fn get(&self, id: &str) -> AppPrefs {
        self.apps.get(id).cloned().unwrap_or_default()
    }

    pub fn change(&mut self, id: &str, change: impl FnOnce(&mut AppPrefs)) {
        change(self.apps.entry(id.to_owned()).or_default());
    }

    pub fn save(&mut self) {
        self.apps.retain(|_, prefs| !prefs.is_default());
        if let Some(handler) = &self.handler
            && let Err(err) = handler.set(KEY, &self.apps)
        {
            tracing::error!("cannot save the settings of applications: {err}");
        }
    }

    pub fn any_sound(&self) -> bool {
        self.apps.values().any(AppPrefs::has_sound)
    }

    /// Whether the volume under this name was set for another application than `id`.
    pub fn borrowed(&self, stream: &str, id: Option<&str>) -> bool {
        self.apps.iter().any(|(other, prefs)| {
            Some(other.as_str()) != id && prefs.streams.iter().any(|name| name == stream)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_and_defaults_leave() {
        let directory = std::env::temp_dir().join(format!("app-prefs-{}", std::process::id()));
        let open = || Prefs::from(Config::with_custom_path(APP_ID, 1, directory.clone()).ok());
        let mut prefs = open();
        prefs.change("a", |app| app.volume = Some(0.25));
        prefs.change("b", |app| app.quiet = true);
        prefs.change("c", |_| {});
        prefs.save();
        let again = open();
        assert_eq!(again.apps.len(), 2);
        assert_eq!(again.get("a").volume, Some(0.25));
        assert!(again.any_sound() && again.get("b").quiet);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn a_shared_name_is_noticed() {
        let mut prefs = Prefs::default();
        prefs.change("a", |app| app.streams.push("Output/Audio:media.role:Music".into()));
        assert!(prefs.borrowed("Output/Audio:media.role:Music", Some("b")));
        assert!(prefs.borrowed("Output/Audio:media.role:Music", None));
        assert!(!prefs.borrowed("Output/Audio:media.role:Music", Some("a")));
    }
}
