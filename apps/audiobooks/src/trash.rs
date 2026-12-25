// SPDX-License-Identifier: GPL-3.0-only

//! Moves files to the trash as the freedesktop.org specification describes it, so that a file manager can restore them.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The folder for the trash on the file system of a file. Nothing is copied from one file system to another.
fn folder_for(path: &Path) -> io::Result<(PathBuf, PathBuf)> {
    let device = fs::symlink_metadata(path)?.dev();
    let home = std::env::home_dir().unwrap_or_default();
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|path| path.is_absolute()).unwrap_or_else(|| home.join(".local/share"));
    let existing = data.ancestors().find(|path| path.exists()).unwrap_or(Path::new("/"));
    if existing.metadata()?.dev() == device {
        return Ok((data.join("Trash"), PathBuf::new()));
    }
    // The highest folder on the same file system
    let mut top = path.parent().unwrap_or(path);
    while let Some(parent) = top.parent()
        && parent.metadata()?.dev() == device
    {
        top = parent;
    }
    Ok((top.join(format!(".Trash-{}", rustix::process::getuid().as_raw())), top.to_owned()))
}

fn encode(path: &Path) -> String {
    let mut text = String::new();
    for byte in path.as_os_str().as_encoded_bytes() {
        match byte {
            b'/' | b'-' | b'_' | b'.' | b'~' | b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' => text.push(char::from(*byte)),
            byte => text.push_str(&format!("%{byte:02X}")),
        }
    }
    text
}

/// A date as the specification wants it, in UTC
fn date(seconds: u64) -> String {
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // Days to a date, after Howard Hinnant
    let z = days + 719_468;
    let era = z / 146_097;
    let day_of_era = z % 146_097;
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}", rest / 3600, rest / 60 % 60, rest % 60)
}

/// Moves a file or a folder to the trash.
pub fn put(path: &Path) -> io::Result<()> {
    let (trash, top) = folder_for(path)?;
    let (files, infos) = (trash.join("files"), trash.join("info"));
    fs::create_dir_all(&files)?;
    fs::create_dir_all(&infos)?;
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?.to_string_lossy().into_owned();
    let original = if top.as_os_str().is_empty() { path } else { path.strip_prefix(&top).unwrap_or(path) };
    let info = format!("[Trash Info]\nPath={}\nDeletionDate={}\n", encode(original), date(crate::paths::now()));
    for count in 1..10_000 {
        let name = if count == 1 { name.clone() } else { format!("{name}.{count}") };
        let info_path = infos.join(format!("{name}.trashinfo"));
        // The info file reserves the name.
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&info_path) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        };
        let moved = file.write_all(info.as_bytes()).and_then(|()| rename_new(path, &files.join(&name)));
        return moved.inspect_err(|_| {
            let _ = fs::remove_file(&info_path);
        });
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Renames, unless something is there already.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        // exFAT and some others do not know the flag.
        Err(rustix::io::Errno::INVAL | rustix::io::Errno::NOSYS) => {
            if to.symlink_metadata().is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            fs::rename(from, to)
        }
        Err(err) => Err(err.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_paths() {
        assert_eq!(date(0), "1970-01-01T00:00:00");
        assert_eq!(date(951_782_400), "2000-02-29T00:00:00");
        assert_eq!(date(1_798_070_400 + 3661), "2026-12-24T01:01:01");
        assert_eq!(encode(Path::new("/a b/ä%.mp3")), "/a%20b/%C3%A4%25.mp3");
    }

    #[test]
    fn nothing_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        assert_eq!(rename_new(&a, &b).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&b).unwrap(), b"b");
    }
}
