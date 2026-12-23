// SPDX-License-Identifier: GPL-3.0-only

//! Reads what a single audio file says about itself. The files come from anywhere, so sizes are limited, and a file that
//! makes a parser fail or panic is only marked as damaged.

use crate::{mp4, names};
use lofty::config::{GlobalOptions, ParseOptions, ParsingMode, apply_global_options};
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::PictureType;
use lofty::probe::Probe;
use lofty::tag::{ItemKey, Tag};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

/// Pictures and other items above this size are not read.
const MAX_ITEM: usize = 24 << 20;
const MAX_TEXT: usize = 400;
/// Nothing longer than this is an audiobook. Damaged headers claim such lengths.
const MAX_DURATION: u64 = 1000 * 3600 * 1000;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum Problem {
    /// Copy protection, which this program does not touch
    Protected,
    Damaged,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct Chapter {
    pub title: String,
    /// Milliseconds from the start of the file, or of the book
    pub start: u64,
}

/// A file as it was when it was last read
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct FileInfo {
    pub size: u64,
    pub modified: u64,
    /// Milliseconds
    pub duration: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub narrator: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disc: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub chapters: Vec<Chapter>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cover: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<Problem>,
}

#[must_use]
pub fn extension(path: &Path) -> String {
    path.extension().map(|ext| ext.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Files that belong into the library, protected ones included
#[must_use]
pub fn is_audio(path: &Path) -> bool {
    matches!(extension(path).as_str(), "m4b" | "m4a" | "mp4" | "mp3" | "opus" | "ogg" | "oga" | "flac") || is_protected_kind(path)
}

fn is_protected_kind(path: &Path) -> bool {
    matches!(extension(path).as_str(), "aax" | "aaxc" | "aa")
}

#[must_use]
pub fn is_image(path: &Path) -> bool {
    matches!(extension(path).as_str(), "jpg" | "jpeg" | "png" | "webp")
}

/// Reads the tags. This never fails: `problem` says what is wrong.
#[must_use]
pub fn read(path: &Path) -> FileInfo {
    let mut info = FileInfo::default();
    if let Ok(meta) = path.metadata() {
        info.size = meta.len();
        info.modified = modified(&meta);
    }
    if is_protected_kind(path) {
        info.problem = Some(Problem::Protected);
        return info;
    }
    let mut result = info.clone();
    let done = catch_unwind(AssertUnwindSafe(|| fill(path, &mut result)));
    match done {
        Ok(Ok(())) => result,
        Ok(Err(err)) => {
            tracing::info!("cannot read {}: {err}", path.display());
            result.problem.get_or_insert(Problem::Damaged);
            result
        }
        Err(_) => {
            tracing::warn!("reading {} failed badly", path.display());
            FileInfo { problem: Some(Problem::Damaged), ..info }
        }
    }
}

#[must_use]
pub fn modified(meta: &std::fs::Metadata) -> u64 {
    let since = |time: std::time::SystemTime| time.duration_since(std::time::UNIX_EPOCH).ok();
    meta.modified().ok().and_then(since).map_or(0, |time| time.as_secs())
}

fn options(cover: bool) -> ParseOptions {
    apply_global_options(GlobalOptions::new().use_custom_resolvers(false).allocation_limit(MAX_ITEM));
    ParseOptions::new().parsing_mode(ParsingMode::Relaxed).read_cover_art(cover)
}

fn tagged(path: &Path, cover: bool) -> io::Result<lofty::file::TaggedFile> {
    // The content decides, because the name may be wrong.
    Probe::new(BufReader::new(File::open(path)?)).options(options(cover)).guess_file_type()?.read().map_err(io::Error::other)
}

fn text(value: &str) -> Option<String> {
    let value: String = value.trim().trim_matches('\0').chars().filter(|c| !c.is_control()).take(MAX_TEXT).collect();
    (!names::is_filler(&value)).then(|| value.trim().to_owned())
}

fn fill(path: &Path, info: &mut FileInfo) -> io::Result<()> {
    let is_mp4 = matches!(extension(path).as_str(), "m4b" | "m4a" | "mp4");
    if is_mp4 {
        let mp4 = mp4::read(BufReader::new(File::open(path)?))?;
        if mp4.protected {
            info.problem = Some(Problem::Protected);
        } else if !mp4.has_audio {
            return Err(io::Error::other("there is no sound in it"));
        }
        info.chapters = mp4.chapters.into_iter().map(|(title, start)| Chapter { title: title.trim().to_owned(), start }).collect();
        info.narrator = mp4.narrator.as_deref().and_then(text);
        info.series = mp4.series.as_deref().and_then(text);
        info.series_number = mp4.series_number.as_deref().and_then(text);
    }
    let tags = tagged(path, true);
    if let Ok(file) = &tags {
        info.duration = u64::try_from(file.properties().duration().as_millis()).unwrap_or(0);
        info.cover = file.tags().iter().any(|tag| tag.picture_count() > 0);
        let get = |keys: &[ItemKey]| {
            let find = |key: &ItemKey| {
                let mut values = file.tags().iter().filter_map(|tag: &Tag| tag.get_string(*key));
                values.find_map(text)
            };
            keys.iter().find_map(find)
        };
        info.title = get(&[ItemKey::TrackTitle]);
        info.album = get(&[ItemKey::AlbumTitle]);
        info.author = get(&[ItemKey::AlbumArtist, ItemKey::TrackArtist]);
        info.series = info.series.take().or_else(|| get(&[ItemKey::Movement]));
        info.series_number = info.series_number.take().or_else(|| get(&[ItemKey::MovementNumber]));
        // Audiobooks name the reader as composer.
        info.narrator = info.narrator.take().or_else(|| get(&[ItemKey::Composer]));
        // `3/12`
        let number = |key| get(&[key]).and_then(|value| names::numbers(&value).first().copied()).and_then(|value| u32::try_from(value).ok());
        info.track = number(ItemKey::TrackNumber).filter(|track| *track > 0);
        info.disc = number(ItemKey::DiscNumber).filter(|disc| *disc > 0);
    }
    if !is_mp4 {
        // Chapters and named fields of the other formats, and a check that the player can open the file.
        let opened = extra(path, info);
        if let Err(err) = opened {
            return Err(io::Error::other(err));
        }
    }
    if info.duration == 0 || info.duration > MAX_DURATION {
        info.duration = 0;
        if info.problem.is_none() {
            return Err(tags.err().unwrap_or_else(|| io::Error::other("it has no length")));
        }
    }
    let duration = info.duration;
    info.chapters.retain(|chapter| chapter.start < duration || duration == 0);
    info.chapters.sort_by_key(|chapter| chapter.start);
    info.chapters.dedup_by_key(|chapter| chapter.start);
    if info.narrator == info.author {
        info.narrator = None;
    }
    Ok(())
}

fn extra(path: &Path, info: &mut FileInfo) -> symphonia::core::errors::Result<()> {
    use symphonia::core::meta::{ChapterGroup, ChapterGroupItem, RawValue, StandardTag};

    fn collect(group: &ChapterGroup, depth: u8, list: &mut Vec<Chapter>) {
        for item in &group.items {
            match item {
                ChapterGroupItem::Group(group) if depth < 4 => collect(group, depth + 1, list),
                ChapterGroupItem::Chapter(chapter) if list.len() < mp4::MAX_CHAPTERS => {
                    let title = chapter.tags.iter().find_map(|tag| match &tag.std {
                        Some(StandardTag::ChapterTitle(title) | StandardTag::TrackTitle(title)) => Some(title.to_string()),
                        _ => None,
                    });
                    let title = title.or_else(|| chapter.tags.first().map(|tag| tag.raw.value.to_string()));
                    list.push(Chapter {
                        title: title.unwrap_or_default().chars().take(MAX_TEXT).collect(),
                        start: u64::try_from(chapter.start_time.as_millis()).unwrap_or(0),
                    });
                }
                _ => {}
            }
        }
    }

    let mut format = crate::audio::decode::open_format(path)?;
    if let Some(group) = format.chapters() {
        collect(group, 0, &mut info.chapters);
    }
    if info.duration == 0
        && let (Some(base), Some(length)) = (format.media_info().time_base, format.media_info().duration)
    {
        info.duration = u64::try_from(base.calc_duration_saturating(length).as_millis()).unwrap_or(0);
    }
    let metadata = format.metadata();
    let tags = metadata.current().map(|revision| &revision.media.tags[..]).unwrap_or_default();
    for tag in tags {
        // `TXXX:SERIES` in ID3, `SERIES` elsewhere
        let key = tag.raw.key.rsplit(':').next().unwrap_or_default().to_uppercase();
        let RawValue::String(value) = &tag.raw.value else {
            continue;
        };
        let field = match key.as_str() {
            "NARRATOR" | "NARRATEDBY" | "READER" | "PERFORMER" => &mut info.narrator,
            "SERIES" | "MVNM" => &mut info.series,
            "SERIES-PART" | "SERIES_PART" | "SERIESPART" | "MVIN" => &mut info.series_number,
            _ => continue,
        };
        if let Some(value) = text(value) {
            // These say it, and the composer is a guess.
            *field = Some(value);
        }
    }
    Ok(())
}

/// The picture in a file, preferably the front cover
#[must_use]
pub fn cover(path: &Path) -> Option<Vec<u8>> {
    let read = || {
        let file = tagged(path, true).ok()?;
        let pictures = || file.tags().iter().flat_map(|tag| tag.pictures());
        let front = pictures().find(|picture| picture.pic_type() == PictureType::CoverFront);
        front.or_else(|| pictures().next()).map(|picture| picture.data().to_vec())
    };
    catch_unwind(AssertUnwindSafe(read)).ok().flatten()
}

/// Reads a picture file, unless it is far too large for one.
#[must_use]
pub fn picture_file(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path).ok()?.take(MAX_ITEM as u64 + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= MAX_ITEM).then_some(bytes)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::path::PathBuf;

    #[must_use]
    pub fn data(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name)
    }

    #[test]
    fn an_m4b_with_everything() {
        let info = read(&data("chapters.m4b"));
        assert_eq!(info.problem, None);
        assert_eq!(info.album.as_deref(), Some("The Tone Garden"));
        assert_eq!(info.author.as_deref(), Some("Ada Example"));
        assert_eq!(info.narrator.as_deref(), Some("Nora Reader"));
        assert_eq!(info.chapters.len(), 3);
        assert!(info.cover);
        assert!((7_900..8_200).contains(&info.duration), "{}", info.duration);
        assert!(cover(&data("chapters.m4b")).unwrap().starts_with(&[0xff, 0xd8]));
    }

    #[test]
    fn all_formats_have_a_length() {
        for name in ["cbr.mp3", "vbr.mp3", "vorbis.ogg", "opus.opus", "speech.opus", "flac.flac", "he.m4a", "hev2.m4a", "lc.m4a"] {
            let info = read(&data(name));
            assert_eq!(info.problem, None, "{name}");
            assert!((3_900..4_200).contains(&info.duration), "{name}: {}", info.duration);
        }
        let info = read(&data("cbr.mp3"));
        assert_eq!((info.title.as_deref(), info.track), (Some("Chapter 1"), Some(1)));
    }

    #[test]
    fn broken_files_are_marked_and_nothing_else_happens() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["chapters.m4b", "cbr.mp3", "vbr.mp3", "vorbis.ogg", "opus.opus", "flac.flac", "he.m4a"] {
            let whole = std::fs::read(data(name)).unwrap();
            let path = dir.path().join(name);
            // Cut off
            for part in 0..24 {
                std::fs::write(&path, &whole[..whole.len() * part / 24]).unwrap();
                let info = read(&path);
                assert!(part > 0 || info.problem == Some(Problem::Damaged), "{name}");
                let _ = cover(&path);
            }
            // Damaged, always in the same way
            let mut seed = 7_u64;
            for _ in 0..60 {
                let mut bytes = whole.clone();
                for _ in 0..12 {
                    seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                    let limit = bytes.len().min(4096);
                    bytes[(seed >> 33) as usize % limit] = (seed >> 24) as u8;
                }
                std::fs::write(&path, &bytes).unwrap();
                let info = read(&path);
                assert!(info.duration <= MAX_DURATION);
                let _ = cover(&path);
            }
        }
        // Something else with the name of an audio file
        for (name, content) in [("page.mp3", &b"<html>404</html>"[..]), ("empty.m4b", b""), ("text.opus", &[b'a'; 9000])] {
            let path = dir.path().join(name);
            std::fs::write(&path, content).unwrap();
            assert_eq!(read(&path).problem, Some(Problem::Damaged), "{name}");
        }
        assert_eq!(read(Path::new("/nonexistent.mp3")).problem, Some(Problem::Damaged));
    }

    #[test]
    fn protected_files_are_named_as_such() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.aax");
        std::fs::write(&path, b"anything").unwrap();
        assert_eq!(read(&path).problem, Some(Problem::Protected));
    }
}
