// SPDX-License-Identifier: GPL-3.0-only

//! Brings books into the library: files, folders and zip archives.
//!
//! Nothing is ever replaced. On the same file system, a file is moved in one step. Otherwise it is copied under a hidden
//! name, compared with the source, and renamed, and only then the source is deleted.

use crate::library::walk;
use crate::media::{is_audio, is_image};
use crate::names;
use crate::paths;
use crate::trash::rename_new;
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Unfinished work has names that start with this. The scan leaves hidden folders out.
const TEMPORARY: &str = ".audiobooks-import-";
/// This much stays free.
pub const RESERVE: u64 = 300 << 20;
const MAX_ENTRIES: usize = 20_000;
const BUFFER: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Files,
    Folder,
    Zip,
}

/// Something that can be added as a whole
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub name: String,
    pub kind: Kind,
    pub sources: Vec<PathBuf>,
    /// Bytes that it will take in the library
    pub size: u64,
    /// Audio files in it
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    NoSpace { needed: u64, free: u64 },
    /// The archive asks for a password.
    Password,
    /// It contains nothing that can be played.
    NoAudio,
    /// The archive is damaged, or made to do harm.
    BadArchive(String),
    /// The copy was not the same as the source.
    NotTheSame,
    Cancelled,
    Io(String),
}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

impl From<zip::result::ZipError> for Error {
    fn from(err: zip::result::ZipError) -> Self {
        Self::BadArchive(err.to_string())
    }
}

type Result<T> = std::result::Result<T, Error>;

fn is_zip(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
}

fn label(path: &Path) -> String {
    path.file_stem().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Size and number of audio files in an archive, from its table of contents
fn look_into(path: &Path) -> Result<(u64, usize)> {
    let mut archive = zip::ZipArchive::new(io::BufReader::new(File::open(path)?))?;
    if archive.len() > MAX_ENTRIES {
        return Err(Error::BadArchive("too many entries".into()));
    }
    let (mut size, mut count) = (0_u64, 0);
    for at in 0..archive.len() {
        let entry = archive.by_index_raw(at)?;
        let Some(name) = entry.enclosed_name() else { continue };
        if entry.is_file() && is_wanted(&name) {
            size = size.saturating_add(entry.size());
            count += usize::from(is_audio(&name));
        }
    }
    if count == 0 { Err(Error::NoAudio) } else { Ok((size, count)) }
}

/// Files that are unpacked: sound and pictures, and nothing that starts with a dot
fn is_wanted(name: &Path) -> bool {
    let hidden = name.iter().any(|part| part.to_string_lossy().starts_with('.') || part == "__MACOSX");
    !hidden && (is_audio(name) || is_image(name))
}

/// What a path can be added as
#[must_use]
pub fn candidate(path: &Path) -> Option<Candidate> {
    let meta = path.metadata().ok()?;
    let (kind, size, count) = if meta.is_dir() {
        let files = walk(path).ok()?;
        (Kind::Folder, folder_size(path, 0), files.len())
    } else if is_zip(path) {
        // An archive that cannot be read shows its error when it is added.
        let (size, count) = match look_into(path) {
            Ok(found) => found,
            Err(Error::NoAudio) => return None,
            Err(_) => (meta.len(), 1),
        };
        (Kind::Zip, size, count)
    } else {
        (Kind::Files, meta.len(), usize::from(is_audio(path)))
    };
    let name = if kind == Kind::Folder { path.file_name()?.to_string_lossy().into_owned() } else { label(path) };
    (count > 0).then(|| Candidate { name: names::clean(&name), kind, sources: vec![path.to_owned()], size, count })
}

fn folder_size(path: &Path, depth: u32) -> u64 {
    let entries = fs::read_dir(path).into_iter().flatten().flatten();
    let size = |entry: fs::DirEntry| {
        let Ok(meta) = entry.metadata() else { return 0 };
        if meta.is_dir() && depth < 16 { folder_size(&entry.path(), depth + 1) } else { meta.len() }
    };
    entries.map(size).sum()
}

/// What looks like audiobooks in a folder such as the one for downloads. Files that count belong together.
#[must_use]
pub fn candidates(folder: &Path) -> Vec<Candidate> {
    let entries: Vec<PathBuf> = fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
    let is_hidden = |path: &Path| path.file_name().is_none_or(|name| name.to_string_lossy().starts_with('.'));
    // Browsers put a file with one of these endings beside a download that is not finished, or in its place.
    let unfinished = |path: &Path| {
        ["part", "crdownload", "download", "aria2"].iter().any(|ending| {
            let mut name = path.as_os_str().to_owned();
            name.push(".");
            name.push(ending);
            Path::new(&name).exists()
        })
    };
    let mut found = Vec::new();
    let mut loose: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for path in entries.into_iter().filter(|path| !is_hidden(path) && !unfinished(path)) {
        if path.is_dir() || is_zip(&path) {
            found.extend(candidate(&path));
        } else if is_audio(&path) && path.is_file() {
            let name = label(&path);
            let stem = names::stem(&name);
            let numbered = !names::numbers(&name).is_empty() && !stem.is_empty();
            loose.entry(if numbered { stem } else { path.display().to_string() }).or_default().push(path);
        }
    }
    for mut files in loose.into_values() {
        files.sort_by(|a, b| names::natural(&label(a), &label(b)));
        let size = files.iter().filter_map(|path| path.metadata().ok()).map(|meta| meta.len()).sum();
        let first = label(&files[0]);
        let name = if files.len() > 1 { shared_name(&files) } else { names::clean(&first) };
        found.push(Candidate { name, kind: Kind::Files, count: files.len(), sources: files, size });
    }
    found.sort_by(|a, b| names::natural(&a.name, &b.name));
    found
}

/// The part of the names that files have in common, for the folder they are put into
fn shared_name(files: &[PathBuf]) -> String {
    let first = label(&files[0]);
    let common = files.iter().fold(first.as_str(), |common, file| {
        let other = label(file);
        let end = common.char_indices().zip(other.chars()).find(|((_, a), b)| a != b).map_or(common.len().min(other.len()), |((at, _), _)| at);
        common.get(..end).unwrap_or_default()
    });
    let trimmed = common.trim_end_matches(|c: char| c.is_ascii_digit() || " -_.([#".contains(c));
    let name = names::clean(trimmed);
    if name.chars().filter(|c| c.is_alphabetic()).count() >= 3 {
        return name;
    }
    let name = names::clean(names::strip_number(&first));
    if name.is_empty() { first } else { name }
}

/// Reports bytes that are done, and stops the work when it is cancelled.
pub struct Work<'a> {
    pub cancel: &'a AtomicBool,
    pub progress: &'a mut dyn FnMut(u64),
}

impl Work<'_> {
    fn step(&mut self, bytes: u64) -> Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        (self.progress)(bytes);
        Ok(())
    }
}

/// A name for a file or folder without characters that memory cards cannot store
fn safe_name(name: &str) -> String {
    let name: String = name.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let mut name = name.trim().trim_start_matches('.').trim_end_matches(['.', ' ']).to_owned();
    while name.len() > 200 {
        name.pop();
    }
    if name.is_empty() { "Audiobook".into() } else { name }
}

/// A path that does not exist yet: `Rain`, `Rain (2)`, and so on
fn free_path(folder: &Path, name: &str) -> PathBuf {
    let path = Path::new(name);
    let (stem, ext) = match path.extension() {
        Some(ext) if is_audio(path) => (label(path), format!(".{}", ext.to_string_lossy())),
        _ => (name.to_owned(), String::new()),
    };
    let names = (1..).map(|count| if count == 1 { format!("{stem}{ext}") } else { format!("{stem} ({count}){ext}") });
    names.map(|name| folder.join(name)).find(|path| path.symlink_metadata().is_err()).unwrap_or_default()
}

/// Moves into a new name, and takes the next one if somebody was faster.
fn settle(from: &Path, folder: &Path, name: &str) -> Result<PathBuf> {
    for _ in 0..50 {
        let to = free_path(folder, name);
        match rename_new(from, &to) {
            Ok(()) => return Ok(to),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err.into()),
        }
    }
    Err(Error::Io("no free name".into()))
}

/// A hidden folder beside the books that is removed again, whatever happens
struct Temporary(PathBuf);

impl Temporary {
    fn new(root: &Path) -> Result<Self> {
        fs::create_dir_all(root)?;
        for count in 0..1000 {
            let path = root.join(format!("{TEMPORARY}{}-{count}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err.into()),
            }
        }
        Err(Error::Io("no free name".into()))
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Removes what an import left behind when the program or the tablet stopped. The sources are still there then.
pub fn clean_up(root: &Path) {
    let own = format!("{TEMPORARY}{}-", std::process::id());
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(rest) = name.strip_prefix(TEMPORARY)
            && !name.starts_with(&own)
            && let Some((pid, _)) = rest.split_once('-')
            // Another window may be busy with it.
            && !Path::new("/proc").join(pid).exists()
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// Adds one candidate to the library folder. Returns where it is now.
pub fn import(candidate: &Candidate, root: &Path, keep: bool, work: &mut Work) -> Result<PathBuf> {
    fs::create_dir_all(root)?;
    if candidate.kind == Kind::Zip {
        let source = &candidate.sources[0];
        let place = unpack(source, root, work)?;
        if !keep {
            fs::remove_file(source)?;
        }
        return Ok(place);
    }
    if candidate.kind == Kind::Folder && candidate.sources.iter().any(|source| root.starts_with(source)) {
        return Err(Error::Io("the library is inside this folder".into()));
    }
    // A single file or folder keeps its own name. Several files get a folder.
    let single = candidate.sources.len() == 1;
    let temporary = Temporary::new(root)?;
    let mut moved = Vec::new();
    let mut to_delete = Vec::new();
    let result = (|| {
        for source in &candidate.sources {
            let name = source.file_name().ok_or(Error::NoAudio)?;
            let to = temporary.0.join(name);
            if !keep {
                match rename_new(source, &to) {
                    Ok(()) => {
                        moved.push((source.clone(), to.clone()));
                        work.step(source_size(&to))?;
                        continue;
                    }
                    Err(err) if err.kind() == io::ErrorKind::CrossesDevices => {}
                    Err(err) => return Err(err.into()),
                }
            }
            check_space(root, source_size(source))?;
            copy(source, &to, work, 0)?;
            to_delete.push((source.clone(), to));
        }
        // Every copy is complete and on the disk before the first source goes.
        if !to_delete.is_empty() {
            sync(root);
        }
        if single {
            let name = safe_name(&candidate.sources[0].file_name().unwrap_or_default().to_string_lossy());
            settle(&temporary.0.join(candidate.sources[0].file_name().unwrap_or_default()), root, &name)
        } else {
            settle(&temporary.0, root, &safe_name(&candidate.name))
        }
    })();
    match result {
        Ok(place) => {
            if !keep {
                for (source, _) in to_delete {
                    remove(&source)?;
                }
            }
            Ok(place)
        }
        Err(err) => {
            // Put back what was moved already.
            for (source, to) in moved.into_iter().rev() {
                if let Err(err) = rename_new(&to, &source) {
                    tracing::error!("{} could not be put back: {err}", source.display());
                    // It must not be deleted with the temporary folder.
                    let _ = settle(&to, root, &safe_name(&source.file_name().unwrap_or_default().to_string_lossy()));
                }
            }
            Err(err)
        }
    }
}

fn source_size(path: &Path) -> u64 {
    path.symlink_metadata().map_or(0, |meta| if meta.is_dir() { folder_size(path, 0) } else { meta.len() })
}

fn remove(path: &Path) -> io::Result<()> {
    if path.symlink_metadata()?.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) }
}

fn sync(root: &Path) {
    if let Ok(folder) = File::open(root) {
        let _ = folder.sync_all();
    }
}

fn check_space(root: &Path, needed: u64) -> Result<()> {
    let free = paths::free_space(root).unwrap_or(u64::MAX).saturating_sub(RESERVE);
    if needed > free { Err(Error::NoSpace { needed, free }) } else { Ok(()) }
}

/// Copies a file or folder and compares the result with the source.
fn copy(from: &Path, to: &Path, work: &mut Work, depth: u32) -> Result<()> {
    let meta = from.symlink_metadata()?;
    if meta.is_dir() {
        if depth > 32 {
            return Err(Error::Io("the folders are nested too deeply".into()));
        }
        fs::create_dir(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy(&entry.path(), &to.join(entry.file_name()), work, depth + 1)?;
        }
        return Ok(());
    }
    // A link could point anywhere. If it stands for a file, the content is copied.
    if !from.metadata()?.is_file() {
        return Ok(());
    }
    let mut source = File::open(from)?;
    let mut target = OpenOptions::new().read(true).write(true).create_new(true).open(to)?;
    let mut buffer = vec![0; BUFFER];
    let mut hash = Hash::default();
    loop {
        let count = source.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.add(&buffer[..count]);
        target.write_all(&buffer[..count])?;
        work.step(count as u64)?;
    }
    if let Ok(time) = meta.modified() {
        let _ = target.set_modified(time);
    }
    verify(target, &hash, &mut buffer)
}

/// Reads a file back from the disk, not from memory, and compares it with what was written.
fn verify(file: File, hash: &Hash, buffer: &mut [u8]) -> Result<()> {
    use std::io::{Seek, SeekFrom};
    let mut file = file;
    file.sync_all()?;
    let _ = rustix::fs::fadvise(&file, 0, None, rustix::fs::Advice::DontNeed);
    file.seek(SeekFrom::Start(0))?;
    let mut found = Hash::default();
    loop {
        match file.read(buffer)? {
            0 => break,
            count => found.add(&buffer[..count]),
        }
    }
    if found == *hash { Ok(()) } else { Err(Error::NotTheSame) }
}

/// Finds copies that differ. It works on whole words, because FNV over bytes is slow for gigabytes.
#[derive(Debug, Default, PartialEq, Eq)]
struct Hash {
    length: u64,
    state: u64,
    rest: Vec<u8>,
}

impl Hash {
    fn word(&mut self, word: u64) {
        self.state = (self.state ^ word).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29);
    }

    fn add(&mut self, mut bytes: &[u8]) {
        self.length += bytes.len() as u64;
        if !self.rest.is_empty() {
            let take = (8 - self.rest.len()).min(bytes.len());
            self.rest.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
            if self.rest.len() < 8 {
                return;
            }
            let word = self.rest.iter().rev().fold(0, |word, byte| word << 8 | u64::from(*byte));
            self.word(word);
            self.rest.clear();
        }
        let mut words = bytes.chunks_exact(8);
        for word in &mut words {
            self.word(word.iter().rev().fold(0, |word, byte| word << 8 | u64::from(*byte)));
        }
        self.rest.extend_from_slice(words.remainder());
    }
}

/// Unpacks sound and pictures of an archive into a new folder.
fn unpack(source: &Path, root: &Path, work: &mut Work) -> Result<PathBuf> {
    let (claimed, _) = look_into(source)?;
    check_space(root, claimed)?;
    // What the table of contents says may be a lie, so the bytes that come out are counted as well.
    let mut left = paths::free_space(root).unwrap_or(u64::MAX).saturating_sub(RESERVE).min(claimed.saturating_add(1 << 20));
    let mut archive = zip::ZipArchive::new(io::BufReader::new(File::open(source)?))?;
    let temporary = Temporary::new(root)?;
    let folder = temporary.0.join("book");
    fs::create_dir(&folder)?;
    let mut buffer = vec![0; BUFFER];
    for at in 0..archive.len() {
        let (name, wanted) = {
            let entry = archive.by_index_raw(at)?;
            let Some(name) = entry.enclosed_name() else {
                tracing::warn!("{}: an entry points outside of the archive", source.display());
                continue;
            };
            let wanted = entry.is_file() && !entry.is_symlink() && is_wanted(&name);
            if wanted && entry.encrypted() {
                return Err(Error::Password);
            }
            (name, wanted)
        };
        if !wanted {
            continue;
        }
        let parts: Vec<String> = name
            .components()
            .filter_map(|part| match part {
                Component::Normal(part) => Some(safe_name(&part.to_string_lossy())),
                _ => None,
            })
            .collect();
        let [folders @ .., file] = &parts[..] else { continue };
        if folders.len() > 12 {
            return Err(Error::BadArchive("the folders are nested too deeply".into()));
        }
        let place = folders.iter().fold(folder.clone(), |path, part| path.join(part));
        fs::create_dir_all(&place)?;
        let to = free_path(&place, file);
        let mut target = OpenOptions::new().read(true).write(true).create_new(true).open(&to)?;
        let mut entry = archive.by_index(at)?;
        let mut hash = Hash::default();
        loop {
            // The library compares the checksum of the archive when the entry ends.
            let count = entry.read(&mut buffer).map_err(|err| Error::BadArchive(err.to_string()))?;
            if count == 0 {
                break;
            }
            left = left.checked_sub(count as u64).ok_or_else(|| Error::BadArchive("it is larger than it says".into()))?;
            hash.add(&buffer[..count]);
            target.write_all(&buffer[..count])?;
            work.step(count as u64)?;
        }
        verify(target, &hash, &mut buffer)?;
    }
    sync(root);
    // An archive with a single folder in it does not need another one around it.
    let mut inner = folder;
    let mut name = label(source);
    while let Ok([Ok(only)]) = <[_; 1]>::try_from(fs::read_dir(&inner)?.take(2).collect::<Vec<_>>()) {
        if !only.path().is_dir() || names::disc(&only.file_name().to_string_lossy()).is_some() {
            break;
        }
        inner = only.path();
        name = only.file_name().to_string_lossy().into_owned();
    }
    settle(&inner, root, &safe_name(&name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::tests::data;
    use zip::write::SimpleFileOptions;

    fn go(candidate: &Candidate, root: &Path, keep: bool) -> Result<PathBuf> {
        import(candidate, root, keep, &mut Work { cancel: &AtomicBool::new(false), progress: &mut |_| {} })
    }

    fn archive(path: &Path, entries: &[(&str, &[u8])]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, content) in entries {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(content).unwrap();
        }
        zip.finish().unwrap();
    }

    fn list(root: &Path) -> Vec<String> {
        fn visit(root: &Path, folder: &Path, list: &mut Vec<String>) {
            for entry in fs::read_dir(folder).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() { visit(root, &path, list) } else { list.push(path.strip_prefix(root).unwrap().display().to_string()) }
            }
        }
        let mut found = Vec::new();
        visit(root, root, &mut found);
        found.sort();
        found
    }

    #[test]
    fn downloads_are_found_and_grouped() {
        let dir = tempfile::tempdir().unwrap();
        let put = |name: &str, content: &[u8]| {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        };
        for name in ["long_rain_01.mp3", "long_rain_02.mp3", "long_rain_10.mp3", "Fog.m4b", "Folder/Snow (Unabridged)/1.mp3", "invoice.pdf", "photos/1.jpg", "half.m4b", "half.m4b.part"] {
            put(name, b"xx");
        }
        archive(&dir.path().join("Hail.zip"), &[("Hail/1.mp3", b"aaa"), ("Hail/readme.txt", b"bbbb")]);
        archive(&dir.path().join("work.zip"), &[("report.doc", b"aaa")]);
        let found: Vec<_> = candidates(dir.path()).into_iter().map(|found| (found.name, found.kind, found.count, found.size)).collect();
        let expect = |name: &str, kind, count, size| (name.to_owned(), kind, count, size);
        assert_eq!(found, [expect("Fog", Kind::Files, 1, 2), expect("Folder", Kind::Folder, 1, 2), expect("Hail", Kind::Zip, 1, 3), expect("long rain", Kind::Files, 3, 6)]);
        let root = dir.path().join("Audiobooks");
        go(&candidates(dir.path())[3], &root, false).unwrap();
        assert_eq!(list(&root), ["long rain/long_rain_01.mp3", "long rain/long_rain_02.mp3", "long rain/long_rain_10.mp3"]);
        assert!(!dir.path().join("long_rain_01.mp3").exists());
    }

    #[test]
    fn nothing_is_overwritten_and_copies_can_be_kept() {
        let dir = tempfile::tempdir().unwrap();
        let (root, source) = (dir.path().join("books"), dir.path().join("Rain.m4b"));
        fs::copy(data("chapters.m4b"), &source).unwrap();
        fs::create_dir(&root).unwrap();
        fs::write(root.join("Rain.m4b"), b"old").unwrap();
        let found = candidate(&source).unwrap();
        assert_eq!(go(&found, &root, true).unwrap(), root.join("Rain (2).m4b"));
        assert!(source.exists());
        assert_eq!(go(&found, &root, false).unwrap(), root.join("Rain (3).m4b"));
        assert!(!source.exists());
        assert_eq!(fs::read(root.join("Rain.m4b")).unwrap(), b"old");
        assert_eq!(fs::read(root.join("Rain (2).m4b")).unwrap(), fs::read(data("chapters.m4b")).unwrap());
        assert_eq!(list(&root).len(), 3);
    }

    #[test]
    fn a_cancelled_import_leaves_everything_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("books");
        for name in ["a1.mp3", "a2.mp3"] {
            fs::write(dir.path().join(name), b"x").unwrap();
        }
        let found = Candidate { name: "a".into(), kind: Kind::Files, sources: vec![dir.path().join("a1.mp3"), dir.path().join("a2.mp3")], size: 2, count: 2 };
        for keep in [true, false] {
            let cancel = AtomicBool::new(true);
            let result = import(&found, &root, keep, &mut Work { cancel: &cancel, progress: &mut |_| {} });
            assert_eq!(result, Err(Error::Cancelled));
            assert_eq!(list(dir.path()), ["a1.mp3", "a2.mp3"]);
        }
        // The second file is not there.
        fs::remove_file(dir.path().join("a2.mp3")).unwrap();
        assert!(go(&found, &root, false).is_err());
        assert_eq!(list(dir.path()), ["a1.mp3"]);
    }

    #[test]
    fn archives_cannot_leave_their_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (root, source) = (dir.path().join("books"), dir.path().join("evil.zip"));
        archive(&source, &[("../../out.mp3", b"1"), ("/tmp/abs.mp3", b"2"), ("ok/../../up.mp3", b"3"), ("book/in.mp3", b"4"), ("book/run.sh", b"5"), ("book/cover.jpg", b"6")]);
        go(&candidate(&source).unwrap(), &root, false).unwrap();
        assert!(!source.exists());
        assert!(!dir.path().join("out.mp3").exists() && !dir.path().join("up.mp3").exists() && !Path::new("/tmp/abs.mp3").exists());
        let all = list(&root);
        assert!(all.iter().any(|path| path.ends_with("in.mp3")) && !all.iter().any(|path| path.ends_with("run.sh")), "{all:?}");
    }

    #[test]
    fn a_single_folder_is_not_wrapped_again() {
        let dir = tempfile::tempdir().unwrap();
        let (root, source) = (dir.path().join("books"), dir.path().join("download-123.zip"));
        archive(&source, &[("The Long Rain/CD1/1.mp3", b"1"), ("The Long Rain/CD2/1.mp3", b"2")]);
        go(&candidate(&source).unwrap(), &root, true).unwrap();
        assert!(source.exists());
        assert_eq!(list(&root), ["The Long Rain/CD1/1.mp3", "The Long Rain/CD2/1.mp3"]);
    }

    #[test]
    fn damaged_and_lying_archives() {
        let dir = tempfile::tempdir().unwrap();
        let (root, source) = (dir.path().join("books"), dir.path().join("book.zip"));
        archive(&source, &[("a.mp3", &[7; 5000]), ("b.mp3", &[8; 5000])]);
        let good = fs::read(&source).unwrap();
        let whole = |bytes: &[u8]| {
            fs::write(&source, bytes).unwrap();
            let found = Candidate { name: "book".into(), kind: Kind::Zip, sources: vec![source.clone()], size: 0, count: 1 };
            let result = go(&found, &root, false);
            assert!(result.is_ok() || source.exists(), "the source is gone");
            if result.is_err() {
                assert!(!root.exists() || list(&root).is_empty(), "{:?}", list(&root));
            }
            let _ = fs::remove_dir_all(&root);
            result
        };
        assert!(whole(&good).is_ok());
        assert!(whole(&good[..good.len() / 2]).is_err());
        assert!(whole(b"PK\x03\x04 not a zip").is_err());
        // Every byte damaged once
        for at in 0..good.len() {
            let mut bytes = good.clone();
            bytes[at] ^= 0x55;
            let _ = whole(&bytes);
        }
        // A size of ten bytes in both headers, and five thousand come out
        let mut bytes = good;
        let size = 5000_u32.to_le_bytes();
        while let Some(at) = bytes.windows(4).position(|window| window == size) {
            bytes[at..at + 4].copy_from_slice(&10_u32.to_le_bytes());
        }
        assert!(whole(&bytes).is_err() || !root.exists());
    }
}
