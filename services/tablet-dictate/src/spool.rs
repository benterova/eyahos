//! What a dictation has to survive a crash with: the sound that is not recognized yet and the text that nobody has fetched
//! yet, in the private runtime folder, which is in memory. Both are deleted as soon as they are not needed any more.
use crate::engine::Mark;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

/// Samples in one file, ten seconds
const PART: u64 = 160_000;

pub fn runtime() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from)
}

pub fn dir() -> PathBuf {
    runtime().join("tablet-dictate")
}

/// Make the folder, for nobody else to look into
pub fn prepare(dir: &Path) -> io::Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            let meta = fs::symlink_metadata(dir)?;
            // SAFETY: no arguments, cannot fail
            if !meta.is_dir() || meta.uid() != unsafe { libc::getuid() } {
                return Err(io::Error::other("the folder belongs to somebody else"));
            }
            fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))
        }
        other => other,
    }
}

/// Delete everything of the last dictation
pub fn wipe(dir: &Path) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("sound.") || matches!(&*name, "text" | "state" | "clip.wav" | "pid" | "lock") {
            _ = fs::remove_file(entry.path());
        }
    }
}

fn part(dir: &Path, index: u64) -> PathBuf {
    dir.join(format!("sound.{index:06}"))
}

fn create(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).mode(0o600).open(path)
}

/// Writes the sound
pub struct Writer {
    dir: PathBuf,
    file: Option<File>,
    pub total: u64,
}

impl Writer {
    pub fn new(dir: &Path, total: u64) -> Self {
        Self { dir: dir.into(), file: None, total }
    }

    pub fn write(&mut self, mut sound: &[u8]) -> io::Result<()> {
        while !sound.is_empty() {
            let room = ((PART - self.total % PART) * 2) as usize;
            let (now, later) = sound.split_at(room.min(sound.len()));
            let file = match &mut self.file {
                Some(file) => file,
                none => none.insert(create(&part(&self.dir, self.total / PART))?),
            };
            file.write_all(now)?;
            self.total += now.len() as u64 / 2;
            if self.total.is_multiple_of(PART) {
                self.file = None;
            }
            sound = later;
        }
        Ok(())
    }
}

/// Number of samples that were written
pub fn total(dir: &Path) -> u64 {
    let parts = fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|entry| {
        let index: u64 = entry.file_name().to_str()?.strip_prefix("sound.")?.parse().ok()?;
        Some(index * PART + entry.metadata().ok()?.len() / 2)
    });
    parts.max().unwrap_or(0)
}

/// Read samples from `at` on. They have to be there.
pub fn read(dir: &Path, mut at: u64, sound: &mut [f32]) -> io::Result<()> {
    let mut rest = sound;
    while !rest.is_empty() {
        let count = ((PART - at % PART) as usize).min(rest.len());
        let (now, later) = rest.split_at_mut(count);
        let mut bytes = vec![0; count * 2];
        let mut file = File::open(part(dir, at / PART))?;
        file.seek(SeekFrom::Start(at % PART * 2))?;
        file.read_exact(&mut bytes)?;
        for (sample, bytes) in now.iter_mut().zip(bytes.chunks_exact(2)) {
            *sample = f32::from(i16::from_le_bytes([bytes[0], bytes[1]])) / 32768.0;
        }
        at += count as u64;
        rest = later;
    }
    Ok(())
}

/// Delete the files with sound that ends before `from`
pub fn forget(dir: &Path, from: u64) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let index = name.to_str().and_then(|name| name.strip_prefix("sound.")).and_then(|index| index.parse::<u64>().ok());
        if index.is_some_and(|index| (index + 1) * PART <= from) {
            _ = fs::remove_file(entry.path());
        }
    }
}

/// The pieces of text, in order, and what comes next
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text {
    pub pieces: Vec<String>,
    pub mark: Mark,
}

/// Keep a piece of text. It is on one line, so half a line after a crash is not taken for a piece.
pub fn keep(dir: &Path, piece: &str, mark: Mark) -> io::Result<()> {
    let line = format!("{} {} {} {}\n", mark.from, mark.done, mark.context, one_line(piece));
    create(&dir.join("text"))?.write_all(line.as_bytes())
}

pub fn one_line(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

pub fn parse_piece(line: &str) -> Option<(Mark, &str)> {
    let mut parts = line.splitn(4, ' ');
    let mut number = || parts.next()?.parse::<u64>().ok();
    let mark = Mark { from: number()?, done: number()?, context: number()? as usize };
    Some((mark, parts.next()?))
}

/// Read the text that is kept. Half a line, left by a crash, is removed so that the next one does not follow it.
pub fn text(dir: &Path) -> Text {
    let mut text = Text::default();
    let kept = String::from_utf8_lossy(&fs::read(dir.join("text")).unwrap_or_default()).into_owned();
    if !kept.is_empty() && !kept.ends_with('\n') {
        let whole = kept.rfind('\n').map_or(0, |end| end + 1);
        _ = fs::write(dir.join("text"), &kept[..whole]);
    }
    for (mark, piece) in kept.split_inclusive('\n').filter_map(|line| parse_piece(line.strip_suffix('\n')?)) {
        text.pieces.push(piece.to_string());
        text.mark = mark;
    }
    text
}

/// Whether the recording was still going on, for the next process after a crash
pub fn set_recording(dir: &Path, recording: bool) {
    let path = dir.join("state");
    _ = if recording { create(&path).map(drop) } else { fs::remove_file(path) };
}

pub fn was_recording(dir: &Path) -> bool {
    dir.join("state").exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_sound_and_text() {
        let dir = std::env::temp_dir().join(format!("dictate-test-{}", std::process::id()));
        prepare(&dir).unwrap();
        let sound: Vec<u8> = (0..PART * 5).flat_map(|n| (n as i16).to_le_bytes()).collect();
        let mut writer = Writer::new(&dir, 0);
        for block in sound.chunks(3202) {
            writer.write(block).unwrap();
        }
        assert_eq!((writer.total, total(&dir)), (PART * 5, PART * 5));
        let mut read_back = vec![0.0; 1000];
        read(&dir, PART - 500, &mut read_back).unwrap();
        assert_eq!(read_back[600] * 32768.0, f32::from((PART + 100) as i16));
        forget(&dir, PART * 2 + 5);
        assert!(read(&dir, PART * 2 - 1, &mut read_back).is_err() && read(&dir, PART * 2, &mut read_back).is_ok());
        assert!(read(&dir, PART * 5 - 1, &mut read_back).is_err());
        let mark = Mark { from: 7, done: 8, context: 2 };
        keep(&dir, "Grüße, eins\nzwei.", Mark::default()).unwrap();
        keep(&dir, "", mark).unwrap();
        create(&dir.join("text")).unwrap().write_all(b"9 9 0 hal").unwrap();
        assert_eq!(text(&dir), Text { pieces: vec!["Grüße, eins zwei.".into(), String::new()], mark });
        keep(&dir, "drei", mark).unwrap();
        assert_eq!(text(&dir).pieces[2], "drei");
        set_recording(&dir, true);
        assert!(was_recording(&dir));
        wipe(&dir);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir(&dir).unwrap();
    }
}
