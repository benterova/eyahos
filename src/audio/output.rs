// SPDX-License-Identifier: GPL-3.0-only

//! The connection to PipeWire. Its thread takes samples out of a queue without ever waiting for the other side.

use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::thread::JoinHandle;

/// Seconds of sound that are prepared. The decoder sleeps for most of that time.
pub const QUEUE: f64 = 4.0;
/// A change of the volume takes this long, so that it does not click.
const RAMP: f32 = 0.03;

/// What both sides see
#[derive(Debug)]
pub struct Shared {
    pub rate: u32,
    pub channels: usize,
    /// Frames that left the queue, thrown away ones included
    read: AtomicU64,
    /// Frames before this one are thrown away
    skip: AtomicU64,
    gain: AtomicU32,
    /// Seconds for the next change of the gain
    ramp: AtomicU32,
    /// The gain that is used now
    level: AtomicU32,
    failed: AtomicBool,
}

impl Shared {
    #[must_use]
    pub fn new(rate: u32, channels: usize) -> Self {
        Self {
            rate,
            channels,
            read: AtomicU64::new(0),
            skip: AtomicU64::new(0),
            gain: AtomicU32::new(1.0_f32.to_bits()),
            ramp: AtomicU32::new(RAMP.to_bits()),
            level: AtomicU32::new(0),
            failed: AtomicBool::new(false),
        }
    }

    /// Whether the output is silent after a fade
    #[must_use]
    pub fn quiet(&self) -> bool {
        self.level.load(Ordering::Acquire) == 0.0_f32.to_bits()
    }

    /// Whether old content still waits to be thrown away
    #[must_use]
    pub fn skipping(&self) -> bool {
        self.read.load(Ordering::Acquire) < self.skip.load(Ordering::Acquire)
    }

    /// The frame that is played now
    #[must_use]
    pub fn read(&self) -> u64 {
        self.read.load(Ordering::Acquire).max(self.skip.load(Ordering::Acquire))
    }

    pub fn skip_to(&self, frame: u64) {
        self.skip.store(frame, Ordering::Release);
    }

    pub fn set_gain(&self, gain: f32, seconds: Option<f32>) {
        self.ramp.store(seconds.unwrap_or(RAMP).max(0.001).to_bits(), Ordering::Release);
        self.gain.store(gain.to_bits(), Ordering::Release);
    }

    #[must_use]
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
}

/// Takes samples out of the queue. This part runs in the real-time thread: no locks, no memory, no system calls.
pub struct Source {
    queue: Consumer<f32>,
    shared: Arc<Shared>,
    gain: f32,
}

impl Source {
    #[must_use]
    pub fn new(shared: Arc<Shared>) -> (Self, Producer<f32>) {
        let size = (f64::from(shared.rate) * QUEUE) as usize * shared.channels;
        let (producer, queue) = RingBuffer::new(size);
        (Self { queue, shared, gain: 0.0 }, producer)
    }

    /// Fills a buffer of 32-bit floats. What is missing becomes silence.
    pub fn fill(&mut self, bytes: &mut [u8]) {
        let channels = self.shared.channels;
        let mut read = self.shared.read.load(Ordering::Relaxed);
        let skip = self.shared.skip.load(Ordering::Acquire);
        if read < skip {
            let frames = ((skip - read) as usize).min(self.queue.slots() / channels);
            if let Ok(chunk) = self.queue.read_chunk(frames * channels) {
                chunk.commit_all();
                read += frames as u64;
            }
            // Whatever comes now starts softly.
            self.gain = 0.0;
        }
        let target = f32::from_bits(self.shared.gain.load(Ordering::Acquire));
        let ramp = f32::from_bits(self.shared.ramp.load(Ordering::Acquire));
        let step = 1.0 / (ramp * self.shared.rate as f32);
        let frames = bytes.len() / (4 * channels);
        let ready = if read < skip { 0 } else { frames.min(self.queue.slots() / channels) };
        let mut out = bytes.chunks_exact_mut(4);
        if let Ok(chunk) = self.queue.read_chunk(ready * channels) {
            for (at, sample) in chunk.into_iter().enumerate() {
                if at % channels == 0 {
                    self.gain += (target - self.gain).clamp(-step, step);
                }
                if let Some(out) = out.next() {
                    out.copy_from_slice(&(sample * self.gain).to_le_bytes());
                }
            }
            read += ready as u64;
        }
        for out in out {
            out.fill(0);
        }
        self.shared.level.store(self.gain.to_bits(), Ordering::Release);
        self.shared.read.store(read, Ordering::Release);
    }
}

enum Command {
    Active(bool),
    Quit,
}

pub struct Output {
    pub shared: Arc<Shared>,
    commands: pw::channel::Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl Output {
    /// Connects to PipeWire. The stream is paused at first.
    #[must_use]
    pub fn new(rate: u32, channels: usize) -> (Self, Producer<f32>) {
        let shared = Arc::new(Shared::new(rate, channels));
        let (source, producer) = Source::new(shared.clone());
        let (commands, receiver) = pw::channel::channel();
        let state = shared.clone();
        let thread = std::thread::Builder::new().name("output".into()).spawn(move || {
            if let Err(err) = run(source, &state, receiver) {
                tracing::error!("no connection to PipeWire: {err}");
            }
            state.failed.store(true, Ordering::Release);
        });
        if thread.is_err() {
            shared.failed.store(true, Ordering::Release);
        }
        (Self { shared, commands, thread: thread.ok() }, producer)
    }

    pub fn set_active(&self, active: bool) {
        if self.commands.send(Command::Active(active)).is_err() {
            self.shared.failed.store(true, Ordering::Release);
        }
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(source: Source, shared: &Arc<Shared>, commands: pw::channel::Receiver<Command>) -> Result<(), pw::Error> {
    pw::init();
    let main_loop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&main_loop, None)?;
    let core = context.connect_rc(None)?;
    let quit = {
        let (main_loop, shared) = (main_loop.clone(), shared.clone());
        move || {
            shared.failed.store(true, Ordering::Release);
            main_loop.quit();
        }
    };
    let lost = quit.clone();
    let _core = core.add_listener_local().error(move |id, _, _, message| {
        tracing::warn!("PipeWire: {message}");
        // 0 is the connection itself.
        if id == 0 {
            lost();
        }
    }).register();

    let (rate, channels) = (shared.rate, shared.channels);
    let stream = pw::stream::StreamRc::new(
        core,
        "Audiobook",
        properties! {
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CATEGORY => "Playback",
            *pw::keys::MEDIA_ROLE => "Music",
            *pw::keys::MEDIA_NAME => "Audiobook",
            *pw::keys::NODE_NAME => crate::paths::APP_ID,
            *pw::keys::APP_NAME => "Audiobooks",
            *pw::keys::APP_ID => crate::paths::APP_ID,
            *pw::keys::APP_ICON_NAME => crate::paths::APP_ID,
            // Nobody waits for this sound, so the processor may sleep longer.
            *pw::keys::NODE_LATENCY => format!("{}/{rate}", rate / 10),
        },
    )?;
    let _listener = stream
        .add_local_listener_with_user_data(source)
        .state_changed(move |_, _, _, new| {
            if let pw::stream::StreamState::Error(message) = new {
                tracing::warn!("the stream failed: {message}");
                quit();
            }
        })
        .process(move |stream, source| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let wanted = usize::try_from(buffer.requested()).unwrap_or(0);
            let Some(data) = buffer.datas_mut().first_mut() else {
                return;
            };
            let stride = 4 * channels;
            let size = data.data().map_or(0, |bytes| {
                let frames = bytes.len() / stride;
                let frames = if wanted > 0 { frames.min(wanted) } else { frames };
                source.fill(&mut bytes[..frames * stride]);
                frames * stride
            });
            let chunk = data.chunk_mut();
            *chunk.offset_mut() = 0;
            *chunk.stride_mut() = stride as i32;
            *chunk.size_mut() = size as u32;
        })
        .register()?;

    let mut format = spa::param::audio::AudioInfoRaw::new();
    format.set_format(spa::param::audio::AudioFormat::F32LE);
    format.set_rate(rate);
    format.set_channels(channels as u32);
    let mut position = [0; spa::param::audio::MAX_CHANNELS];
    match channels {
        1 => position[0] = spa::sys::SPA_AUDIO_CHANNEL_MONO,
        _ => {
            position[0] = spa::sys::SPA_AUDIO_CHANNEL_FL;
            position[1] = spa::sys::SPA_AUDIO_CHANNEL_FR;
        }
    }
    format.set_position(position);
    let format = spa::pod::Value::Object(spa::pod::Object {
        type_: spa::sys::SPA_TYPE_OBJECT_Format,
        id: spa::sys::SPA_PARAM_EnumFormat,
        properties: format.into(),
    });
    let bytes = spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &format)
        .map_err(|_| pw::Error::CreationFailed)?
        .0
        .into_inner();
    let mut params = [spa::pod::Pod::from_bytes(&bytes).ok_or(pw::Error::CreationFailed)?];
    use pw::stream::StreamFlags;
    stream.connect(
        spa::utils::Direction::Output,
        None,
        StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS | StreamFlags::RT_PROCESS | StreamFlags::INACTIVE,
        &mut params,
    )?;

    let _commands = commands.attach(main_loop.loop_(), {
        let main_loop = main_loop.clone();
        let stream = stream.clone();
        move |command| match command {
            Command::Active(active) => {
                if let Err(err) = stream.set_active(active) {
                    tracing::warn!("the stream does not obey: {err}");
                }
            }
            Command::Quit => main_loop.quit(),
        }
    });
    main_loop.run();
    let _ = stream.disconnect();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floats(bytes: &[u8]) -> Vec<f32> {
        bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
    }

    #[test]
    fn samples_come_in_order_and_old_ones_are_skipped() {
        let shared = Arc::new(Shared::new(1000, 2));
        let (mut source, mut queue) = Source::new(shared.clone());
        let mut bytes = vec![1; 100 * 8];
        source.fill(&mut bytes);
        assert!(floats(&bytes).iter().all(|x| *x == 0.0));
        assert_eq!(shared.read(), 0);
        for at in 0..200 {
            queue.push(at as f32).unwrap();
            queue.push(-1.0).unwrap();
        }
        source.fill(&mut bytes);
        assert_eq!(shared.read(), 100);
        // The volume rises within 30 ms.
        assert_eq!(floats(&bytes)[50 * 2], 50.0);
        assert!(floats(&bytes)[2] < 0.1);
        // 150 more are waiting, and only the last 10 are wanted.
        shared.skip_to(190);
        assert_eq!(shared.read(), 190);
        source.fill(&mut bytes);
        assert_eq!(shared.read(), 200);
        assert_eq!(floats(&bytes)[20..], [0.0; 180]);
    }
}
