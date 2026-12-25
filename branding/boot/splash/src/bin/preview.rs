//! Draws the pictures on the PC. Usage: eyahos-preview <out.rgb> <width> <height> <degrees> <start|stop> <from> <seconds> <fps>
//! Writes raw RGB frames for ffmpeg. With "bench" as the first word it measures the drawing instead.
use eyahos::scene::{Scene, Story, Turn, LOOP, PERIOD};
use std::io::Write;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.first().is_some_and(|x| x == "bench") {
        let t0 = std::time::Instant::now();
        let mut s = Scene::new(1200, 1920, Turn::Right);
        s.draw(Story::Start, 0.0);
        println!("first picture {:.1} ms", t0.elapsed().as_secs_f64() * 1e3);
        for (name, from, len) in [("hatching", 0.0, LOOP), ("loop", LOOP, PERIOD)] {
            let (t0, n) = (std::time::Instant::now(), (len * 25.0) as usize);
            let (mut worst, mut drawn, mut px) = (0f64, 0, 0i64);
            for i in 1..=n {
                let f = std::time::Instant::now();
                let d = s.draw(Story::Start, from + i as f32 / 25.0);
                worst = worst.max(f.elapsed().as_secs_f64() * 1e3);
                drawn += !d.is_empty() as usize;
                px += d.iter().map(|r| ((r.x1 - r.x0) * (r.y1 - r.y0)) as i64).sum::<i64>();
            }
            let ms = t0.elapsed().as_secs_f64() * 1e3;
            println!("{name}: {drawn} of {n} frames change, {ms:.1} ms in all, worst {worst:.2} ms, {:.1} MB written", px as f64 * 4e-6);
        }
        return;
    }
    let num = |i: usize| a[i].parse::<f32>().expect("number");
    let (w, h, turn) = (num(1) as i32, num(2) as i32, Turn::from_degrees(num(3) as u32).expect("0, 90, 180 or 270"));
    let story = if a[4] == "stop" { Story::Stop } else { Story::Start };
    let (from, len, fps) = (num(5), num(6), num(7));
    let mut out = std::io::BufWriter::new(std::fs::File::create(&a[0]).expect("output"));
    let mut s = Scene::new(w, h, turn);
    for i in 0..((len * fps).round() as usize).max(1) {
        s.draw(story, from + i as f32 / fps);
        let rgb: Vec<u8> = s.canvas.px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
        out.write_all(&rgb).expect("write");
    }
}
