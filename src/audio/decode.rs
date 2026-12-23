// SPDX-License-Identifier: GPL-3.0-only

//! Decodes files, with Rust code only: Symphonia for most formats, `symphonia-opus` for Opus and `rusty_aac` for
//! HE-AAC, which Symphonia plays without its upper half.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::LazyLock;
use symphonia::core::codecs::audio::well_known::CODEC_ID_AAC;
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::common::{Limit, Tier};
use symphonia::core::errors::{Error, Result};
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::packet::Packet;
use symphonia::core::units::{Time, TimeBase};

/// Damaged packets in a row after which a file is given up
const MAX_BAD: u32 = 200;
/// Larger MP3 files are not read from the start to find a place, if their bit rate is constant
const LARGE: u64 = 24 << 20;

static CODECS: LazyLock<CodecRegistry> = LazyLock::new(|| {
    let mut codecs = CodecRegistry::new();
    symphonia::default::register_enabled_codecs(&mut codecs);
    codecs.register_audio_decoder_at_tier::<symphonia_opus::OpusDecoder>(Tier::Fallback);
    codecs
});

pub fn open_format(path: &Path) -> Result<Box<dyn FormatReader>> {
    let source = MediaSourceStream::new(Box::new(File::open(path)?), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|extension| extension.to_str()) {
        hint.with_extension(extension);
    }
    let meta = MetadataOptions::default().limit_tag_bytes(Limit::Maximum(1 << 20)).limit_visual_bytes(Limit::Maximum(24 << 20));
    symphonia::default::get_probe().probe(&hint, source, FormatOptions::default(), meta)
}

enum Codec {
    Symphonia(Box<dyn AudioDecoder>),
    Aac { decoder: Box<rusty_aac::AacDecoder>, config: Vec<u8> },
}

/// An open file that gives samples
pub struct Decoder {
    format: Box<dyn FormatReader>,
    codec: Codec,
    track: u32,
    base: TimeBase,
    pub rate: u32,
    pub channels: usize,
    samples: Vec<f32>,
    /// What is in `samples` already. Opening decodes the first packet to learn the real rate.
    waiting: bool,
    /// Where `samples` starts, in seconds
    time: f64,
    /// Where to start after a seek. Everything before is dropped.
    from: Option<f64>,
    coarse: bool,
    bad: u32,
}

/// Whether the decoder of Symphonia would lose half of the frequencies. HE-AAC has either a config that says so, or a low
/// rate and the extension in the stream.
fn is_he_aac(params: &AudioCodecParameters) -> bool {
    let config = params.extra_data.as_deref().unwrap_or_default();
    let object = config.first().map_or(0, |byte| byte >> 3);
    let rate = params.sample_rate.unwrap_or(0);
    params.codec == CODEC_ID_AAC && (object == 5 || object == 29 || rate <= 24_000 || config.len() > 4)
}

impl Decoder {
    /// Opens a file at a place in seconds.
    pub fn open(path: &Path, at: f64) -> Result<Self> {
        let format = open_format(path)?;
        let track = format.default_track(TrackType::Audio).ok_or(Error::Unsupported("there is no sound in it"))?;
        let params = track.codec_params.as_ref().and_then(|params| params.audio());
        let params = params.ok_or(Error::Unsupported("the kind of sound is unknown"))?.clone();
        let (id, base) = (track.id, track.time_base.ok_or(Error::Unsupported("there are no times in it"))?);
        let codec = if is_he_aac(&params) {
            let config = params.extra_data.as_deref().unwrap_or_default().to_vec();
            Codec::Aac { decoder: aac(&config)?, config }
        } else {
            Codec::Symphonia(CODECS.make_audio_decoder(&params, &AudioDecoderOptions::default())?)
        };
        let is_mp3 = path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("mp3"));
        let mut decoder = Self {
            format,
            codec,
            track: id,
            base,
            rate: 0,
            channels: 0,
            samples: Vec::new(),
            waiting: false,
            time: 0.0,
            from: None,
            coarse: is_mp3 && constant_rate(path).unwrap_or(false),
            bad: 0,
        };
        if at > 0.0 {
            decoder.seek(at)?;
        }
        decoder.waiting = decoder.fill()?;
        if decoder.rate == 0 || decoder.channels == 0 {
            return Err(Error::DecodeError("nothing in it can be decoded"));
        }
        Ok(decoder)
    }

    pub fn seek(&mut self, at: f64) -> Result<()> {
        // The bit reservoir of MP3 and the overlap of the others need a little time before the place.
        let early = Time::try_from_secs_f64((at - 0.1).max(0.0)).unwrap_or_default();
        let mode = if self.coarse { SeekMode::Coarse } else { SeekMode::Accurate };
        self.format.seek(mode, SeekTo::Time { time: early, track_id: Some(self.track) })?;
        match &mut self.codec {
            Codec::Symphonia(decoder) => decoder.reset(),
            Codec::Aac { decoder, config } => *decoder = aac(config)?,
        }
        self.waiting = false;
        self.from = Some(at);
        self.bad = 0;
        Ok(())
    }

    /// The next samples, interleaved, and the time of the first one. `None` is the end of the file.
    pub fn next(&mut self) -> Result<Option<(&[f32], f64)>> {
        if !std::mem::take(&mut self.waiting) && !self.fill()? {
            return Ok(None);
        }
        Ok(Some((&self.samples, self.time)))
    }

    fn fill(&mut self) -> Result<bool> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => return Ok(false),
                Err(Error::IoError(err)) if err.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(false),
                Err(err) => return Err(err),
            };
            if packet.track_id != self.track {
                continue;
            }
            match self.decode(&packet) {
                Ok(()) => self.bad = 0,
                // One bad place in a long file is a click, not the end of the book.
                Err(Error::DecodeError(what)) => {
                    self.bad += 1;
                    if self.bad == 1 {
                        tracing::debug!("a packet cannot be decoded: {what}");
                    }
                    if self.bad > MAX_BAD {
                        return Err(Error::DecodeError("too much of it is damaged"));
                    }
                    continue;
                }
                Err(err) => return Err(err),
            }
            self.time = self.base.calc_time_saturating(packet.pts).as_secs_f64();
            if let Some(from) = self.from {
                let early = ((from - self.time) * f64::from(self.rate)).round().max(0.0) as usize * self.channels;
                if early >= self.samples.len() {
                    continue;
                }
                self.samples.drain(..early);
                self.time = self.time.max(from);
                self.from = None;
            }
            if !self.samples.is_empty() {
                return Ok(true);
            }
        }
    }

    fn decode(&mut self, packet: &Packet) -> Result<()> {
        match &mut self.codec {
            Codec::Symphonia(decoder) => {
                let buffer = decoder.decode(packet)?;
                (self.rate, self.channels) = (buffer.spec().rate(), buffer.spec().channels().count());
                buffer.copy_to_vec_interleaved(&mut self.samples);
            }
            Codec::Aac { decoder, .. } => {
                let audio = decoder.decode(&packet.data, None).map_err(|_| Error::DecodeError("bad AAC"))?;
                (self.rate, self.channels, self.samples) = (audio.sample_rate, audio.channels.into(), audio.samples);
                // Symphonia leaves this to the decoder. The times are those of the core, with half the rate.
                let trim = |length| (self.base.calc_duration_saturating(length).as_secs_f64() * f64::from(self.rate)).round() as usize * self.channels;
                let (start, end) = (trim(packet.trim_start), trim(packet.trim_end));
                self.samples.truncate(self.samples.len().saturating_sub(end));
                self.samples.drain(..start.min(self.samples.len()));
            }
        }
        if self.channels > 0 {
            self.samples.truncate(self.samples.len() / self.channels * self.channels);
        }
        // Damaged floating point data must not reach the loudspeaker.
        for sample in &mut self.samples {
            *sample = if sample.is_finite() { sample.clamp(-4.0, 4.0) } else { 0.0 };
        }
        Ok(())
    }
}

fn aac(config: &[u8]) -> Result<Box<rusty_aac::AacDecoder>> {
    rusty_aac::AacDecoder::with_config_bytes(config).map(Box::new).map_err(|_| Error::Unsupported("this kind of AAC is not supported"))
}

/// Whether a place in a large MP3 file can be calculated. Then all frames have the same rate, and nothing says otherwise.
fn constant_rate(path: &Path) -> std::io::Result<bool> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    if size < LARGE {
        return Ok(false);
    }
    let mut buffer = vec![0; 4096];
    let mut rate = None;
    for part in 1..16 {
        file.seek(SeekFrom::Start(size / 16 * part))?;
        file.read_exact(&mut buffer)?;
        // Two frames in a row with the length that the first one gives
        let found = (0..buffer.len() - 4).find_map(|at| {
            let (length, bits) = frame(&buffer[at..])?;
            let (_, next) = frame(buffer.get(at + length..)?)?;
            (bits == next).then_some(bits)
        });
        if found.is_none() || rate.is_some_and(|rate| Some(rate) != found) {
            return Ok(false);
        }
        rate = found;
    }
    Ok(true)
}

/// Length and bit rate of the MPEG layer III frame that starts here
fn frame(bytes: &[u8]) -> Option<(usize, u32)> {
    let [0xff, b, c, _] = *bytes.get(..4)? else {
        return None;
    };
    let version = b >> 3 & 3;
    if b >> 5 != 7 || b >> 1 & 3 != 1 || version == 1 {
        return None;
    }
    let rates: [u32; 14] = if version == 3 {
        [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320]
    } else {
        [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160]
    };
    let bits = *rates.get(usize::from(c >> 4).checked_sub(1)?)? * 1000;
    let sample_rate = *[44_100, 48_000, 32_000].get(usize::from(c >> 2 & 3))? >> match version { 3 => 0, 2 => 1, _ => 2 };
    let samples = if version == 3 { 144 } else { 72 };
    Some(((samples * bits / sample_rate + u32::from(c >> 1 & 1)) as usize, bits))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::media::tests::data;

    /// The frequency of a tone, from the places where it passes zero
    pub fn pitch(samples: &[f32], rate: u32) -> f64 {
        let ups: Vec<usize> = samples.windows(2).enumerate().filter(|(_, pair)| pair[0] < 0.0 && pair[1] >= 0.0).map(|(at, _)| at).collect();
        let (first, last) = (ups[0], ups[ups.len() - 1]);
        (ups.len() - 1) as f64 / ((last - first) as f64 / f64::from(rate))
    }

    /// The left channel from a place on, and the time of its first sample
    fn left(name: &str, at: f64) -> (Vec<f32>, f64, u32) {
        let mut decoder = Decoder::open(&data(name), at).unwrap();
        let (mut all, mut start) = (Vec::new(), None);
        let channels = decoder.channels;
        while let Some((samples, time)) = decoder.next().unwrap() {
            start.get_or_insert(time);
            all.extend(samples.iter().step_by(channels));
        }
        (all, start.unwrap(), decoder.rate)
    }

    #[test]
    fn every_format_gives_its_tone() {
        for (name, rate, length) in [
            ("cbr.mp3", 44_100, 4.0),
            ("vbr.mp3", 44_100, 4.0),
            ("vorbis.ogg", 44_100, 4.0),
            ("opus.opus", 48_000, 4.0),
            ("speech.opus", 48_000, 4.0),
            ("flac.flac", 22_050, 4.0),
            ("lc.m4a", 44_100, 4.0),
            ("he.m4a", 44_100, 4.0),
            ("hev2.m4a", 44_100, 4.0),
            ("chapters.m4b", 44_100, 8.0),
        ] {
            let (samples, start, found) = left(name, 0.0);
            assert_eq!(found, rate, "{name}");
            assert!(start.abs() < 0.06, "{name} starts at {start}");
            let seconds = samples.len() as f64 / f64::from(rate);
            // The encoder of the HE-AAC files does not say how much it added at the end.
            assert!((seconds - length).abs() < 0.2, "{name} has {seconds} s");
            let middle = &samples[samples.len() / 4..samples.len() * 3 / 4];
            assert!((pitch(middle, rate) - 440.0).abs() < 1.0, "{name}: {} Hz", pitch(middle, rate));
        }
    }

    #[test]
    fn a_place_is_found() {
        for name in ["cbr.mp3", "vbr.mp3", "vorbis.ogg", "opus.opus", "flac.flac", "lc.m4a", "he.m4a"] {
            let whole = left(name, 0.0).0.len() as f64;
            let (samples, start, rate) = left(name, 2.5);
            assert!((start - 2.5).abs() < 0.001, "{name} starts at {start}");
            let rest = whole / f64::from(rate) - 2.5;
            assert!((samples.len() as f64 / f64::from(rate) - rest).abs() < 0.12, "{name}");
        }
    }

    #[test]
    fn broken_files_do_not_stop_the_program() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["chapters.m4b", "cbr.mp3", "vorbis.ogg", "opus.opus", "speech.opus", "flac.flac", "he.m4a", "hev2.m4a"] {
            let whole = std::fs::read(data(name)).unwrap();
            let path = dir.path().join(name);
            let mut seed = 3_u64;
            for round in 0..40 {
                let mut bytes = whole.clone();
                if round % 4 == 0 {
                    bytes.truncate(whole.len() * round / 40);
                }
                for _ in 0..if bytes.is_empty() { 0 } else { round } {
                    seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                    let at = (seed >> 33) as usize % bytes.len();
                    bytes[at] = (seed >> 24) as u8;
                }
                std::fs::write(&path, &bytes).unwrap();
                // The engine catches panics of the decoders in the same way.
                let _ = std::panic::catch_unwind(|| {
                    if let Ok(mut decoder) = Decoder::open(&path, f64::from(round as u32 % 3)) {
                        let mut packets = 0;
                        while let Ok(Some(_)) = decoder.next() {
                            packets += 1;
                            assert!(packets < 100_000, "{name} does not end");
                        }
                    }
                });
            }
        }
    }

    #[test]
    fn frames_of_mp3() {
        // MPEG 1, 128 kbit/s, 44.1 kHz without padding
        assert_eq!(frame(&[0xff, 0xfb, 0x90, 0x00]), Some((417, 128_000)));
        // MPEG 2, 64 kbit/s, 22.05 kHz with padding
        assert_eq!(frame(&[0xff, 0xf3, 0x82, 0x00]), Some((209, 64_000)));
        assert_eq!(frame(b"ID3\x03"), None);
    }
}
