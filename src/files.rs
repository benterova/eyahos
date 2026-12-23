// SPDX-License-Identifier: GPL-3.0-only

//! Sending and receiving files with Taildrop.

use crate::api::{self, Error, Result};
use futures::channel::mpsc::Sender;
use rustix::fs::{CWD, RenameFlags, renameat_with};
use rustix::io::Errno;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Often enough for a bar that moves, and not more
const PROGRESS: Duration = Duration::from_millis(250);

/// Where received files go
pub fn folder() -> PathBuf {
    dirs::download_dir()
        .or_else(|| Some(dirs::home_dir()?.join("Downloads")))
        .unwrap_or_default()
}

/// The name for the n-th attempt, if there are files with the same name already
fn numbered(name: &str, attempt: u32) -> String {
    if attempt == 0 {
        return name.to_owned();
    }
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => format!("{stem} ({attempt}).{extension}"),
        _ => format!("{name} ({attempt})"),
    }
}

/// Gives a finished file its name. It never replaces another file.
fn publish(part: &Path, folder: &Path, name: &str) -> Result<()> {
    for attempt in 0..10_000 {
        let target = folder.join(numbered(name, attempt));
        match renameat_with(CWD, part, CWD, &target, RenameFlags::NOREPLACE) {
            Ok(()) => return Ok(()),
            Err(Errno::EXIST) => {}
            Err(error) => return Err(std::io::Error::from(error).into()),
        }
    }
    Err(Error::Failed("too many files with this name".into()))
}

/// Removes an incomplete file, also when the transfer is cancelled
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        _ = std::fs::remove_file(&self.0);
    }
}

/// Moves one received file from tailscaled to `folder`. tailscaled deletes its copy only when ours is complete.
async fn receive(name: &str, folder: &Path) -> Result<()> {
    // The name comes from another device.
    if name.is_empty() || Path::new(name).file_name() != Some(name.as_ref()) {
        return Err(Error::Failed("not a file name".into()));
    }
    let mut response = api::open_file(name).await?;
    let expected = response
        .length
        .ok_or_else(|| Error::Failed("the size is missing".into()))?;
    let part = Part(folder.join(format!(".taildrop-{}.part", std::process::id())));
    let mut file = tokio::fs::File::create(&part.0).await?;
    let mut body = (&mut response.body).take(expected);
    let copied = tokio::io::copy_buf(&mut body, &mut file).await?;
    if copied != expected {
        return Err(Error::Failed("the connection was closed".into()));
    }
    file.flush().await?;
    file.sync_all().await?;
    publish(&part.0, folder, name)?;
    api::delete_file(name).await
}

/// Fetches all waiting files and returns how many there were.
pub async fn receive_all() -> Result<usize> {
    let folder = folder();
    tokio::fs::create_dir_all(&folder).await?;
    let files = api::waiting_files().await?;
    for file in &files {
        receive(&file.name, &folder).await?;
    }
    Ok(files.len())
}

#[allow(clippy::cast_precision_loss)]
fn fraction(part: u64, whole: u64) -> f32 {
    part as f32 / whole.max(1) as f32
}

/// Sends one file and reports the part that is done, from 0 to 1.
pub async fn send(device: &str, path: &Path, mut progress: Sender<f32>) -> Result<()> {
    let name = path
        .file_name()
        .ok_or_else(|| Error::Failed("not a file".into()))?
        .to_string_lossy();
    let file = tokio::fs::File::open(path).await?;
    let data = file.metadata().await?;
    if !data.is_file() {
        return Err(Error::Failed("not a file".into()));
    }
    let size = data.len();
    let mut last = Instant::now();
    api::send_file(device, &name, size, file, move |sent| {
        if last.elapsed() >= PROGRESS {
            last = Instant::now();
            // If the window is busy, it gets the next one.
            _ = progress.try_send(fraction(sent, size));
        }
    })
    .await
}

pub fn size_text(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let mut size = bytes as f64;
    for unit in ["B", "kB", "MB"] {
        if size < 1000.0 {
            return if unit == "B" {
                format!("{size:.0} {unit}")
            } else {
                format!("{size:.1} {unit}")
            };
        }
        size /= 1000.0;
    }
    format!("{size:.1} GB")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_for_copies() {
        assert_eq!(numbered("a.txt", 0), "a.txt");
        assert_eq!(numbered("a.txt", 1), "a (1).txt");
        assert_eq!(numbered(".profile", 2), ".profile (2)");
        assert_eq!(numbered("notes", 3), "notes (3)");
    }

    #[test]
    fn nothing_is_replaced() {
        let folder = std::env::temp_dir().join(format!("tablet-tailscale-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.txt"), "old").unwrap();
        std::fs::write(folder.join("part"), "new").unwrap();
        publish(&folder.join("part"), &folder, "a.txt").unwrap();
        let read = |name: &str| std::fs::read_to_string(folder.join(name)).unwrap();
        assert_eq!(
            (read("a.txt"), read("a (1).txt")),
            ("old".into(), "new".into())
        );
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn sizes() {
        assert_eq!(size_text(999), "999 B");
        assert_eq!(size_text(1_500_000), "1.5 MB");
        assert_eq!(size_text(2_000_000_000_000), "2000.0 GB");
    }
}
