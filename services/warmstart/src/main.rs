//! Loads the parts of files that programs need to start, so that the first start after a boot is as quick as the next ones.
//!
//! `warmstart record < files > list` writes which parts of the named files are in memory now.
//! `warmstart auto list` does the same for the files of the desktop and adds them to what the list already has.
//! `warmstart load list` reads those parts. Files that are gone, shorter or newer than the list are skipped.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const PAGE: usize = 4096;
/// Parts closer than this are read as one.
const GAP: usize = 16;
/// `load` stops when less memory than this is available, in KB.
const KEEP_FREE_KB: u64 = 900_000;
/// `auto` keeps at most this many pages, about 300 MB.
const LIMIT: usize = 300 * 1024 * 1024 / PAGE;

unsafe extern "C" {
    fn mmap(addr: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8;
    fn munmap(addr: *mut u8, len: usize) -> i32;
    fn mincore(addr: *mut u8, len: usize, vec: *mut u8) -> i32;
}

/// Runs of pages that are in memory: first page and count.
fn runs(pages: &[u8]) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (page, _) in pages.iter().enumerate().filter(|(_, state)| **state & 1 == 1) {
        match out.last_mut() {
            Some((first, count)) if page - (*first + *count) < GAP => *count = page - *first + 1,
            _ => out.push((page, 1)),
        }
    }
    out
}

fn resident(file: &File) -> Option<Vec<(usize, usize)>> {
    let len = file.metadata().ok()?.len() as usize;
    if len == 0 {
        return None;
    }
    let mut pages = vec![0u8; len.div_ceil(PAGE)];
    // SAFETY: a private read-only mapping of an open file, never read, and a buffer of one byte for each page.
    let ok = unsafe {
        let map = mmap(std::ptr::null_mut(), len, 1, 2, file.as_raw_fd(), 0);
        if map as isize == -1 {
            return None;
        }
        let ok = mincore(map, len, pages.as_mut_ptr()) == 0;
        munmap(map, len);
        ok
    };
    ok.then(|| runs(&pages))
}

fn available_kb() -> u64 {
    std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|text| {
            let line = text.lines().find(|line| line.starts_with("MemAvailable:"))?;
            line.split_whitespace().nth(1)?.parse().ok()
        })
        .unwrap_or(u64::MAX)
}

fn record() -> std::io::Result<()> {
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for name in std::io::stdin().lock().lines() {
        let name = name?;
        let Some(parts) = File::open(&name).ok().and_then(|file| resident(&file)) else {
            continue;
        };
        for (first, count) in parts {
            writeln!(out, "{first} {count} {name}")?;
        }
    }
    out.flush()
}

/// The files that the desktop needs to start, most important first, below `root`.
fn files(root: &Path) -> Vec<String> {
    let of = |dir: &str, wanted: &dyn Fn(&str) -> bool| {
        let mut found: Vec<String> = std::fs::read_dir(root.join(dir))
            .into_iter()
            .flatten()
            .flatten()
            // No links: the file that a link names is in one of these folders itself.
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .filter(|entry| entry.file_name().to_str().is_some_and(wanted))
            .filter_map(|entry| entry.path().into_os_string().into_string().ok())
            .collect();
        found.sort();
        found
    };
    [
        of("usr/bin", &|name| name.starts_with("cosmic-") || name == "pop-launcher"),
        of("usr/lib/cosmic-tablet/bin", &|_| true),
        of("usr/libexec", &|name| name == "xdg-desktop-portal-cosmic"),
        // Libraries, the Mesa drivers among them. Only the pages that something has used are recorded.
        of("usr/lib/aarch64-linux-gnu", &|name| name.contains(".so")),
        of("usr/share/fonts/truetype/open-sans", &|_| true),
    ]
    .concat()
}

/// Whether the file was written or put in place after `time`. The change time is used, because dpkg gives an
/// updated file the time at which its package was built.
fn changed_after(file: &std::fs::Metadata, time: SystemTime) -> bool {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    (file.ctime(), file.ctime_nsec()) > (since.as_secs() as i64, i64::from(since.subsec_nanos()))
}

/// The list and the time it was written.
fn read_list(list: &str) -> std::io::Result<(String, SystemTime)> {
    Ok((std::fs::read_to_string(list)?, std::fs::metadata(list)?.modified()?))
}

/// First page, count and file name.
fn entry(line: &str) -> Option<(usize, usize, &str)> {
    let mut words = line.splitn(3, ' ');
    let (first, count) = (words.next()?.parse().ok()?, words.next()?.parse().ok()?);
    Some((first, count, words.next()?))
}

/// The parts that are in either list of runs.
fn merge(parts: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let end = parts.iter().map(|(first, count)| first + count).max().unwrap_or(0);
    let mut pages = vec![0u8; end];
    for &(first, count) in parts {
        pages[first..first + count].fill(1);
    }
    runs(&pages)
}

/// Writes the list anew: what it had for unchanged files, and what is in memory now of those and of `files`.
/// Only root, or the owner of a file, learns which of its pages are in memory: others are told that all of them are.
fn auto(list: &str, files: &[String], mut room: usize) -> std::io::Result<()> {
    let (text, written) = match read_list(list) {
        Ok(old) => old,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (String::new(), UNIX_EPOCH),
        Err(error) => return Err(error),
    };
    let mut old: HashMap<&str, Vec<(usize, usize)>> = HashMap::new();
    let mut names: Vec<&str> = files.iter().map(String::as_str).collect();
    let mut seen: HashSet<&str> = names.iter().copied().collect();
    for (first, count, name) in text.lines().filter_map(entry) {
        old.entry(name).or_default().push((first, count));
        if seen.insert(name) {
            names.push(name);
        }
    }

    let new = format!("{list}.new");
    let mut out = std::io::BufWriter::new(File::create(&new)?);
    for name in names {
        let Ok(file) = File::open(name) else {
            continue;
        };
        let meta = file.metadata()?;
        let length = (meta.len() as usize).div_ceil(PAGE);
        let mut parts = resident(&file).unwrap_or_default();
        if !changed_after(&meta, written) {
            // A list made by hand or damaged may name pages that the file does not have.
            let known = old.get(name).into_iter().flatten();
            parts.extend(known.filter(|(first, count)| first.saturating_add(*count) <= length));
        }
        for (first, count) in merge(&parts) {
            let count = count.min(room);
            if count > 0 {
                writeln!(out, "{first} {count} {name}")?;
                room -= count;
            }
        }
    }
    out.into_inner()?.sync_all()?;
    std::fs::rename(new, list)
}

fn load(list: &str) -> std::io::Result<()> {
    let (text, written) = read_list(list)?;
    let mut open: Option<(&str, Option<File>)> = None;
    let mut pages = 0;
    let mut buffer = vec![0u8; 512 * 1024];
    for (n, line) in text.lines().enumerate() {
        if n % 200 == 0 && available_kb() < KEEP_FREE_KB {
            eprintln!("stopped early, memory is short");
            break;
        }
        let Some((first, count, name)) = entry(line) else {
            continue;
        };
        if open.as_ref().is_none_or(|(at, _)| *at != name) {
            // After an update the page numbers of the list mean something else.
            let unchanged = |file: &File| file.metadata().is_ok_and(|meta| !changed_after(&meta, written));
            open = Some((name, File::open(name).ok().filter(unchanged)));
        }
        if let Some((_, Some(file))) = &open {
            // Read, not only asked for: the kernel cuts a request for much at once short.
            let (mut at, end) = (first as u64 * PAGE as u64, (first + count) as u64 * PAGE as u64);
            while at < end {
                let want = buffer.len().min((end - at) as usize);
                match file.read_at(&mut buffer[..want], at) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => at += read as u64,
                }
            }
            pages += count;
        }
    }
    eprintln!("read {} MB", pages * PAGE / 1_048_576);
    Ok(())
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["record"] => record(),
        ["load", list] => load(list),
        ["auto", list] => auto(list, &files(Path::new("/")), LIMIT),
        _ => {
            eprintln!("warmstart record < files > list | warmstart auto list | warmstart load list");
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn near_parts_are_one_and_far_ones_are_not() {
        let mut pages = vec![0u8; 100];
        for page in [0, 1, 5, 60, 61] {
            pages[page] = 1;
        }
        assert_eq!(runs(&pages), [(0, 6), (60, 2)]);
        assert!(runs(&[0; 9]).is_empty());
    }

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("warmstart-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn only_the_files_of_the_desktop_are_taken() {
        let root = folder("files");
        for file in ["usr/bin/cosmic-comp", "usr/bin/bash", "usr/lib/aarch64-linux-gnu/libc.so.6"] {
            let file = root.join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "x").unwrap();
        }
        std::os::unix::fs::symlink("cosmic-comp", root.join("usr/bin/cosmic-link")).unwrap();
        let found = files(&root);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].ends_with("cosmic-comp") && found[1].ends_with("libc.so.6"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn auto_adds_to_the_list_and_forgets_changed_files() {
        let dir = folder("auto");
        let path = |name: &str| dir.join(name).into_os_string().into_string().unwrap();
        let (list, kept, gone) = (path("list"), path("kept"), path("gone"));
        std::fs::write(&kept, vec![1u8; 100 * PAGE]).unwrap();

        // Both files were just written, so their pages are in memory.
        auto(&list, std::slice::from_ref(&kept), 1000).unwrap();
        assert_eq!(std::fs::read_to_string(&list).unwrap(), format!("0 100 {kept}\n"));

        // An entry for a file that is not asked for stays. An entry past the end of a file does not.
        std::fs::write(&gone, vec![1u8; 3 * PAGE]).unwrap();
        std::fs::write(&list, format!("0 3 {gone}\n500 9 {kept}\n0 1 /nowhere\n")).unwrap();
        auto(&list, std::slice::from_ref(&kept), 1000).unwrap();
        assert_eq!(std::fs::read_to_string(&list).unwrap(), format!("0 100 {kept}\n0 3 {gone}\n"));

        // The limit cuts the list off.
        auto(&list, std::slice::from_ref(&kept), 40).unwrap();
        assert_eq!(std::fs::read_to_string(&list).unwrap(), format!("0 40 {kept}\n"));

        // A file that is newer than the list is one that the list says nothing about.
        let old = File::options().write(true).open(&list).unwrap();
        old.set_modified(UNIX_EPOCH).unwrap();
        assert!(changed_after(&std::fs::metadata(&kept).unwrap(), old.metadata().unwrap().modified().unwrap()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn overlapping_parts_are_one() {
        assert_eq!(merge(&[(0, 4), (2, 6), (60, 2)]), [(0, 8), (60, 2)]);
        assert!(merge(&[]).is_empty());
    }
}
