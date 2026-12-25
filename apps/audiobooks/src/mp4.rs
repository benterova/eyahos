// SPDX-License-Identifier: GPL-3.0-only

//! What the libraries for tags do not read from MP4 files: chapters, copy protection, and the fields for audiobooks.
//!
//! Chapters come in two forms, and many files have both: a list in `udta/chpl`, which is limited to 255 entries, and a
//! text track that the audio track points to. Every size in these files may be wrong, so all of them are checked.

use std::io::{self, Read, Seek, SeekFrom};

const MAX_BOXES: u32 = 20_000;
const MAX_TABLE: u64 = 1 << 20;
pub const MAX_CHAPTERS: usize = 5_000;
const MAX_TEXT: usize = 1_000;
const MAX_VALUE: u64 = 64 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mp4 {
    /// Titles and starts in milliseconds
    pub chapters: Vec<(String, u64)>,
    pub protected: bool,
    pub has_audio: bool,
    pub narrator: Option<String>,
    pub series: Option<String>,
    pub series_number: Option<String>,
}

#[derive(Clone, Copy, Debug)]
struct Atom {
    kind: [u8; 4],
    start: u64,
    end: u64,
}

#[derive(Debug, Default)]
struct Track {
    id: u32,
    handler: [u8; 4],
    codec: [u8; 4],
    timescale: u32,
    chapters: Option<u32>,
    times: Option<Atom>,
    sizes: Option<Atom>,
    groups: Option<Atom>,
    offsets: Option<(Atom, bool)>,
}

struct Reader<R> {
    file: R,
    boxes: u32,
}

fn invalid(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

fn u32_at(bytes: &[u8], at: usize) -> io::Result<u32> {
    let bytes = bytes.get(at..at.saturating_add(4)).ok_or_else(|| invalid("a table is too short"))?;
    Ok(bytes.iter().fold(0, |value, byte| value << 8 | u32::from(*byte)))
}

fn u64_at(bytes: &[u8], at: usize) -> io::Result<u64> {
    Ok(u64::from(u32_at(bytes, at)?) << 32 | u64::from(u32_at(bytes, at.saturating_add(4))?))
}

impl<R: Read + Seek> Reader<R> {
    /// The boxes between two places in the file.
    fn list(&mut self, mut start: u64, end: u64) -> io::Result<Vec<Atom>> {
        let mut list = Vec::new();
        while start.saturating_add(8) <= end {
            self.boxes += 1;
            if self.boxes > MAX_BOXES {
                return Err(invalid("too many boxes"));
            }
            self.file.seek(SeekFrom::Start(start))?;
            let mut head = [0; 16];
            self.file.read_exact(&mut head[..8])?;
            let kind = [head[4], head[5], head[6], head[7]];
            let mut header = 8;
            let size = match u32_at(&head, 0)? {
                0 => end - start,
                1 => {
                    self.file.read_exact(&mut head[8..])?;
                    header = 16;
                    u64_at(&head, 8)?
                }
                size => size.into(),
            };
            if size < header {
                return Err(invalid("a box is smaller than its header"));
            }
            // A file that was cut off still shows what comes before.
            let next = start.saturating_add(size);
            list.push(Atom { kind, start: start + header, end: next.min(end) });
            start = next;
        }
        Ok(list)
    }

    fn children(&mut self, atom: Atom, skip: u64) -> io::Result<Vec<Atom>> {
        self.list(atom.start.saturating_add(skip), atom.end)
    }

    fn bytes(&mut self, atom: Atom, limit: u64) -> io::Result<Vec<u8>> {
        let size = atom.end.saturating_sub(atom.start).min(limit);
        self.file.seek(SeekFrom::Start(atom.start))?;
        let mut bytes = Vec::new();
        self.file.by_ref().take(size).read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn track(&mut self, trak: Atom) -> io::Result<Track> {
        let mut track = Track::default();
        for atom in self.children(trak, 0)? {
            match &atom.kind {
                b"tkhd" => {
                    let head = self.bytes(atom, 32)?;
                    track.id = u32_at(&head, if head.first() == Some(&1) { 20 } else { 12 })?;
                }
                b"tref" => {
                    for atom in self.children(atom, 0)? {
                        if &atom.kind == b"chap" {
                            track.chapters = u32_at(&self.bytes(atom, 4)?, 0).ok();
                        }
                    }
                }
                b"mdia" => self.media(atom, &mut track)?,
                _ => {}
            }
        }
        Ok(track)
    }

    fn media(&mut self, mdia: Atom, track: &mut Track) -> io::Result<()> {
        for atom in self.children(mdia, 0)? {
            match &atom.kind {
                b"mdhd" => {
                    let head = self.bytes(atom, 36)?;
                    track.timescale = u32_at(&head, if head.first() == Some(&1) { 20 } else { 12 })?;
                }
                b"hdlr" => {
                    let head = self.bytes(atom, 12)?;
                    track.handler = u32_at(&head, 8)?.to_be_bytes();
                }
                b"minf" => {
                    for atom in self.children(atom, 0)? {
                        if &atom.kind == b"stbl" {
                            self.samples(atom, track)?;
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn samples(&mut self, stbl: Atom, track: &mut Track) -> io::Result<()> {
        for atom in self.children(stbl, 0)? {
            match &atom.kind {
                b"stsd" => track.codec = u32_at(&self.bytes(atom, 16)?, 12)?.to_be_bytes(),
                b"stts" => track.times = Some(atom),
                b"stsz" => track.sizes = Some(atom),
                b"stsc" => track.groups = Some(atom),
                b"stco" => track.offsets = Some((atom, false)),
                b"co64" => track.offsets = Some((atom, true)),
                _ => {}
            }
        }
        Ok(())
    }

    /// The chapters of a text track. Each sample is a title, and its time is the start.
    fn text_track(&mut self, track: &Track) -> io::Result<Vec<(String, u64)>> {
        let missing = || invalid("a table is missing");
        let times = self.bytes(track.times.ok_or_else(missing)?, MAX_TABLE)?;
        let sizes = self.bytes(track.sizes.ok_or_else(missing)?, MAX_TABLE)?;
        let groups = self.bytes(track.groups.ok_or_else(missing)?, MAX_TABLE)?;
        let (offsets, wide) = track.offsets.ok_or_else(missing)?;
        let offsets = self.bytes(offsets, MAX_TABLE)?;
        if track.timescale == 0 {
            return Err(invalid("the time scale is zero"));
        }

        let same_size = u32_at(&sizes, 4)?;
        let count = (u32_at(&sizes, 8)? as usize).min(MAX_CHAPTERS);
        let mut starts = Vec::new();
        let mut time = 0_u64;
        for entry in 0..u32_at(&times, 4)? as usize {
            let (samples, length) = (u32_at(&times, 8 + entry * 8)?, u32_at(&times, 12 + entry * 8)?);
            for _ in 0..samples {
                if starts.len() >= count {
                    break;
                }
                starts.push(time.saturating_mul(1000) / u64::from(track.timescale));
                time = time.saturating_add(length.into());
            }
        }

        let mut chapters = Vec::new();
        let group_count = u32_at(&groups, 4)? as usize;
        let chunk_count = u32_at(&offsets, 4)? as usize;
        let (mut sample, mut group) = (0, 0);
        for chunk in 0..chunk_count {
            while group + 1 < group_count && u32_at(&groups, 8 + (group + 1) * 12)? as usize <= chunk + 1 {
                group += 1;
            }
            let mut place = if wide { u64_at(&offsets, 8 + chunk * 8)? } else { u32_at(&offsets, 8 + chunk * 4)?.into() };
            for _ in 0..u32_at(&groups, 12 + group * 12)? {
                let Some(start) = starts.get(sample) else {
                    return Ok(chapters);
                };
                let size = if same_size > 0 { same_size } else { u32_at(&sizes, 12 + sample * 4)? };
                chapters.push((self.sample_text(place, size)?, *start));
                place = place.saturating_add(size.into());
                sample += 1;
            }
        }
        Ok(chapters)
    }

    fn sample_text(&mut self, place: u64, size: u32) -> io::Result<String> {
        self.file.seek(SeekFrom::Start(place))?;
        let mut bytes = Vec::new();
        self.file.by_ref().take(u64::from(size).min(2 + MAX_TEXT as u64)).read_to_end(&mut bytes)?;
        let length = bytes.get(..2).map_or(0, |size| usize::from(size[0]) << 8 | usize::from(size[1]));
        let text = bytes.get(2..).unwrap_or_default();
        let text = &text[..length.min(text.len())];
        Ok(match text {
            [0xfe, 0xff, rest @ ..] => {
                let units: Vec<u16> = rest.chunks_exact(2).map(|pair| u16::from_be_bytes([pair[0], pair[1]])).collect();
                String::from_utf16_lossy(&units)
            }
            text => String::from_utf8_lossy(text).into_owned(),
        })
    }

    /// The text of an entry in the list of tags: `----` entries have a name of their own.
    fn tag(&mut self, atom: Atom) -> io::Result<Option<(String, String)>> {
        let (mut name, mut value) = (String::new(), None);
        for part in self.children(atom, 0)? {
            match &part.kind {
                b"name" => name = String::from_utf8_lossy(self.bytes(part, 260)?.get(4..).unwrap_or_default()).to_lowercase(),
                b"data" if value.is_none() => {
                    let data = self.bytes(part, MAX_VALUE)?;
                    let content = data.get(8..).unwrap_or_default();
                    value = Some(match u32_at(&data, 0)? & 0xff_ffff {
                        // A number
                        21 if content.len() <= 8 => content.iter().fold(0_u64, |n, byte| n << 8 | u64::from(*byte)).to_string(),
                        _ => String::from_utf8_lossy(content).trim().to_owned(),
                    });
                }
                _ => {}
            }
        }
        Ok(value.filter(|value| !value.is_empty()).map(|value| (name, value)))
    }

    fn tags(&mut self, ilst: Atom, found: &mut Mp4) -> io::Result<()> {
        for atom in self.children(ilst, 0)? {
            let kind = match &atom.kind {
                b"\xa9nrt" => "narrator",
                b"\xa9mvn" => "series",
                b"\xa9mvi" => "series-part",
                b"----" => "",
                _ => continue,
            };
            let Some((name, value)) = self.tag(atom)? else {
                continue;
            };
            let field = match if kind.is_empty() { &*name } else { kind } {
                "narrator" | "narratedby" | "reader" => &mut found.narrator,
                "series" | "mvnm" => &mut found.series,
                "series-part" | "series_part" | "seriespart" | "series-position" | "mvin" => &mut found.series_number,
                _ => continue,
            };
            field.get_or_insert(value);
        }
        Ok(())
    }
}

/// The list in `udta/chpl`. Its times are in units of 100 ns.
fn chapter_list(bytes: &[u8]) -> io::Result<Vec<(String, u64)>> {
    let mut at = if bytes.first() == Some(&0) { 4 } else { 8 };
    let count = *bytes.get(at).ok_or_else(|| invalid("the list is empty"))?;
    at += 1;
    let mut chapters = Vec::new();
    for _ in 0..count {
        let start = u64_at(bytes, at)? / 10_000;
        let length = usize::from(*bytes.get(at + 8).ok_or_else(|| invalid("the list is cut off"))?);
        let text = bytes.get(at + 9..at + 9 + length).ok_or_else(|| invalid("the list is cut off"))?;
        chapters.push((String::from_utf8_lossy(text).into_owned(), start));
        at += 9 + length;
    }
    Ok(chapters)
}

/// Reads an MP4 file. Damaged parts are left out.
pub fn read(file: impl Read + Seek) -> io::Result<Mp4> {
    let mut reader = Reader { file, boxes: 0 };
    let size = reader.file.seek(SeekFrom::End(0))?;
    let mut found = Mp4::default();
    let mut tracks = Vec::new();
    let mut list = Vec::new();
    for atom in reader.list(0, size)? {
        match &atom.kind {
            b"ftyp" => {
                let brand = reader.bytes(atom, 4)?;
                found.protected |= brand.starts_with(b"aax");
            }
            b"moov" => {
                for atom in reader.children(atom, 0)? {
                    match &atom.kind {
                        b"trak" => match reader.track(atom) {
                            Ok(track) => tracks.push(track),
                            Err(err) => tracing::debug!("a track cannot be read: {err}"),
                        },
                        b"udta" => {
                            for atom in reader.children(atom, 0).unwrap_or_default() {
                                match &atom.kind {
                                    b"chpl" => list = chapter_list(&reader.bytes(atom, MAX_TABLE)?).unwrap_or_default(),
                                    b"meta" => {
                                        for atom in reader.children(atom, 4).unwrap_or_default() {
                                            if &atom.kind == b"ilst" {
                                                let _ = reader.tags(atom, &mut found);
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    let audio = tracks.iter().find(|track| &track.handler == b"soun");
    found.has_audio = audio.is_some();
    if let Some(audio) = audio {
        found.protected |= matches!(&audio.codec, b"drms" | b"aavd" | b"enca");
        let text = audio.chapters.and_then(|id| tracks.iter().find(|track| track.id == id && &track.handler == b"text"));
        // The track may have more entries than the list can hold.
        found.chapters = text.and_then(|track| reader.text_track(track).ok()).filter(|text| text.len() >= list.len()).unwrap_or(list);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const FILE: &[u8] = include_bytes!("../tests/data/chapters.m4b");

    fn chapters() -> Vec<(String, u64)> {
        [("Opening", 0), ("The Gärden", 2000), ("Closing", 5000)].map(|(title, start)| (title.to_owned(), start)).into()
    }

    fn replaced(from: &[u8], to: &[u8]) -> Vec<u8> {
        let mut bytes = FILE.to_vec();
        let mut at = 0;
        while let Some(next) = bytes[at..].windows(from.len()).position(|window| window == from) {
            bytes[at + next..][..to.len()].copy_from_slice(to);
            at += next + to.len();
        }
        assert!(at > 0);
        bytes
    }

    #[test]
    fn both_kinds_of_chapters() {
        let found = read(Cursor::new(FILE)).unwrap();
        assert_eq!(found.chapters, chapters());
        assert!(found.has_audio && !found.protected);
        assert_eq!(read(Cursor::new(replaced(b"chpl", b"xxxx"))).unwrap().chapters, chapters());
        assert_eq!(read(Cursor::new(replaced(b"tref", b"xxxx"))).unwrap().chapters, chapters());
    }

    #[test]
    fn protected_files_are_recognised() {
        assert!(read(Cursor::new(replaced(b"mp4a", b"aavd"))).unwrap().protected);
        assert!(read(Cursor::new(replaced(b"M4A ", b"aax "))).unwrap().protected);
    }

    #[test]
    fn damaged_files_end_with_an_error_or_less() {
        for end in (0..FILE.len()).step_by(97) {
            let _ = read(Cursor::new(&FILE[..end]));
        }
        // Every byte of the index is damaged once.
        let start = FILE.windows(4).position(|window| window == b"moov").unwrap();
        for at in start..FILE.len().min(start + 12_000) {
            for value in [0, 1, 0x7f, 0xff] {
                let mut bytes = FILE.to_vec();
                bytes[at] = value;
                let _ = read(Cursor::new(bytes));
            }
        }
    }
}
