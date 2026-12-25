// SPDX-License-Identifier: GPL-3.0-only

//! What the window and the player tell each other over the session bus, as JSON.

use crate::audio::engine::Failure;
use crate::media::Chapter;
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const BUS_NAME: &str = "io.github.cosmic_ext.Audiobooks.Player";
pub const PATH: &str = "/io/github/cosmic_ext/Audiobooks/Player";

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum Command {
    /// Get a book ready. If it is the one that is there already, nothing changes.
    Load { book: String, play: bool },
    /// The files or names of the book have changed.
    Reload,
    Play,
    Pause,
    Toggle,
    /// Close the book and end the program.
    Stop,
    /// Milliseconds from the start of the book
    Seek(u64),
    /// Milliseconds forward, or back if negative
    Skip(i64),
    NextChapter,
    PreviousChapter,
    Speed(f32),
    /// Decibels
    Boost(f32),
    Sleep(Option<Sleep>),
    Finished(bool),
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum Sleep {
    Minutes(u32),
    Chapter,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct State {
    /// Empty if there is none
    pub book: String,
    pub playing: bool,
    pub position: u64,
    pub duration: u64,
    pub speed: f32,
    pub boost: f32,
    pub finished: bool,
    pub sleep: Option<Sleep>,
    /// Milliseconds until the sleep timer ends, while it plays
    pub sleep_left: u64,
    pub trouble: Option<Failure>,
    /// When `position` was right, in milliseconds since 1970
    pub at: u64,
}

impl Default for State {
    fn default() -> Self {
        Self { book: String::new(), playing: false, position: 0, duration: 0, speed: 1.0, boost: 0.0, finished: false, sleep: None, sleep_left: 0, trouble: None, at: 0 }
    }
}

#[must_use]
pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO).as_millis() as u64
}

impl State {
    /// The position now. Nobody has to ask the player for it.
    #[must_use]
    pub fn position_at(&self, now: u64) -> u64 {
        if !self.playing {
            return self.position;
        }
        let passed = now.saturating_sub(self.at) as f64 * f64::from(self.speed);
        (self.position + passed as u64).min(self.duration)
    }

    #[must_use]
    pub fn sleep_left_at(&self, now: u64) -> u64 {
        if self.playing { self.sleep_left.saturating_sub(now.saturating_sub(self.at)) } else { self.sleep_left }
    }

    /// Whether more has changed than time has passed
    #[must_use]
    pub fn differs(&self, other: &Self) -> bool {
        let still = |state: &Self| Self { position: 0, at: 0, sleep_left: 0, ..state.clone() };
        let jump = self.position_at(self.at.max(other.at)).abs_diff(other.position_at(self.at.max(other.at)));
        still(self) != still(other) || jump > 700
    }
}

/// The chapter at a time
#[must_use]
pub fn chapter_at(chapters: &[Chapter], position: u64) -> usize {
    chapters.partition_point(|chapter| chapter.start <= position).saturating_sub(1)
}

/// Start and end of a chapter
#[must_use]
pub fn chapter_range(chapters: &[Chapter], index: usize, duration: u64) -> (u64, u64) {
    let start = chapters.get(index).map_or(0, |chapter| chapter.start);
    let end = chapters.get(index + 1).map_or(duration, |chapter| chapter.start);
    (start, end.max(start))
}

/// The name of a chapter, or its number if it has none
#[must_use]
pub fn chapter_title(chapters: &[Chapter], index: usize) -> String {
    match chapters.get(index) {
        Some(chapter) if !chapter.title.is_empty() => chapter.title.clone(),
        _ => format!("Chapter {}", index + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chapters_by_time() {
        let chapters: Vec<_> = [0, 100, 250].map(|start| Chapter { title: String::new(), start }).into();
        assert_eq!([0, 99, 100, 249, 250, 900].map(|time| chapter_at(&chapters, time)), [0, 0, 1, 1, 2, 2]);
        assert_eq!(chapter_range(&chapters, 1, 400), (100, 250));
        assert_eq!(chapter_range(&chapters, 2, 400), (250, 400));
        assert_eq!(chapter_range(&[], 0, 400), (0, 400));
        assert_eq!(chapter_title(&chapters, 1), "Chapter 2");
        assert_eq!(chapter_at(&[], 5), 0);
    }

    #[test]
    fn the_position_goes_on_by_itself() {
        let state = State { playing: true, position: 1000, duration: 5000, speed: 2.0, at: 10_000, ..State::default() };
        assert_eq!(state.position_at(10_500), 2000);
        assert_eq!(state.position_at(99_000), 5000);
        let later = State { position: 3010, at: 11_000, ..state.clone() };
        assert!(!state.differs(&later));
        assert!(state.differs(&State { position: 1000, ..later.clone() }));
        assert!(state.differs(&State { playing: false, ..later }));
    }
}
