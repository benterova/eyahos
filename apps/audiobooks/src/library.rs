// SPDX-License-Identifier: GPL-3.0-only

//! The list of books. It remembers what it has seen, so that only new files are read, and that a folder which is gone for
//! a while, such as a memory card, comes back with everything the user changed.

use crate::group::{self, Item, Meta};
use crate::media::{self, Chapter, FileInfo, Problem};
use crate::paths::{self, Dirs};
use crate::{audio::engine::Part, names};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAX_DEPTH: u32 = 8;
const MAX_FILES: usize = 100_000;

/// What the user wrote instead of what was found. The files are not changed.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct Edit {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub narrator: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct Book {
    /// Names the files for progress, bookmarks and covers. It never changes.
    pub id: String,
    pub root: PathBuf,
    /// Below `root`, in the order in which they are played
    pub files: Vec<PathBuf>,
    pub found: Meta,
    #[serde(skip_serializing_if = "is_default")]
    pub edit: Edit,
    /// The user chose the files, so scanning does not change them.
    #[serde(skip_serializing_if = "is_default")]
    pub manual: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub hidden: bool,
    /// Seconds since 1970
    pub added: u64,
    /// Milliseconds
    pub duration: u64,
    #[serde(skip_serializing_if = "is_default")]
    pub problem: Option<Problem>,
    /// Some of its files are not there now.
    #[serde(skip_serializing_if = "is_default")]
    pub missing: bool,
    /// Changes when the cover may have changed
    #[serde(skip_serializing_if = "is_default")]
    pub cover: u64,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

impl Book {
    fn pick<'a>(edit: Option<&'a String>, found: &'a str) -> &'a str {
        edit.map_or(found, String::as_str)
    }

    #[must_use]
    pub fn title(&self) -> &str {
        Self::pick(self.edit.title.as_ref(), &self.found.title)
    }

    #[must_use]
    pub fn author(&self) -> &str {
        Self::pick(self.edit.author.as_ref(), &self.found.author)
    }

    #[must_use]
    pub fn narrator(&self) -> &str {
        Self::pick(self.edit.narrator.as_ref(), &self.found.narrator)
    }

    #[must_use]
    pub fn series(&self) -> &str {
        Self::pick(self.edit.series.as_ref(), &self.found.series)
    }

    #[must_use]
    pub fn number(&self) -> &str {
        Self::pick(self.edit.number.as_ref(), &self.found.number)
    }

    pub fn paths(&self) -> impl Iterator<Item = PathBuf> + '_ {
        self.files.iter().map(|file| self.root.join(file))
    }

    /// The folder that holds nothing but this book, if there is one
    #[must_use]
    pub fn folder(&self) -> PathBuf {
        let first = self.files.first().and_then(|file| file.parent()).unwrap_or(Path::new(""));
        let common = self.files.iter().fold(first, |common, file| {
            common.ancestors().find(|folder| file.starts_with(folder)).unwrap_or(Path::new(""))
        });
        self.root.join(common)
    }

    /// Whether a word is in one of the texts. `words` is in lower case.
    #[must_use]
    pub fn matches(&self, words: &str) -> bool {
        let all = [self.title(), self.author(), self.narrator(), self.series()].join(" ").to_lowercase();
        words.split_whitespace().all(|word| all.contains(word))
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Library {
    pub books: Vec<Book>,
    pub files: BTreeMap<PathBuf, Arc<FileInfo>>,
}

/// A file on the disk, before it is read
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub path: PathBuf,
    pub size: u64,
    pub modified: u64,
}

/// All audio files below a folder. An error means that the folder is not there.
pub fn walk(root: &Path) -> std::io::Result<Vec<Seen>> {
    fn visit(folder: &Path, depth: u32, found: &mut Vec<Seen>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(folder)?.flatten() {
            let name = entry.file_name();
            // Hidden, or the rest of an import that was interrupted
            if name.to_string_lossy().starts_with('.') || found.len() >= MAX_FILES {
                continue;
            }
            let path = entry.path();
            // Links to folders are not followed, because they may lead in circles.
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                if depth < MAX_DEPTH {
                    let _ = visit(&path, depth + 1, found);
                }
            } else if media::is_audio(&path)
                && let Ok(meta) = path.metadata()
                && meta.is_file()
            {
                found.push(Seen { path, size: meta.len(), modified: media::modified(&meta) });
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    visit(root, 0, &mut found)?;
    found.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(found)
}

/// The result of a search, which does not need the library itself, so that it can take its time
#[derive(Debug, Default)]
pub struct Found {
    /// Folders that are there, and what is in them
    present: HashMap<PathBuf, Vec<Seen>>,
    new: Vec<(PathBuf, Arc<FileInfo>)>,
}

/// Looks for files, and reads those that are new or have changed.
pub fn look(known: &BTreeMap<PathBuf, Arc<FileInfo>>, roots: &[PathBuf], mut progress: impl FnMut(usize, usize) -> bool) -> Found {
    let mut found = Found::default();
    for root in roots {
        match walk(root) {
            Ok(seen) => {
                found.present.insert(root.clone(), seen);
            }
            Err(err) => tracing::info!("{} is not there: {err}", root.display()),
        }
    }
    let is_new = |seen: &&Seen| known.get(&seen.path).is_none_or(|info| info.size != seen.size || info.modified != seen.modified);
    let new: Vec<PathBuf> = found.present.values().flatten().filter(is_new).map(|seen| seen.path.clone()).collect();
    for (at, path) in new.iter().enumerate() {
        if !progress(at, new.len()) {
            break;
        }
        let info = media::read(path);
        found.new.push((path.clone(), Arc::new(info)));
    }
    found
}

impl Library {
    #[must_use]
    pub fn load(dirs: &Dirs) -> Self {
        paths::read_json(&dirs.library()).unwrap_or_default()
    }

    pub fn save(&self, dirs: &Dirs) -> std::io::Result<()> {
        paths::write_json(&dirs.library(), self)
    }

    #[must_use]
    pub fn book(&self, id: &str) -> Option<&Book> {
        self.books.iter().find(|book| book.id == id)
    }

    pub fn book_mut(&mut self, id: &str) -> Option<&mut Book> {
        self.books.iter_mut().find(|book| book.id == id)
    }

    fn items<'a>(&'a self, root: &Path, files: &'a [PathBuf]) -> Vec<Item<'a>> {
        files.iter().filter_map(|file| Some(Item { path: file, info: self.files.get(&root.join(file))? })).collect()
    }

    /// The files of a book for the player
    #[must_use]
    pub fn parts(&self, book: &Book) -> Vec<Part> {
        let info = |path: &PathBuf| self.files.get(path);
        // Damaged files are left out. They would only stop the player.
        let parts = book.paths().filter(|path| info(path).is_some_and(|info| info.problem.is_none()));
        parts.map(|path| Part { duration: info(&path).map_or(0, |info| info.duration), path }).collect()
    }

    #[must_use]
    pub fn chapters(&self, book: &Book) -> Vec<Chapter> {
        let mut items = self.items(&book.root, &book.files);
        items.retain(|item| item.info.problem.is_none());
        group::chapters(&items)
    }

    /// Looks through the folders and brings the list up to date. `progress` gets the number of files that were read, and
    /// how many there are to read. It returns whether to go on.
    pub fn scan(&mut self, roots: &[PathBuf], progress: impl FnMut(usize, usize) -> bool) -> bool {
        let found = look(&self.files, roots, progress);
        self.apply(roots, found)
    }

    /// Sorts what was found into books. Returns whether anything has changed.
    pub fn apply(&mut self, roots: &[PathBuf], found: Found) -> bool {
        let before = self.clone();
        self.files.extend(found.new);
        for root in roots {
            // A memory card that is not mounted leaves an empty folder behind.
            let had = self.books.iter().any(|book| book.root == *root);
            let present = found.present.get(root).filter(|seen| !(seen.is_empty() && had && is_mount_point(root)));
            if let Some(seen) = present {
                self.update(root, seen);
            } else {
                for book in self.books.iter_mut().filter(|book| book.root == *root) {
                    book.missing = true;
                }
            }
        }
        // Books of folders that were removed from the list
        for book in &mut self.books {
            if !roots.contains(&book.root) {
                book.missing = true;
            }
        }
        // What is known about files is kept as long as a book has them.
        let used: HashSet<PathBuf> = self.books.iter().flat_map(Book::paths).collect();
        self.files.retain(|path, _| used.contains(path));
        *self != before
    }

    /// Forgets a book whose files are gone. Returns whether that was possible.
    pub fn forget(&mut self, id: &str) -> bool {
        let before = self.books.len();
        self.books.retain(|book| book.id != id || !book.missing);
        self.books.len() < before
    }

    fn update(&mut self, root: &Path, found: &[Seen]) {
        let there: HashSet<&Path> = found.iter().filter_map(|seen| seen.path.strip_prefix(root).ok()).collect();
        let mut taken: HashSet<PathBuf> = HashSet::new();
        for book in self.books.iter_mut().filter(|book| book.root == root) {
            if book.manual {
                taken.extend(book.files.iter().cloned());
                book.missing = !book.files.iter().all(|file| there.contains(file.as_path()));
            } else {
                // Until its files are found again
                book.missing = true;
            }
        }
        let free: Vec<PathBuf> = there.iter().filter(|path| !taken.contains(**path)).map(|path| path.to_path_buf()).collect();
        let items = self.items(root, &free);
        let groups: Vec<Vec<PathBuf>> = group::group(&items).iter().map(|book| book.iter().map(|at| items[*at].path.to_owned()).collect()).collect();

        for files in groups {
            let at = self.find(root, &files).unwrap_or_else(|| {
                self.books.push(Book { id: self.new_id(root, &files), root: root.to_owned(), added: paths::now(), ..Book::default() });
                self.books.len() - 1
            });
            self.books[at].root = root.to_owned();
            self.books[at].files = files;
            self.books[at].missing = false;
        }
        for at in 0..self.books.len() {
            if self.books[at].root == root && !self.books[at].missing {
                self.refresh(at);
            }
        }
    }

    /// The book that had these files before, or files with the same names and sizes in another place
    fn find(&self, root: &Path, files: &[PathBuf]) -> Option<usize> {
        let set: HashSet<&PathBuf> = files.iter().collect();
        let waiting = || self.books.iter().enumerate().filter(|(_, book)| book.missing && !book.manual);
        let shared = |book: &Book| book.files.iter().filter(|file| set.contains(file)).count();
        let same = waiting().filter(|(_, book)| book.root == root).map(|(at, book)| (shared(book), at)).filter(|(count, _)| *count > 0);
        if let Some((_, at)) = same.max_by_key(|(count, at)| (*count, std::cmp::Reverse(*at))) {
            return Some(at);
        }
        // Moved or renamed. The sizes of audio files are as good as a name.
        let sizes = |root: &Path, files: &[PathBuf]| -> Option<Vec<u64>> {
            files.iter().map(|file| self.files.get(&root.join(file)).map(|info| info.size)).collect()
        };
        let wanted = sizes(root, files)?;
        let still_there = |book: &Book| book.paths().any(|path| path.exists());
        waiting().find(|(_, book)| book.files.len() == files.len() && sizes(&book.root, &book.files).as_ref() == Some(&wanted) && !still_there(book)).map(|(at, _)| at)
    }

    fn new_id(&self, root: &Path, files: &[PathBuf]) -> String {
        let first = files.first().map(|file| root.join(file)).unwrap_or_default();
        let hash = paths::hash(first.as_os_str().as_encoded_bytes());
        (0..).map(|count| format!("{:016x}", hash.wrapping_add(count))).find(|id| self.book(id).is_none()).unwrap_or_default()
    }

    /// Calculates what depends on the files of a book.
    fn refresh(&mut self, at: usize) {
        let book = &self.books[at];
        let items = self.items(&book.root, &book.files);
        let found = group::describe(&items);
        let playable = || items.iter().filter(|item| item.info.problem.is_none());
        let duration = playable().map(|item| item.info.duration).sum();
        let problem = if playable().next().is_some() { None } else { items.iter().find_map(|item| item.info.problem) };
        let mut stamp: Vec<u8> = Vec::new();
        for item in items.iter().take(3) {
            stamp.extend(item.info.size.to_le_bytes());
            stamp.extend(item.info.modified.to_le_bytes());
        }
        stamp.extend(found.title.bytes().chain(found.author.bytes()));
        let book = &mut self.books[at];
        (book.found, book.duration, book.problem) = (found, duration, problem);
        // The chosen cover is part of it, see `cover_changed`.
        if book.cover == 0 || book.cover & 1 == 0 {
            book.cover = paths::hash(&stamp) & !1;
        }
    }

    /// The user chose or removed a cover.
    pub fn cover_changed(&mut self, id: &str, chosen: bool) {
        if let Some(at) = self.books.iter().position(|book| book.id == id) {
            self.books[at].cover = if chosen { paths::now() << 1 | 1 } else { 0 };
            self.refresh(at);
        }
    }

    pub fn edit(&mut self, id: &str, wanted: Meta) {
        let Some(book) = self.book_mut(id) else { return };
        let change = |found: &str, wanted: String| {
            let wanted = wanted.trim().to_owned();
            (wanted != found).then_some(wanted)
        };
        let title = change(&book.found.title, wanted.title).filter(|title| !title.is_empty());
        book.edit = Edit {
            title,
            author: change(&book.found.author, wanted.author),
            narrator: change(&book.found.narrator, wanted.narrator),
            series: change(&book.found.series, wanted.series),
            number: change(&book.found.number, wanted.number),
        };
    }

    /// Makes one book of several, in the order of their names. The first one keeps its progress. Returns its id.
    pub fn merge(&mut self, ids: &[String]) -> Option<String> {
        let mut books: Vec<Book> = ids.iter().filter_map(|id| self.book(id).cloned()).collect();
        let name = |book: &Book| book.files.first().map(|file| file.to_string_lossy().into_owned()).unwrap_or_default();
        books.sort_by(|a, b| names::natural(&name(a), &name(b)));
        let first = books.first()?.clone();
        // Files of another folder cannot be named below this one.
        if books.len() < 2 || books.iter().any(|book| book.root != first.root) {
            return None;
        }
        let at = self.books.iter().position(|book| book.id == first.id)?;
        self.books[at].files = books.iter().flat_map(|book| book.files.iter().cloned()).collect();
        self.books[at].manual = true;
        self.books.retain(|book| book.id == first.id || !ids.contains(&book.id));
        let at = self.books.iter().position(|book| book.id == first.id)?;
        self.refresh(at);
        Some(first.id)
    }

    /// Splits a book before some of its files. The first piece keeps the progress.
    pub fn split(&mut self, id: &str, before: &[usize]) {
        let Some(at) = self.books.iter().position(|book| book.id == id) else { return };
        let files = self.books[at].files.clone();
        let mut cuts: Vec<usize> = before.iter().copied().filter(|cut| (1..files.len()).contains(cut)).collect();
        cuts.sort_unstable();
        cuts.dedup();
        if cuts.is_empty() {
            return;
        }
        let ends = cuts.iter().copied().skip(1).chain([files.len()]);
        let pieces: Vec<Vec<PathBuf>> = cuts.iter().zip(ends).map(|(start, end)| files[*start..end].to_vec()).collect();
        self.books[at].files.truncate(cuts[0]);
        self.books[at].manual = true;
        self.refresh(at);
        let old = self.books[at].clone();
        for (number, files) in pieces.into_iter().enumerate() {
            let id = self.new_id(&old.root, &files);
            self.books.push(Book { id, files, manual: true, root: old.root.clone(), added: old.added, ..Book::default() });
            let new = self.books.len() - 1;
            self.refresh(new);
            // The pieces have the name of the whole unless their tags say otherwise.
            let book = &mut self.books[new];
            if book.found.title == old.found.title {
                book.edit.title = Some(format!("{} ({})", old.title(), number + 2));
            }
        }
    }

    /// Forgets that the user chose the files. The next scan sorts them again.
    pub fn automatic(&mut self, id: &str) {
        if let Some(book) = self.book_mut(id) {
            book.manual = false;
        }
    }
}

fn is_mount_point(path: &Path) -> bool {
    path.starts_with("/media") || path.starts_with("/mnt") || path.starts_with("/run/media")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::tests::data;
    use std::fs;

    fn put(root: &Path, path: &str, from: &str) {
        let to = root.join(path);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(data(from), to).unwrap();
    }

    fn titles(library: &Library) -> Vec<&str> {
        let mut titles: Vec<_> = library.books.iter().filter(|book| !book.missing).map(Book::title).collect();
        titles.sort_unstable();
        titles
    }

    #[test]
    fn a_messy_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Audiobooks");
        put(&root, "garden.m4b", "chapters.m4b");
        put(&root, "Ada Example/The Long Rain/CD1/01 - Chapter 1.mp3", "vbr.mp3");
        put(&root, "Ada Example/The Long Rain/CD1/02 - Chapter 2.mp3", "vbr.mp3");
        put(&root, "Ada Example/The Long Rain/CD2/01 - Chapter 3.mp3", "vbr.mp3");
        fs::write(root.join("Ada Example/The Long Rain/info.nfo"), b"junk").unwrap();
        fs::write(root.join("Ada Example/The Long Rain/visit us.url"), b"junk").unwrap();
        fs::write(root.join("broken.mp3"), b"not music").unwrap();
        fs::write(root.join("bought.aax"), b"locked").unwrap();
        let mut library = Library::default();
        let mut calls = 0;
        assert!(library.scan(&[root.clone()], |_, _| { calls += 1; true }));
        assert_eq!(calls, 6);
        assert_eq!(titles(&library), ["The Long Rain", "The Tone Garden", "bought", "broken"]);
        let book = library.books.iter().find(|book| book.title() == "The Long Rain").unwrap();
        assert_eq!(book.author(), "Ada Example");
        assert_eq!(library.parts(book).len(), 3);
        assert_eq!(library.chapters(book).len(), 3);
        let problem = |title: &str| library.books.iter().find(|book| book.title() == title).unwrap().problem;
        assert_eq!(problem("broken"), Some(Problem::Damaged));
        assert_eq!(problem("bought"), Some(Problem::Protected));
        // Nothing is read twice, and nothing changes.
        assert!(!library.scan(&[root], |_, _| panic!("nothing is new")));
    }

    #[test]
    fn a_folder_that_is_gone_for_a_while() {
        let dir = tempfile::tempdir().unwrap();
        let (root, away) = (dir.path().join("card"), dir.path().join("away"));
        put(&root, "a/1.mp3", "cbr.mp3");
        let mut library = Library::default();
        library.scan(&[root.clone()], |_, _| true);
        let id = library.books[0].id.clone();
        library.edit(&id, Meta { title: "Mine".into(), ..Meta::default() });
        fs::rename(&root, &away).unwrap();
        library.scan(&[root.clone()], |_, _| true);
        assert!(library.books[0].missing);
        fs::rename(&away, &root).unwrap();
        library.scan(&[root.clone()], |_, _| true);
        assert_eq!((library.books.len(), library.books[0].id.as_str(), library.books[0].title()), (1, id.as_str(), "Mine"));
        assert!(!library.books[0].missing);
        // Renamed: it is still the same book.
        fs::rename(root.join("a"), root.join("b")).unwrap();
        library.scan(&[root], |_, _| true);
        assert_eq!((library.books.len(), library.books[0].id.as_str()), (1, id.as_str()));
        assert_eq!(library.books[0].files, [PathBuf::from("b/1.mp3")]);
    }

    #[test]
    fn merging_and_splitting_survive_a_scan() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_owned();
        put(&root, "x/1.mp3", "vbr.mp3");
        put(&root, "x/2.mp3", "vbr.mp3");
        put(&root, "x/3.mp3", "vbr.mp3");
        put(&root, "y/4.mp3", "vbr.mp3");
        let mut library = Library::default();
        library.scan(&[root.clone()], |_, _| true);
        assert_eq!(library.books.len(), 2);
        let ids: Vec<String> = library.books.iter().map(|book| book.id.clone()).collect();
        let one = library.merge(&ids).unwrap();
        assert_eq!(library.books.len(), 1);
        library.scan(&[root.clone()], |_, _| true);
        assert_eq!(library.books.len(), 1);
        assert_eq!(library.books[0].files.len(), 4);
        library.split(&one, &[1, 3]);
        library.scan(&[root.clone()], |_, _| true);
        let lengths: Vec<_> = library.books.iter().map(|book| book.files.len()).collect();
        assert_eq!(lengths, [1, 2, 1]);
        for book in library.books.clone() {
            library.automatic(&book.id);
        }
        library.scan(&[root], |_, _| true);
        let mut lengths: Vec<_> = library.books.iter().filter(|book| !book.missing).map(|book| book.files.len()).collect();
        lengths.sort_unstable();
        assert_eq!(lengths, [1, 3]);
    }

    #[test]
    fn it_is_the_same_after_loading() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::below(dir.path());
        put(dir.path(), "books/garden.m4b", "chapters.m4b");
        let mut library = Library::default();
        library.scan(&[dir.path().join("books")], |_, _| true);
        library.save(&dirs).unwrap();
        assert_eq!(Library::load(&dirs), library);
    }
}
