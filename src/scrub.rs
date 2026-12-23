// SPDX-License-Identifier: GPL-3.0-only

//! The alphabet along the edge of the screen: where the letters are, and the wave that moves them away from the finger.

/// Half the width of the wave, in units of the distance between letters.
const REACH: f32 = 2.3;
/// How far the letter under the finger moves away from the edge.
pub const BULGE: f32 = 74.0;

/// The letters of a scrubber, evenly spaced and centred between `top` and `bottom`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Strip {
    pub top: f32,
    pub pitch: f32,
    pub count: usize,
}

impl Strip {
    pub fn new(top: f32, bottom: f32, count: usize, max_pitch: f32) -> Self {
        let height = (bottom - top).max(1.0);
        let pitch = (height / count.max(1) as f32).min(max_pitch);
        Self {
            top: top + (height - pitch * count as f32) / 2.0,
            pitch,
            count,
        }
    }

    pub fn center(&self, index: usize) -> f32 {
        self.top + (index as f32 + 0.5) * self.pitch
    }

    /// Where the last letter ends.
    pub fn end(&self) -> f32 {
        self.top + self.pitch * self.count as f32
    }

    /// The letter at `y`. Beyond the ends it is the first or the last one.
    pub fn letter_at(&self, y: f32) -> usize {
        let index = ((y - self.top) / self.pitch).floor().max(0.0) as usize;
        index.min(self.count.saturating_sub(1))
    }

    /// How much of the wave reaches the letter, from 0 to 1, with the finger at `y`.
    pub fn wave(&self, index: usize, y: f32) -> f32 {
        let y = y.clamp(self.center(0), self.center(self.count.max(1) - 1));
        // Few letters have a large pitch. The wave is about as wide as a finger either way.
        let distance = (self.center(index) - y).abs() / self.pitch.clamp(20.0, 30.0);
        if distance >= 2.0 * REACH {
            return 0.0;
        }
        // A raised cosine: flat at the finger and at its ends, so letters neither jump nor kink.
        let wave = 0.5 + 0.5 * (distance * std::f32::consts::PI / (2.0 * REACH)).cos();
        wave * wave
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STRIP: Strip = Strip {
        top: 100.0,
        pitch: 24.0,
        count: 26,
    };

    #[test]
    fn strip_is_centred_and_fits() {
        let strip = Strip::new(0.0, 700.0, 10, 30.0);
        assert_eq!((strip.top, strip.pitch), (200.0, 30.0));
        let strip = Strip::new(0.0, 260.0, 26, 30.0);
        assert_eq!((strip.top, strip.pitch), (0.0, 10.0));
    }

    #[test]
    fn every_letter_is_found_at_its_centre() {
        for index in 0..STRIP.count {
            assert_eq!(STRIP.letter_at(STRIP.center(index)), index);
        }
        assert_eq!(STRIP.letter_at(-500.0), 0);
        assert_eq!(STRIP.letter_at(5000.0), 25);
    }

    #[test]
    fn wave_peaks_at_the_finger_and_falls_off_on_both_sides() {
        let y = STRIP.center(12);
        assert!((STRIP.wave(12, y) - 1.0).abs() < 1e-6);
        for step in 0..12 {
            assert!(STRIP.wave(12 + step, y) >= STRIP.wave(13 + step, y));
            assert!((STRIP.wave(12 + step, y) - STRIP.wave(12 - step, y)).abs() < 1e-5);
        }
        assert_eq!(STRIP.wave(0, y), 0.0);
    }

    #[test]
    fn wave_moves_smoothly_with_the_finger() {
        let mut last = STRIP.wave(12, 300.0);
        for step in 1..400 {
            let wave = STRIP.wave(12, 300.0 + step as f32 * 0.5);
            assert!((wave - last).abs() < 0.02);
            last = wave;
        }
    }

    #[test]
    fn wave_stays_on_the_last_letter_beyond_the_end() {
        assert!((STRIP.wave(25, 5000.0) - 1.0).abs() < 1e-6);
        assert!((STRIP.wave(0, 0.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn an_empty_strip_does_not_panic() {
        let strip = Strip::new(0.0, 100.0, 0, 30.0);
        assert_eq!(strip.letter_at(50.0), 0);
        assert!(strip.wave(0, 50.0).is_finite());
    }
}
