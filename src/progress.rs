// SPDX-License-Identifier: GPL-3.0-only

//! Where the user is in each book, in a small file for each one. The player writes it while it plays.

use crate::audio::engine::{Part, locate, start_of};
use crate::paths::{self, Dirs};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Progress {
    /// Milliseconds from the start of the book
    pub position: u64,
    /// The same place as a file and a time in it. It stays right when files in front of it are added or removed.
    pub file: PathBuf,
    pub offset: u64,
    pub duration: u64,
    pub finished: bool,
    /// Seconds since 1970
    pub updated: u64,
    pub speed: f32,
    /// Decibels
    pub boost: f32,
}

impl Default for Progress {
    fn default() -> Self {
        Self { position: 0, file: PathBuf::new(), offset: 0, duration: 0, finished: false, updated: 0, speed: 1.0, boost: 0.0 }
    }
}

impl Progress {
    #[must_use]
    pub fn load(dirs: &Dirs, book: &str) -> Option<Self> {
        paths::read_json(&dirs.progress(book))
    }

    pub fn save(&self, dirs: &Dirs, book: &str) -> std::io::Result<()> {
        paths::write_json(&dirs.progress(book), self)
    }

    #[must_use]
    pub fn load_all(dirs: &Dirs) -> HashMap<String, Self> {
        let folder = dirs.data.join("progress");
        let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
        let load = |path: &Path| Some((path.file_stem()?.to_str()?.to_owned(), paths::read_json(path)?));
        entries.map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|ext| ext == "json")).filter_map(|path| load(&path)).collect()
    }

    pub fn set_position(&mut self, parts: &[Part], position: u64) {
        let (index, offset) = locate(parts, position);
        self.position = position;
        self.file = parts.get(index).map(|part| part.path.clone()).unwrap_or_default();
        self.offset = offset;
        self.duration = start_of(parts, parts.len());
        self.updated = paths::now();
    }

    /// The position in the files as they are now
    #[must_use]
    pub fn position_in(&self, parts: &[Part]) -> u64 {
        let total = start_of(parts, parts.len());
        let same = |part: &Part| part.path == self.file || (!self.file.as_os_str().is_empty() && part.path.file_name() == self.file.file_name());
        let exact = parts.iter().position(|part| part.path == self.file);
        // Files with the same name in several folders say nothing.
        let index = exact.or_else(|| parts.iter().position(same).filter(|_| parts.iter().filter(|part| same(part)).count() == 1));
        index.map_or(self.position, |index| start_of(parts, index) + self.offset.min(parts[index].duration)).min(total)
    }

    /// From 0 to 1
    #[must_use]
    pub fn fraction(&self) -> f32 {
        if self.finished {
            1.0
        } else if self.duration == 0 {
            0.0
        } else {
            (self.position as f64 / self.duration as f64).clamp(0.0, 1.0) as f32
        }
    }

    #[must_use]
    pub fn started(&self) -> bool {
        self.position > 0 && !self.finished
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct Bookmark {
    /// Milliseconds from the start of the book
    pub position: u64,
    #[serde(default)]
    pub note: String,
    /// Seconds since 1970
    #[serde(default)]
    pub created: u64,
}

#[must_use]
pub fn bookmarks(dirs: &Dirs, book: &str) -> Vec<Bookmark> {
    paths::read_json(&dirs.bookmarks(book)).unwrap_or_default()
}

pub fn save_bookmarks(dirs: &Dirs, book: &str, bookmarks: &[Bookmark]) -> std::io::Result<()> {
    paths::write_json(&dirs.bookmarks(book), &bookmarks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(files: &[(&str, u64)]) -> Vec<Part> {
        files.iter().map(|(path, duration)| Part { path: path.into(), duration: *duration }).collect()
    }

    #[test]
    fn a_position_survives_other_files() {
        let before = parts(&[("/a/1.mp3", 1000), ("/a/2.mp3", 1000)]);
        let mut progress = Progress::default();
        progress.set_position(&before, 1500);
        assert_eq!(progress.position_in(&before), 1500);
        // A missing first file was added later, and the folder has another name.
        let after = parts(&[("/b/0.mp3", 300), ("/b/1.mp3", 1000), ("/b/2.mp3", 1000)]);
        assert_eq!(progress.position_in(&after), 1800);
        assert_eq!(progress.position_in(&parts(&[("/c/x.mp3", 900)])), 900);
        // `01.mp3` on every disc
        let discs = parts(&[("/d/cd1/2.mp3", 500), ("/d/cd2/2.mp3", 500), ("/d/cd3/2.mp3", 5000)]);
        assert_eq!(progress.position_in(&discs), 1500);
    }

    #[test]
    fn a_crash_leaves_a_whole_file() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::below(dir.path());
        let mut progress = Progress::default();
        progress.set_position(&parts(&[("/a", 5000)]), 1234);
        progress.save(&dirs, "x").unwrap();
        // What a crash in the middle of writing leaves
        std::fs::write(dirs.data.join("progress/.x.json.99-1"), b"{\"posi").unwrap();
        std::fs::write(dirs.data.join("progress/y.json"), b"").unwrap();
        let all = Progress::load_all(&dirs);
        assert_eq!(all.len(), 1);
        assert_eq!(all["x"], progress);
        assert!(progress.started() && (progress.fraction() - 0.2468).abs() < 0.001);
    }
}
