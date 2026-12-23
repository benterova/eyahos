// SPDX-License-Identifier: GPL-3.0-only

//! Notices changed files: applications, settings and finished downloads.

use crate::config::APP_ID;
use calloop::channel;
use freedesktop_desktop_entry as fde;
use notify::event::{AccessKind, AccessMode, ModifyKind};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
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
    Some(Change::Applications)
}

/// Runs until the returned value is dropped.
pub fn start(changes: channel::Sender<Change>) -> Option<RecommendedWatcher> {
    let config = config_dir().map(|path| path.join("cosmic"));
    let downloads = downloads();
    let applications = fde::default_paths().filter(|path| path.is_dir());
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

    let (downloads_, config_) = (downloads.clone(), config.clone());
    let handler = move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else { return };
        // A rename has the old and the new path. The new one is the last.
        if let Some(path) = event.paths.last()
            && let Some(change) =
                classify(event.kind, path, downloads_.as_deref(), config_.as_deref())
        {
            _ = changes.send(change);
        }
    };
    let mut watcher = notify::recommended_watcher(handler)
        .inspect_err(|err| tracing::error!("cannot watch files: {err}"))
        .ok()?;
    let mut watch = |path: &Path, mode| {
        if let Err(err) = watcher.watch(path, mode) {
            tracing::warn!("cannot watch {}: {err}", path.display());
        }
    };
    for path in applications.chain(user_applications.filter(|path| path.is_dir())) {
        watch(&path, RecursiveMode::Recursive);
    }
    if let Some(path) = &downloads {
        watch(path, RecursiveMode::NonRecursive);
    }
    if let Some(path) = &config {
        watch(path, RecursiveMode::Recursive);
    }
    Some(watcher)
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
        let change = |path: &str| classify(kind, Path::new(path), None, config);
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
                config
            ),
            None
        );
    }
}
