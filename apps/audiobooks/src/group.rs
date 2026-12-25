// SPDX-License-Identifier: GPL-3.0-only

//! Decides which files are one book, in which order, and what the book is called.

use crate::media::{Chapter, FileInfo, extension};
use crate::names;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// A file with its path below the folder of the library
#[derive(Clone, Copy, Debug)]
pub struct Item<'a> {
    pub path: &'a Path,
    pub info: &'a FileInfo,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct Meta {
    pub title: String,
    pub author: String,
    pub narrator: String,
    pub series: String,
    pub number: String,
}

fn name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The folder that stands for the book, and the number of the disc if the file is in a folder for one.
fn container(path: &Path) -> (PathBuf, Option<u32>, String) {
    let folder = path.parent().unwrap_or(Path::new(""));
    let folder_name = name(folder);
    let above = folder.parent().unwrap_or(Path::new(""));
    if let Some(number) = names::disc(&folder_name) {
        // Folders for discs directly in the library have no folder for the book around them. They are taken as one book.
        return (above.to_owned(), Some(number), if above == Path::new("") { "discs".into() } else { String::new() });
    }
    if let Some((title, number)) = names::split_disc(&folder_name) {
        return (above.to_owned(), Some(number), names::fold(title));
    }
    (folder.to_owned(), None, String::new())
}

/// The album without the number of a disc
fn album(info: &FileInfo) -> Option<String> {
    let album = info.album.as_deref()?;
    let album = names::split_disc(album).map_or(album, |(title, _)| title);
    Some(names::fold(album)).filter(|album| !album.is_empty())
}

/// Files that are whole books most of the time, not chapters
fn is_whole(item: &Item) -> bool {
    matches!(extension(item.path).as_str(), "m4b" | "aax" | "aaxc" | "aa") || (item.info.chapters.len() > 2 && item.info.duration > 40 * 60_000)
}

/// Sorts all files of a library into books, each one in the order in which it is played. The result contains indexes.
#[must_use]
pub fn group(items: &[Item]) -> Vec<Vec<usize>> {
    let mut folders: BTreeMap<(PathBuf, String), Vec<usize>> = BTreeMap::new();
    let mut discs = vec![None; items.len()];
    for (at, item) in items.iter().enumerate() {
        let (folder, disc, key) = container(item.path);
        discs[at] = disc;
        folders.entry((folder, key)).or_default().push(at);
    }
    let parents: HashSet<PathBuf> = folders.keys().filter_map(|(folder, _)| folder.parent().map(Path::to_path_buf)).collect();
    let mut books = Vec::new();
    for ((folder, key), files) in folders {
        // In the folder of the library, or of an author, files that have nothing in common are books of their own.
        let is_loose = key.is_empty() && (folder == Path::new("") || parents.contains(&folder));
        books.extend(split(items, files, is_loose));
    }
    for book in &mut books {
        sort(items, &discs, book);
    }
    books
}

fn split(items: &[Item], files: Vec<usize>, is_loose: bool) -> Vec<Vec<usize>> {
    if files.len() < 2 {
        return vec![files];
    }
    let mut books: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let (whole, parts): (Vec<_>, Vec<_>) = files.into_iter().partition(|at| is_whole(&items[*at]));
    for at in whole {
        let item = &items[at];
        let file = stem(item.path);
        // `Title Part 1.m4b` and `Title Part 2.m4b`, or two files with the same album
        let key = match (names::split_disc(&file), album(item.info)) {
            (Some((title, _)), _) => format!("part {}", names::fold(title)),
            (None, Some(album)) => format!("album {album}"),
            // `1.m4b` and `2.m4b` in a folder are not titles.
            (None, None) if !is_loose && names::stem(&file).is_empty() => "numbers".into(),
            (None, None) => format!("file {}", item.path.display()),
        };
        books.entry(key).or_default().push(at);
    }

    let albums: HashSet<_> = parts.iter().filter_map(|at| album(items[*at].info)).collect();
    let with_album = parts.iter().filter(|at| album(items[**at].info).is_some()).count();
    // Some files carry the title of the chapter as album. That is no reason to make a book of each chapter.
    let albums_mean_books = albums.len() > 1 && with_album == parts.len() && albums.len() * 2 <= parts.len();
    if !is_loose {
        for at in parts {
            let key = album(items[at].info).filter(|_| albums_mean_books).unwrap_or_default();
            books.entry(format!("folder {key}")).or_default().push(at);
        }
        return books.into_values().collect();
    }

    let mut stems: BTreeMap<String, usize> = BTreeMap::new();
    for at in &parts {
        *stems.entry(names::stem(&stem(items[*at].path))).or_default() += 1;
    }
    for at in parts {
        let item = &items[at];
        let file = stem(item.path);
        let stem = names::stem(&file);
        let numbered = !names::numbers(&file).is_empty() || item.info.track.is_some();
        let key = match album(item.info) {
            Some(album) => format!("album {album} {}", names::fold(item.info.author.as_deref().unwrap_or_default())),
            None if numbered && stems.get(&stem).is_some_and(|count| *count > 1) => format!("stem {stem}"),
            None => format!("file {}", item.path.display()),
        };
        books.entry(key).or_default().push(at);
    }
    books.into_values().collect()
}

fn sort(items: &[Item], discs: &[Option<u32>], book: &mut [usize]) {
    let names_of = |at: &usize| stem(items[*at].path);
    let differ = |values: Vec<Option<(u32, Vec<u64>)>>| {
        let count = values.len();
        let values: HashSet<_> = values.into_iter().flatten().collect();
        values.len() == count
    };
    let disc = |at: &usize| discs[*at].or(items[*at].info.disc).unwrap_or(0);
    let numbered = differ(book.iter().map(|at| Some((disc(at), names::numbers(&names_of(at)))).filter(|(_, numbers)| !numbers.is_empty())).collect());
    let tracks = differ(book.iter().map(|at| items[*at].info.track.map(|track| (disc(at), vec![track.into()]))).collect());
    // Names that count are right more often than tags. Without numbers in them, the tags know better than the alphabet.
    let by_track = tracks && !numbered;
    book.sort_by(|a, b| {
        let order = disc(a).cmp(&disc(b));
        let order = if by_track { order.then(items[*a].info.track.cmp(&items[*b].info.track)) } else { order };
        order.then_with(|| names::natural(&items[*a].path.to_string_lossy(), &items[*b].path.to_string_lossy()))
    });
}

/// The value that all files have in common, or at least most of them
fn common<'a>(book: &[Item<'a>], get: impl Fn(&'a FileInfo) -> Option<&'a String>) -> Option<&'a str> {
    let mut counts: BTreeMap<String, (usize, &str)> = BTreeMap::new();
    for item in book {
        if let Some(value) = get(item.info) {
            counts.entry(names::fold(value)).or_insert((0, value)).0 += 1;
        }
    }
    let (count, value) = counts.into_values().max_by_key(|(count, _)| *count)?;
    (count * 2 > book.len()).then_some(value)
}

/// Names a book after its tags, its folders and its files, in this order.
#[must_use]
pub fn describe(book: &[Item]) -> Meta {
    let Some(first) = book.first() else {
        return Meta::default();
    };
    // The folders above the book, without those of discs
    let mut folders: Vec<String> = first.path.parent().into_iter().flat_map(Path::iter).map(|part| part.to_string_lossy().into_owned()).collect();
    if folders.last().is_some_and(|folder| names::disc(folder).is_some()) {
        folders.pop();
    } else if let Some(last) = folders.last_mut()
        && let Some((title, _)) = names::split_disc(last)
    {
        *last = title.to_owned();
    }
    let file = stem(first.path);
    let author_tag = common(book, |info| info.author.as_ref());
    let album = common(book, |info| info.album.as_ref()).map(|album| names::split_disc(album).map_or(album, |(title, _)| title));
    let title_tag = if book.len() == 1 { first.info.title.as_deref() } else { None };

    // A file in a folder of its own shares the name with it. Files beside other books have only their own name.
    let own_folder = folders.last().filter(|folder| {
        let same = names::fold(folder);
        // `01.mp3` is not the name of a book.
        let no_name = names::is_filler(names::strip_number(&file)) || !file.chars().any(char::is_alphabetic);
        no_name || book.len() > 1 || is_similar(&same, &file) || album.or(title_tag).is_some_and(|title| is_similar(&same, title)) || folders.len() > 2
    });
    let base = own_folder.cloned();
    let has_folder = base.is_some();
    if has_folder {
        folders.pop();
    }
    let base = base.unwrap_or_else(|| names::split_disc(&file).map_or(file.clone(), |(title, _)| title.to_owned()));
    // Files that lie loose and count: `long rain 01`
    let base = if book.len() > 1 && !has_folder { base.trim_end_matches(|c: char| c.is_ascii_digit() || " -_.".contains(c)).to_owned() } else { base };
    let named = names::parse(&base, author_tag.or(folders.first().map(String::as_str)));

    let mut meta = Meta::default();
    let title = album.or(title_tag).map(names::clean).filter(|title| !names::is_filler(title));
    // Several files may name only their number in the title of a book. Then the folder knows more.
    meta.title = title.unwrap_or_else(|| if named.title.is_empty() { names::clean(&base) } else { named.title.clone() });
    meta.author = author_tag.map(str::to_owned).or(named.author).or_else(|| folders.first().map(|folder| names::clean(folder))).unwrap_or_default();
    meta.narrator = common(book, |info| info.narrator.as_ref()).filter(|narrator| names::fold(narrator) != names::fold(&meta.author)).unwrap_or_default().to_owned();
    let series_folder = (folders.len() > 1).then(|| folders.last().cloned()).flatten();
    if let Some(series) = common(book, |info| info.series.as_ref()) {
        series.clone_into(&mut meta.series);
        meta.number = first.info.series_number.clone().unwrap_or_default();
    } else if let Some(series) = named.series.or(series_folder) {
        meta.series = names::clean(&series);
        meta.number = named.number.unwrap_or_default();
    }
    if names::fold(&meta.series) == names::fold(&meta.title) || names::fold(&meta.series) == names::fold(&meta.author) {
        meta.series.clear();
        meta.number.clear();
    }
    // `Tales of Rain, Book 2` as the only thing that is known
    if meta.title.is_empty() {
        meta.title = names::clean(&file);
    }
    meta
}

fn is_similar(folded: &str, other: &str) -> bool {
    let other = names::fold(other);
    !other.is_empty() && !folded.is_empty() && (folded.contains(&other) || other.contains(folded))
}

/// The chapters of the whole book: those in the files, or the files themselves
#[must_use]
pub fn chapters(book: &[Item]) -> Vec<Chapter> {
    let mut chapters = Vec::new();
    let mut start = 0;
    let titles: Vec<Option<&str>> = book.iter().map(|item| item.info.title.as_deref()).collect();
    let different: HashSet<_> = titles.iter().flatten().collect();
    // Every file may have the title of the book.
    let useful = different.len() * 2 > book.len();
    let stems: HashSet<_> = book.iter().map(|item| names::stem(&stem(item.path))).collect();
    let tell = stems.len() * 2 > book.len();
    for (at, (item, title)) in book.iter().zip(titles).enumerate() {
        let inner = &item.info.chapters;
        if inner.len() > 1 || (book.len() == 1 && !inner.is_empty()) {
            chapters.extend(inner.iter().map(|chapter| Chapter { title: chapter.title.clone(), start: start + chapter.start }));
        } else {
            let file = stem(item.path);
            let title = match title {
                Some(title) if useful => names::strip_number(title).to_owned(),
                // The name of the file, if it says more than a number
                _ if tell && book.len() > 1 => names::clean(names::strip_number(&file)),
                _ => String::new(),
            };
            chapters.push(Chapter { title, start });
        }
        start += item.info.duration;
        if at > 20_000 {
            break;
        }
    }
    for chapter in &mut chapters {
        // Empty titles are numbered where they are shown, in the language of the user.
        if chapter.title.chars().all(|c| c.is_ascii_digit() || c.is_whitespace()) {
            chapter.title.clear();
        }
    }
    chapters
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(minutes: u64) -> FileInfo {
        FileInfo { duration: minutes * 60_000, ..FileInfo::default() }
    }

    fn tagged(album: &str, title: &str, track: u32) -> FileInfo {
        let some = |text: &str| (!text.is_empty()).then(|| text.to_owned());
        FileInfo { album: some(album), title: some(title), track: Some(track).filter(|track| *track > 0), ..info(20) }
    }

    /// Books as lists of paths
    fn books(files: &[(&str, FileInfo)]) -> Vec<Vec<String>> {
        let items: Vec<_> = files.iter().map(|(path, info)| Item { path: Path::new(path), info }).collect();
        let mut books: Vec<Vec<String>> = group(&items).into_iter().map(|book| book.into_iter().map(|at| files[at].0.to_owned()).collect()).collect();
        books.sort();
        books
    }

    fn meta(files: &[(&str, FileInfo)]) -> Meta {
        let items: Vec<_> = files.iter().map(|(path, info)| Item { path: Path::new(path), info }).collect();
        describe(&items)
    }

    #[test]
    fn a_folder_of_numbered_files() {
        let files = ["Rain/10 - Chapter 10.mp3", "Rain/2 - Chapter 2.mp3", "Rain/1 - Chapter 1.mp3"].map(|path| (path, info(10)));
        assert_eq!(books(&files), [["Rain/1 - Chapter 1.mp3", "Rain/2 - Chapter 2.mp3", "Rain/10 - Chapter 10.mp3"]]);
    }

    #[test]
    fn folders_of_discs_are_one_book() {
        let files = ["Ada/Rain/CD2/01.mp3", "Ada/Rain/CD1/02.mp3", "Ada/Rain/CD1/01.mp3", "Ada/Rain/CD10/01.mp3"].map(|path| (path, info(10)));
        assert_eq!(books(&files), [["Ada/Rain/CD1/01.mp3", "Ada/Rain/CD1/02.mp3", "Ada/Rain/CD2/01.mp3", "Ada/Rain/CD10/01.mp3"]]);
        let files = ["Rain - Disc 2/01.mp3", "Rain - Disc 1/01.mp3", "Fog - Disc 1/01.mp3"].map(|path| (path, info(10)));
        assert_eq!(books(&files), [vec!["Fog - Disc 1/01.mp3"], vec!["Rain - Disc 1/01.mp3", "Rain - Disc 2/01.mp3"]]);
        assert_eq!(meta(&[files[0].clone()]).title, "Rain");
    }

    #[test]
    fn single_books_side_by_side() {
        let files = [("Rain.m4b", info(600)), ("Fog.m4b", info(600)), ("Ada Example/Snow.m4b", info(600)), ("Ada Example/Hail.m4b", info(600))];
        assert_eq!(books(&files).len(), 4);
        assert_eq!(meta(&files[2..3]), Meta { title: "Snow".into(), author: "Ada Example".into(), ..Meta::default() });
        // Two halves
        let files = [("Rain Part 2.m4b", info(600)), ("Rain Part 1.m4b", info(600)), ("Fog.m4b", info(600))];
        assert_eq!(books(&files), [vec!["Fog.m4b"], vec!["Rain Part 1.m4b", "Rain Part 2.m4b"]]);
    }

    #[test]
    fn loose_files_are_sorted_by_album_or_name() {
        let files = [
            ("a1.mp3", tagged("Rain", "", 1)),
            ("b7.mp3", tagged("Rain", "", 2)),
            ("fog_01.mp3", info(9)),
            ("fog_02.mp3", info(9)),
            ("Something Else.mp3", info(500)),
        ];
        assert_eq!(books(&files), [vec!["Something Else.mp3"], vec!["a1.mp3", "b7.mp3"], vec!["fog_01.mp3", "fog_02.mp3"]]);
        assert_eq!(meta(&files[2..4]).title, "fog");
    }

    #[test]
    fn wrong_tags_do_not_tear_a_book_apart() {
        // The title of the chapter as album
        let files = [
            ("Rain/01.mp3", tagged("Chapter 1", "", 0)),
            ("Rain/02.mp3", tagged("Chapter 2", "", 0)),
            ("Rain/03.mp3", tagged("Chapter 3", "", 0)),
            ("Rain/04.mp3", info(9)),
        ];
        assert_eq!(books(&files).len(), 1);
        assert_eq!(meta(&files).title, "Rain");
        // Two real books in one folder
        let files = [("x/1.mp3", tagged("Rain", "", 1)), ("x/2.mp3", tagged("Rain", "", 2)), ("x/3.mp3", tagged("Fog", "", 1)), ("x/4.mp3", tagged("Fog", "", 2))];
        assert_eq!(books(&files).len(), 2);
    }

    #[test]
    fn tags_give_the_order_when_names_do_not() {
        let files = [("Rain/Epilogue.mp3", tagged("Rain", "", 3)), ("Rain/Prologue.mp3", tagged("Rain", "", 1)), ("Rain/The Door.mp3", tagged("Rain", "", 2))];
        assert_eq!(books(&files), [["Rain/Prologue.mp3", "Rain/The Door.mp3", "Rain/Epilogue.mp3"]]);
        // All tracks are 1, and the names count.
        let files = [("Rain/b 2.mp3", tagged("Rain", "", 1)), ("Rain/a 3.mp3", tagged("Rain", "", 1)), ("Rain/c 1.mp3", tagged("Rain", "", 1))];
        assert_eq!(books(&files)[0].len(), 3);
    }

    #[test]
    fn names_from_folders() {
        let files = [("Ada Example/Weather/02 - The Long Rain (Unabridged)/01.mp3", info(9)), ("Ada Example/Weather/02 - The Long Rain (Unabridged)/02.mp3", info(9))];
        let expected = Meta { title: "The Long Rain".into(), author: "Ada Example".into(), series: "Weather".into(), number: "2".into(), ..Meta::default() };
        assert_eq!(meta(&files), expected);
        let files = [("Ada Example - The Long Rain/01.mp3", info(9)), ("Ada Example - The Long Rain/02.mp3", info(9))];
        assert_eq!(meta(&files), Meta { title: "The Long Rain".into(), author: "Ada Example".into(), ..Meta::default() });
        assert_eq!(meta(&[("Ada Example - Weather 3 - Fog.m4b", info(600))]).series, "Weather");
        // Tags win.
        let mut tags = tagged("The Long Rain [Unabridged]", "Chapter 1", 1);
        tags.author = Some("Ada Example".into());
        assert_eq!(meta(&[("files/x.mp3", tags)]), Meta { title: "The Long Rain".into(), author: "Ada Example".into(), ..Meta::default() });
    }

    #[test]
    fn files_and_their_chapters() {
        let list = |files: &[(&str, FileInfo)]| -> Vec<(String, u64)> {
            let items: Vec<_> = files.iter().map(|(path, info)| Item { path: Path::new(path), info }).collect();
            chapters(&items).into_iter().map(|chapter| (chapter.title, chapter.start / 60_000)).collect()
        };
        let named = |title: &str, start| (title.to_owned(), start);
        assert_eq!(list(&[("R/01 - The Door.mp3", info(9)), ("R/02 - The Key.mp3", info(5))]), [named("The Door", 0), named("The Key", 9)]);
        assert_eq!(list(&[("R/01.mp3", info(9)), ("R/02.mp3", info(5))]), [named("", 0), named("", 9)]);
        // Two files with chapters of their own
        let mut half = info(60);
        half.chapters = vec![Chapter { title: "A".into(), start: 0 }, Chapter { title: "B".into(), start: 30 * 60_000 }];
        assert_eq!(list(&[("R/1.m4b", half.clone()), ("R/2.m4b", half)]), [named("A", 0), named("B", 30), named("A", 60), named("B", 90)]);
        // The title of the book in every file
        let same = tagged("Rain", "Rain", 0);
        assert_eq!(list(&[("R/rain 1.mp3", same.clone()), ("R/rain 2.mp3", same)])[1], named("", 20));
    }
}
