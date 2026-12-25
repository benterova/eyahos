//! Decodes a file and tells how long that took: `decode <file> [speed] [start] [raw output]`

use audiobooks::audio::decode::Decoder;
use audiobooks::audio::stretch::Stretch;
use std::io::Write;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |at: usize, or: f64| args.get(at).and_then(|x| x.parse().ok()).unwrap_or(or);
    let (speed, start) = (number(1, 1.0), number(2, 0.0));
    let begin = Instant::now();
    let mut decoder = Decoder::open(args[0].as_ref(), start).expect("cannot open the file");
    let opened = begin.elapsed();
    let (rate, channels) = (decoder.rate, decoder.channels);
    let mut raw = args.get(3).map(|path| std::fs::File::create(path).expect("cannot write"));
    let mut stretch = Stretch::new(rate, channels, speed);
    let (mut frames, mut buffer) = (0, Vec::new());
    while let Some((samples, _)) = decoder.next().expect("cannot decode") {
        frames += samples.len() / channels;
        buffer.clear();
        if speed == 1.0 {
            buffer.extend_from_slice(samples);
        } else {
            stretch.push(samples, &mut buffer);
        }
        if let Some(raw) = &mut raw {
            let bytes: Vec<u8> = buffer.iter().flat_map(|x| x.to_le_bytes()).collect();
            raw.write_all(&bytes).expect("cannot write");
        }
    }
    let (seconds, time) = (frames as f64 / f64::from(rate), begin.elapsed().as_secs_f64());
    println!("{rate} Hz, {channels} channels, {seconds:.1} s; opened in {opened:.1?}, {:.3} % of one core at speed {speed}", time / seconds * speed * 100.0);
}
