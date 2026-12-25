//! Loads the parts of files that programs need to start, so that the first start after a boot is as quick as the next ones.
//!
//! `warmstart record < files > list` writes which parts of the named files are in memory now.
//! `warmstart load list` reads those parts. Files that are gone or shorter are skipped.

use std::fs::File;
use std::io::{BufRead, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;

const PAGE: usize = 4096;
/// Parts closer than this are read as one.
const GAP: usize = 16;
/// `load` stops when less memory than this is available, in KB.
const KEEP_FREE_KB: u64 = 900_000;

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

fn load(list: &str) -> std::io::Result<()> {
    let text = std::fs::read_to_string(list)?;
    let mut open: Option<(&str, Option<File>)> = None;
    let mut pages = 0;
    let mut buffer = vec![0u8; 512 * 1024];
    for (n, line) in text.lines().enumerate() {
        if n % 200 == 0 && available_kb() < KEEP_FREE_KB {
            eprintln!("stopped early, memory is short");
            break;
        }
        let mut words = line.splitn(3, ' ');
        let (Some(first), Some(count), Some(name)) = (words.next(), words.next(), words.next()) else {
            continue;
        };
        let (Ok(first), Ok(count)) = (first.parse::<i64>(), count.parse::<i64>()) else {
            continue;
        };
        if open.as_ref().is_none_or(|(at, _)| *at != name) {
            open = Some((name, File::open(name).ok()));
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
    eprintln!("read {} MB", pages * PAGE as i64 / 1_048_576);
    Ok(())
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["record"] => record(),
        ["load", list] => load(list),
        _ => {
            eprintln!("warmstart record < files > list | warmstart load list");
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::runs;

    #[test]
    fn near_parts_are_one_and_far_ones_are_not() {
        let mut pages = vec![0u8; 100];
        for page in [0, 1, 5, 60, 61] {
            pages[page] = 1;
        }
        assert_eq!(runs(&pages), [(0, 6), (60, 2)]);
        assert!(runs(&[0; 9]).is_empty());
    }
}
