// SPDX-License-Identifier: GPL-3.0-only

use crate::paths::{self, Dirs};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum Sort {
    #[default]
    Recent,
    Title,
    Author,
    Series,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct Settings {
    /// Folders with books besides `~/Audiobooks`
    pub folders: Vec<PathBuf>,
    /// Seconds
    pub back: u32,
    pub forward: u32,
    /// Go back a little after a pause
    pub rewind: bool,
    pub sort: Sort,
}

impl Default for Settings {
    fn default() -> Self {
        Self { folders: Vec::new(), back: 15, forward: 30, rewind: true, sort: Sort::Recent }
    }
}

impl Settings {
    #[must_use]
    pub fn load(dirs: &Dirs) -> Self {
        paths::read_json(&dirs.settings()).unwrap_or_default()
    }

    pub fn save(&self, dirs: &Dirs) -> std::io::Result<()> {
        paths::write_json(&dirs.settings(), self)
    }

    /// The first folder is the one that books are added to.
    #[must_use]
    pub fn roots(&self, dirs: &Dirs) -> Vec<PathBuf> {
        let mut roots = vec![dirs.home.join("Audiobooks")];
        for folder in &self.folders {
            // A folder inside another one is looked through already.
            if !roots.iter().any(|root| folder.starts_with(root)) {
                roots.push(folder.clone());
            }
        }
        roots
    }
}
