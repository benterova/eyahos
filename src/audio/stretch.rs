// SPDX-License-Identifier: GPL-3.0-only

//! Changes the speed of speech without its pitch.
//!
//! This is WSOLA: pieces of about 20 ms are taken from the input at the wanted speed and laid over each other. Each piece
//! may start a few milliseconds earlier or later, where it continues the last one best. The search for that place is
//! the expensive part. It looks at one channel with a lower rate first, and then only close to the best place.

/// Half of a piece, which is also how far the output moves with each one
const STEP: f64 = 0.012;
/// How far a piece may move either way
const SEARCH: f64 = 0.008;
/// The rate for the first search
const COARSE_RATE: u32 = 6_000;

pub struct Stretch {
    speed: f64,
    channels: usize,
    /// Frames
    step: usize,
    search: usize,
    skip: usize,
    window: Vec<f32>,
    input: Vec<f32>,
    mono: Vec<f32>,
    /// The second half of the last piece, faded out
    tail: Vec<f32>,
    /// What would follow the last piece in the input
    ideal: Option<usize>,
    /// Where the next piece should start in `input`, in frames
    position: f64,
    /// Frames that were removed from the start of the input
    removed: u64,
}

impl Stretch {
    #[must_use]
    pub fn new(rate: u32, channels: usize, speed: f64) -> Self {
        let step = ((f64::from(rate) * STEP) as usize).max(8);
        let window = (0..step).map(|at| {
            let phase = (at as f32 + 0.5) / step as f32 * std::f32::consts::PI;
            0.5 - 0.5 * phase.cos()
        });
        Self {
            speed: speed.clamp(0.25, 4.0),
            channels: channels.max(1),
            step,
            search: ((f64::from(rate) * SEARCH) as usize).max(4),
            skip: (rate / COARSE_RATE).max(1) as usize,
            window: window.collect(),
            input: Vec::new(),
            mono: Vec::new(),
            tail: vec![0.0; step * channels.max(1)],
            ideal: None,
            position: 0.0,
            removed: 0,
        }
    }

    /// The input frame that the next output belongs to
    #[must_use]
    pub fn position(&self) -> f64 {
        self.removed as f64 + self.position
    }

    /// Adds input, and appends what can be calculated to `output`.
    pub fn push(&mut self, samples: &[f32], output: &mut Vec<f32>) {
        self.input.extend_from_slice(samples);
        let scale = 1.0 / self.channels as f32;
        self.mono.extend(samples.chunks_exact(self.channels).map(|frame| frame.iter().sum::<f32>() * scale));
        while self.piece(output) {}
        // Keep what the next piece may still look at.
        let keep = (self.position as usize).saturating_sub(self.search).min(self.ideal.unwrap_or(usize::MAX));
        if keep > self.step * 8 {
            let keep = keep.min(self.mono.len());
            self.mono.drain(..keep);
            self.input.drain(..keep * self.channels);
            self.position -= keep as f64;
            self.ideal = self.ideal.map(|ideal| ideal - keep);
            self.removed += keep as u64;
        }
    }

    /// The end of the input: silence pushes the rest out.
    pub fn finish(&mut self, output: &mut Vec<f32>) {
        let missing = (self.mono.len() as f64 - self.position).max(0.0) / self.speed;
        let limit = output.len() + (missing as usize + self.step) * self.channels;
        self.push(&vec![0.0; (self.step * 3 + self.search * 2) * self.channels], output);
        output.truncate(limit);
    }

    fn piece(&mut self, output: &mut Vec<f32>) -> bool {
        let wanted = self.position as usize;
        let last = self.ideal.unwrap_or(0).max(wanted + self.search);
        if last + self.step * 2 > self.mono.len() {
            return false;
        }
        let start = self.ideal.map_or(wanted, |ideal| self.best(wanted, ideal));
        let from = start * self.channels;
        let half = self.step * self.channels;
        let first = &self.input[from..from + half];
        let faded = first.iter().zip(&self.tail).enumerate();
        output.extend(faded.map(|(at, (new, old))| new * self.window[at / self.channels] + old));
        let second = &self.input[from + half..from + half * 2];
        for (at, (tail, sample)) in self.tail.iter_mut().zip(second).enumerate() {
            *tail = sample * (1.0 - self.window[at / self.channels]);
        }
        self.ideal = Some(start + self.step);
        self.position += self.step as f64 * self.speed;
        true
    }

    /// The start near `wanted` that sounds most like what follows at `ideal`
    fn best(&self, wanted: usize, ideal: usize) -> usize {
        let from = wanted.saturating_sub(self.search);
        let to = wanted + self.search;
        let score = |start: usize, skip: usize| {
            let (mut product, mut energy) = (0.0_f32, 1e-6_f32);
            let a = self.mono[ideal..ideal + self.step].iter().step_by(skip);
            let b = self.mono[start..start + self.step].iter().step_by(skip);
            for (a, b) in a.zip(b) {
                product += a * b;
                energy += b * b;
            }
            product / energy.sqrt()
        };
        let search = |from: usize, to: usize, skip: usize, by: usize| {
            let mut best = (f32::MIN, wanted);
            for start in (from..=to).step_by(by) {
                let score = score(start, skip);
                if score > best.0 {
                    best = (score, start);
                }
            }
            best.1
        };
        let near = search(from, to, self.skip, self.skip);
        search(near.saturating_sub(self.skip).max(from), (near + self.skip).min(to), 2, 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::decode::tests::pitch;

    fn tone(rate: u32, hertz: f32, seconds: f32) -> Vec<f32> {
        (0..(rate as f32 * seconds) as usize).map(|at| (at as f32 * hertz * std::f32::consts::TAU / rate as f32).sin() * 0.5).collect()
    }

    #[test]
    fn the_length_changes_and_the_pitch_does_not() {
        for rate in [22_050, 44_100, 48_000] {
            for speed in [0.5, 0.8, 1.25, 1.5, 2.0, 3.0] {
                for hertz in [90.0, 220.0, 440.0] {
                    let input = tone(rate, hertz, 3.0);
                    let mut stretch = Stretch::new(rate, 1, speed);
                    let mut output = Vec::new();
                    for part in input.chunks(1152) {
                        stretch.push(part, &mut output);
                    }
                    stretch.finish(&mut output);
                    let length = output.len() as f64 / f64::from(rate) * speed;
                    assert!((length - 3.0).abs() < 0.1, "{length} s at {speed}");
                    let middle = &output[output.len() / 8..output.len() * 7 / 8];
                    let found = pitch(middle, rate);
                    assert!((found / f64::from(hertz) - 1.0).abs() < 0.01, "{found} Hz instead of {hertz} at {speed}");
                    // The pieces fit: the tone does not get quieter where they meet.
                    let loud = middle.chunks(rate as usize / 40).map(|part| part.iter().fold(0.0_f32, |max, x| max.max(x.abs())));
                    let quietest = loud.fold(1.0_f32, f32::min);
                    assert!(quietest > 0.42, "{quietest} at {speed} and {hertz} Hz");
                }
            }
        }
    }

    #[test]
    fn channels_stay_apart_and_the_place_is_known() {
        let left = tone(44_100, 300.0, 2.0);
        let input: Vec<f32> = left.iter().flat_map(|x| [*x, 0.0]).collect();
        let mut stretch = Stretch::new(44_100, 2, 1.5);
        let mut output = Vec::new();
        stretch.push(&input, &mut output);
        assert!(output.iter().skip(1).step_by(2).all(|x| *x == 0.0));
        let place = output.len() as f64 / 2.0 * 1.5;
        assert!((stretch.position() - place).abs() < 1.0, "{} and {place}", stretch.position());
    }
}
