// SPDX-License-Identifier: GPL-3.0-only

use cosmic_config::{
    Config, ConfigGet, CosmicConfigEntry, cosmic_config_derive::CosmicConfigEntry,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const APP_ID: &str = "io.github.cosmic_ext.TabletHome";
const TIME_CONFIG: &str = "com.system76.CosmicAppletTime";

/// Shown on the home screen until the owner changes it. What is not installed is skipped.
const DEFAULT_FAVORITES: [&str; 13] = [
    "brave-browser",
    "vesktop",
    "org.jellyfin.JellyfinDesktop",
    "com.github.iwalton3.jellyfin-media-player",
    "moe.tsuna.tsukimi",
    "com.system76.CosmicFiles",
    "com.system76.CosmicStore",
    "com.system76.CosmicTerm",
    "claude",
    "com.system76.CosmicSettings",
    // Other names of the same applications.
    "com.brave.Browser",
    "dev.vencord.Vesktop",
    "claude-desktop",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, CosmicConfigEntry)]
#[version = 1]
pub struct HomeConfig {
    /// Desktop file ids of the applications on the home screen, in order.
    pub favorites: Vec<String>,
    /// Applications that are only found by searching for them.
    pub hidden: Vec<String>,
    /// Names given by the owner, by desktop file id.
    pub names: BTreeMap<String, String>,
    /// Put the applications and the alphabet at the left edge.
    pub left_handed: bool,
    /// Show unread notifications with the application they belong to.
    pub show_notifications: bool,
    /// Show what is playing.
    pub show_media: bool,
    /// Show the open windows as a row of cards in landscape.
    pub show_windows: bool,
}

impl Default for HomeConfig {
    fn default() -> Self {
        Self {
            favorites: DEFAULT_FAVORITES.map(Into::into).to_vec(),
            hidden: Vec::new(),
            names: BTreeMap::new(),
            left_handed: false,
            show_notifications: true,
            show_media: true,
            show_windows: false,
        }
    }
}

impl HomeConfig {
    pub fn handler() -> Option<Config> {
        Config::new(APP_ID, Self::VERSION)
            .inspect_err(|err| tracing::error!("cannot open the configuration: {err}"))
            .ok()
    }

    pub fn load(handler: Option<&Config>) -> Self {
        handler.map_or_else(Self::default, |handler| {
            // Keys that were never written come from the default.
            Self::get_entry(handler).unwrap_or_else(|(_, config)| config)
        })
    }

    pub fn is_favorite(&self, id: &str) -> bool {
        self.favorites.iter().any(|favorite| favorite == id)
    }

    pub fn is_hidden(&self, id: &str) -> bool {
        self.hidden.iter().any(|hidden| hidden == id)
    }

    pub fn pin(&mut self, id: &str) {
        self.unhide(id);
        if !self.is_favorite(id) {
            self.favorites.push(id.to_owned());
        }
    }

    pub fn unpin(&mut self, id: &str) {
        self.favorites.retain(|favorite| favorite != id);
    }

    pub fn hide(&mut self, id: &str) {
        self.unpin(id);
        if !self.is_hidden(id) {
            self.hidden.push(id.to_owned());
        }
    }

    pub fn unhide(&mut self, id: &str) {
        self.hidden.retain(|hidden| hidden != id);
    }

    /// An empty name gives the application its own name back.
    pub fn rename(&mut self, id: &str, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            self.names.remove(id);
        } else {
            self.names.insert(id.to_owned(), name.to_owned());
        }
    }

    /// Puts the favourites that are on screen into the order of `shown`. Those that are not installed keep their places.
    pub fn reorder(&mut self, shown: &[String]) {
        let mut order = shown.iter();
        for favorite in &mut self.favorites {
            if shown.contains(favorite)
                && let Some(next) = order.next()
            {
                favorite.clone_from(next);
            }
        }
    }
}

/// The clock format that is set for the panel.
pub fn clock_24h() -> bool {
    Config::new(TIME_CONFIG, 1).is_ok_and(|config| config.get("military_time").unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(favorites: &[&str]) -> HomeConfig {
        HomeConfig {
            favorites: favorites.iter().map(ToString::to_string).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn pinning_shows_a_hidden_application_again() {
        let mut config = config(&["a"]);
        config.hide("b");
        config.pin("b");
        config.pin("b");
        assert_eq!(config.favorites, ["a", "b"]);
        assert!(!config.is_hidden("b"));
    }

    #[test]
    fn hiding_removes_from_the_home_screen() {
        let mut config = config(&["a", "b"]);
        config.hide("a");
        config.hide("a");
        assert_eq!((config.favorites.len(), config.hidden.len()), (1, 1));
    }

    #[test]
    fn reordering_keeps_applications_that_are_not_installed() {
        let mut config = config(&["a", "missing", "b", "c"]);
        config.reorder(&["c", "a", "b"].map(String::from));
        assert_eq!(config.favorites, ["c", "missing", "a", "b"]);
    }

    #[test]
    fn an_empty_name_restores_the_original() {
        let mut config = config(&[]);
        config.rename("a", "  Mail ");
        assert_eq!(config.names["a"], "Mail");
        config.rename("a", " ");
        assert!(config.names.is_empty());
    }

    #[test]
    fn configuration_survives_writing_and_reading() {
        let directory = std::env::temp_dir().join(format!("tablet-home-{}", std::process::id()));
        let handler = Config::with_custom_path(APP_ID, 1, directory.clone()).unwrap();
        assert_eq!(HomeConfig::load(Some(&handler)), HomeConfig::default());
        let mut config = config(&["x", "y"]);
        config.rename("x", "Ex");
        config.left_handed = true;
        config.write_entry(&handler).unwrap();
        assert_eq!(HomeConfig::load(Some(&handler)), config);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
