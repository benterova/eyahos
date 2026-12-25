// SPDX-License-Identifier: GPL-3.0-only

//! Notices changed files: applications, settings and finished downloads.

use crate::config::APP_ID;
use calloop::channel;
use freedesktop_desktop_entry as fde;
use notify::event::{AccessKind, AccessMode, ModifyKind};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Applications,
    /// Settings of this program, the theme or the clock format.
    Settings,
    Downloaded(PathBuf),
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn config_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| Some(home()?.join(".config")))
}

fn downloads() -> Option<PathBuf> {
    let list = std::fs::read_to_string(config_dir()?.join("user-dirs.dirs")).unwrap_or_default();
    download_dir(&list, &home()?).filter(|path| path.is_dir())
}

fn download_dir(user_dirs: &str, home: &Path) -> Option<PathBuf> {
    let configured = user_dirs.lines().find_map(|line| {
        let value = line
            .trim()
            .strip_prefix("XDG_DOWNLOAD_DIR=")?
            .trim_matches('"');
        Some(
            value
                .strip_prefix("$HOME/")
                .map_or_else(|| PathBuf::from(value), |rest| home.join(rest)),
        )
    });
    let path = configured.unwrap_or_else(|| home.join("Downloads"));
    // Without the folder the setting points to the home folder itself. That is no place to watch.
    (path != home && path.is_absolute()).then_some(path)
}

/// Whether browsers use this name while a download still runs.
fn is_partial(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_none_or(|name| name.starts_with('.'))
        || path.extension().is_some_and(|ending| {
            ["crdownload", "part", "tmp", "download"]
                .iter()
                .any(|e| ending == *e)
        })
}

fn classify(
    kind: EventKind,
    path: &Path,
    downloads: Option<&Path>,
    config: Option<&Path>,
    applications: &[PathBuf],
) -> Option<Change> {
    let written = matches!(
        kind,
        EventKind::Access(AccessKind::Close(AccessMode::Write))
    );
    if matches!(kind, EventKind::Access(_)) && !written {
        return None;
    }
    if let Some(downloads) = downloads
        && path.parent() == Some(downloads)
    {
        let finished = written || matches!(kind, EventKind::Modify(ModifyKind::Name(_)));
        return (finished && !is_partial(path) && path.is_file())
            .then(|| Change::Downloaded(path.to_owned()));
    }
    if let Some(config) = config
        && let Ok(rest) = path.strip_prefix(config)
    {
        let id = rest.iter().next()?.to_str()?;
        let relevant = id == APP_ID
            || id.starts_with("com.system76.CosmicTheme.")
            || id == "com.system76.CosmicAppletTime";
        // Settings are written to a temporary file first.
        let temporary = path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with(".atomicwrite"));
        return (relevant && !temporary).then_some(Change::Settings);
    }
    // Something in a folder with applications, or such a folder itself that was missing before.
    applications
        .iter()
        .any(|folder| path.starts_with(folder) || folder.starts_with(path))
        .then_some(Change::Applications)
}

/// Watches until it is dropped.
pub struct Watch {
    watcher: RecommendedWatcher,
    applications: Vec<PathBuf>,
    watched: HashSet<PathBuf>,
}

impl Watch {
    fn add(&mut self, path: &Path, mode: RecursiveMode) {
        if self.watched.contains(path) {
            return;
        }
        match self.watcher.watch(path, mode) {
            Ok(()) => _ = self.watched.insert(path.to_owned()),
            Err(err) => tracing::warn!("cannot watch {}: {err}", path.display()),
        }
    }

    /// Watches the folders with applications that exist by now. The first Flatpak, for example, creates one.
    pub fn refresh(&mut self) {
        for folder in self.applications.clone() {
            if folder.is_dir() {
                self.add(&folder, RecursiveMode::Recursive);
            } else {
                self.watched.remove(&folder);
                let parent = folder.ancestors().skip(1).find(|path| path.is_dir());
                if let Some(parent) = parent.filter(|path| path.parent().is_some()) {
                    self.add(parent, RecursiveMode::NonRecursive);
                }
            }
        }
    }
}

pub fn start(changes: channel::Sender<Change>) -> Option<Watch> {
    let config = config_dir().map(|path| path.join("cosmic"));
    let downloads = downloads();
    let user_applications = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(home()?.join(".local/share")))
        .map(|path| path.join("applications"));
    // Browsers put web applications here. The folder has to exist before it can be watched.
    if let Some(path) = &user_applications {
        _ = std::fs::create_dir_all(path);
    }
    if let Some(path) = &config {
        _ = std::fs::create_dir_all(path);
    }

    let mut applications: Vec<_> = fde::default_paths().chain(user_applications).collect();
    applications.sort();
    applications.dedup();

    let folders = applications.clone();
    let (downloads_, config_) = (downloads.clone(), config.clone());
    let handler = move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else { return };
        // A rename has the old and the new path. The new one is the last.
        if let Some(path) = event.paths.last()
            && let Some(change) = classify(
                event.kind,
                path,
                downloads_.as_deref(),
                config_.as_deref(),
                &folders,
            )
        {
            _ = changes.send(change);
        }
    };
    let watcher = notify::recommended_watcher(handler)
        .inspect_err(|err| tracing::error!("cannot watch files: {err}"))
        .ok()?;
    let mut watch = Watch {
        watcher,
        applications,
        watched: HashSet::new(),
    };
    watch.refresh();
    if let Some(path) = &downloads {
        watch.add(path, RecursiveMode::NonRecursive);
    }
    if let Some(path) = &config {
        watch.add(path, RecursiveMode::Recursive);
    }
    Some(watch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::RenameMode;

    #[test]
    fn download_folder_comes_from_the_user_directories() {
        let home = Path::new("/home/a");
        assert_eq!(download_dir("", home), Some("/home/a/Downloads".into()));
        assert_eq!(
            download_dir("# x\nXDG_DOWNLOAD_DIR=\"$HOME/Geladen\"\n", home),
            Some("/home/a/Geladen".into())
        );
        assert_eq!(download_dir("XDG_DOWNLOAD_DIR=\"$HOME/\"", home), None);
    }

    #[test]
    fn unfinished_downloads_are_ignored() {
        assert!(is_partial(Path::new("/d/file.pdf.crdownload")));
        assert!(is_partial(Path::new("/d/.com.brave.Browser.x")));
        assert!(!is_partial(Path::new("/d/file.pdf")));
    }

    #[test]
    fn only_relevant_settings_count() {
        let config = Some(Path::new("/c/cosmic"));
        let kind = EventKind::Modify(ModifyKind::Name(RenameMode::To));
        let folders = [
            "/usr/share/applications",
            "/var/lib/flatpak/exports/share/applications",
        ]
        .map(PathBuf::from);
        let change = |path: &str| classify(kind, Path::new(path), None, config, &folders);
        // A folder that did not exist before, and its neighbours.
        assert_eq!(
            change("/var/lib/flatpak/exports"),
            Some(Change::Applications)
        );
        assert_eq!(change("/var/lib/flatpak/.changed"), None);
        assert_eq!(
            change("/c/cosmic/com.system76.CosmicTheme.Dark/v2/accent"),
            Some(Change::Settings)
        );
        assert_eq!(
            change("/c/cosmic/com.system76.CosmicPanel/v1/entries"),
            None
        );
        assert_eq!(
            change("/usr/share/applications/a.desktop"),
            Some(Change::Applications)
        );
        let read = EventKind::Access(AccessKind::Open(AccessMode::Any));
        assert_eq!(
            classify(
                read,
                Path::new("/usr/share/applications/a.desktop"),
                None,
                config,
                &folders
            ),
            None
        );
    }
}
