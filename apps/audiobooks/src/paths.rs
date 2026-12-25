// SPDX-License-Identifier: GPL-3.0-only

//! Where things are kept, and writing them so that a crash or an empty battery leaves either the old or the new file.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

pub const APP_ID: &str = "io.github.cosmic_ext.Audiobooks";

#[derive(Clone, Debug)]
pub struct Dirs {
    /// The library, progress, bookmarks and covers that the user chose
    pub data: PathBuf,
    /// Covers in the sizes that are shown. They can be made again.
    pub cache: PathBuf,
    pub config: PathBuf,
    pub home: PathBuf,
}

impl Dirs {
    #[must_use]
    pub fn new() -> Self {
        let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let dir = |variable: &str, or: &str| {
            std::env::var_os(variable)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .unwrap_or_else(|| home.join(or))
                .join(APP_ID)
        };
        Self {
            data: dir("XDG_DATA_HOME", ".local/share"),
            cache: dir("XDG_CACHE_HOME", ".cache"),
            config: dir("XDG_CONFIG_HOME", ".config"),
            home,
        }
    }

    /// All below one folder, for tests
    #[must_use]
    pub fn below(root: &Path) -> Self {
        Self { data: root.join("data"), cache: root.join("cache"), config: root.join("config"), home: root.to_owned() }
    }

    #[must_use]
    pub fn library(&self) -> PathBuf {
        self.data.join("library.json")
    }

    #[must_use]
    pub fn settings(&self) -> PathBuf {
        self.config.join("settings.json")
    }

    #[must_use]
    pub fn progress(&self, book: &str) -> PathBuf {
        self.data.join("progress").join(format!("{book}.json"))
    }

    #[must_use]
    pub fn bookmarks(&self, book: &str) -> PathBuf {
        self.data.join("bookmarks").join(format!("{book}.json"))
    }

    /// A folder of the user, as `user-dirs.dirs` names it.
    #[must_use]
    pub fn user_dir(&self, key: &str, or: &str) -> PathBuf {
        let config = std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| self.home.join(".config"), PathBuf::from);
        let text = fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
        text.lines()
            .find_map(|line| line.trim().strip_prefix(key)?.strip_prefix('='))
            .map(|value| value.trim().trim_matches('"'))
            .and_then(|value| match value.strip_prefix("$HOME") {
                Some(rest) => Some(self.home.join(rest.trim_start_matches('/'))),
                None => Some(PathBuf::from(value)).filter(|path| path.is_absolute()),
            })
            // Folders that are switched off point to the home folder.
            .filter(|path| *path != self.home)
            .unwrap_or_else(|| self.home.join(or))
    }

    #[must_use]
    pub fn downloads(&self) -> PathBuf {
        self.user_dir("XDG_DOWNLOAD_DIR", "Downloads")
    }
}

impl Default for Dirs {
    fn default() -> Self {
        Self::new()
    }
}

/// Replaces a file as a whole. The new content is on the disk before it takes the place of the old one.
pub fn write_atomic(path: &Path, content: &[u8]) -> io::Result<()> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let folder = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(folder)?;
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?.to_string_lossy();
    // The window and the player may both write.
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let temporary = folder.join(format!(".{name}.{}-{count}", std::process::id()));
    let write = || {
        let mut file = File::create(&temporary)?;
        file.write_all(content)?;
        file.sync_data()?;
        fs::rename(&temporary, path)
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(&temporary);
    })
}

pub fn write_json<T: serde::Serialize>(path: &Path, value: &T) -> io::Result<()> {
    write_atomic(path, &serde_json::to_vec(value)?)
}

/// Reads a file that `write_json` wrote. A damaged one is kept beside it, so that nothing is lost for good.
#[must_use]
pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice(&bytes)
        .inspect_err(|err| {
            tracing::warn!("cannot read {}: {err}", path.display());
            let _ = fs::rename(path, path.with_extension("damaged"));
        })
        .ok()
}

/// Seconds since 1970
#[must_use]
pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_secs())
}

/// Free bytes on the file system of a path, or of the nearest folder above it that exists
#[must_use]
pub fn free_space(path: &Path) -> Option<u64> {
    let existing = path.ancestors().find(|path| path.exists())?;
    let stat = rustix::fs::statvfs(existing).ok()?;
    Some(stat.f_bavail.saturating_mul(stat.f_frsize))
}

/// FNV-1a. Names of files that are kept depend on it, so it must never change.
#[must_use]
pub fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_replaced_as_a_whole() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a/b.json");
        write_json(&path, &vec![1, 2, 3]).unwrap();
        write_json(&path, &vec![4]).unwrap();
        assert_eq!(read_json::<Vec<i32>>(&path), Some(vec![4]));
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        // A file that was cut off is put aside.
        fs::write(&path, b"[1, 2").unwrap();
        assert_eq!(read_json::<Vec<i32>>(&path), None);
        assert!(path.with_extension("damaged").exists());
    }

    #[test]
    fn user_folders() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::below(dir.path());
        assert_eq!(dirs.downloads(), dir.path().join("Downloads"));
    }
}
