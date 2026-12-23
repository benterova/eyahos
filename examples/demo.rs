//! Fills `~/Audiobooks` and `~/Downloads` for tests of the window: `demo <folder with m.mp3 and lc.m4a> <number of books>`
//! Titles, names and pictures are made up here.

use image::{Rgb, RgbImage};
use std::fs;
use std::path::Path;

const FIRST: [&str; 12] = ["Ada", "Bruno", "Clara", "Dario", "Edith", "Felix", "Greta", "Hugo", "Ines", "Jonas", "Klara", "Leo"];
const LAST: [&str; 9] = ["Example", "Sample", "Placeholder", "Testwood", "Mockford", "Dummerson", "Specimen", "Fixture", "Stubbs"];
const WORDS: [&str; 16] = ["Rain", "Harbour", "Lantern", "Orchard", "Winter", "Glass", "Mountain", "Letter", "River", "Garden", "Clock", "Island", "Paper", "Silence", "Bridge", "Morning"];

fn picture(seed: usize) -> RgbImage {
    let base = [[196, 84, 60], [38, 92, 128], [222, 170, 74], [62, 116, 88], [120, 72, 132], [214, 206, 188], [30, 40, 66]][seed % 7].map(|x: i32| x as f32);
    let other = [[250, 214, 150], [240, 240, 232], [44, 52, 80], [236, 120, 90]][seed / 7 % 4].map(|x: i32| x as f32);
    let (cx, cy, r) = (0.3 + (seed * 37 % 40) as f32 / 100.0, 0.3 + (seed * 53 % 40) as f32 / 100.0, 0.14 + (seed * 17 % 18) as f32 / 100.0);
    let high = if seed % 5 == 0 { 900 } else { 600 };
    RgbImage::from_fn(600, high, |x, y| {
        let (x, y) = (x as f32 / 600.0, y as f32 / high as f32);
        let hill = 0.72 + 0.08 * ((x * 6.0 + seed as f32).sin() + (x * 11.0).cos() * 0.4);
        let inside = (x - cx).powi(2) + (y - cy).powi(2) < r * r;
        let share = if y > hill { 0.55 } else if inside { 1.0 } else { 0.12 * (1.0 - y) };
        Rgb([0, 1, 2].map(|c| (base[c] * (1.0 - share * if y > hill { 1.0 } else { 0.9 }) + if y > hill { 0.0 } else { other[c] * share }).clamp(0.0, 255.0) as u8))
    })
}

fn link(from: &Path, to: &Path) {
    fs::create_dir_all(to.parent().unwrap()).unwrap();
    fs::hard_link(from, to).or_else(|_| fs::copy(from, to).map(drop)).unwrap();
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let home = std::env::home_dir().unwrap();
    let (root, downloads) = (home.join("Audiobooks"), home.join("Downloads"));
    fs::create_dir_all(&root).unwrap();
    // Links need the file on the same disk.
    let (mp3, m4a) = (home.join(".source.mp3"), home.join(".source.m4a"));
    fs::copy(format!("{}/m.mp3", args[0]), &mp3).unwrap();
    fs::copy(format!("{}/lc.m4a", args[0]), &m4a).unwrap();
    for at in 0..args[1].parse().unwrap() {
        let author = format!("{} {}", FIRST[at * 5 % 12], LAST[at % 9]);
        let (a, b) = (WORDS[at * 7 % 16], WORDS[(at / 3 + 5) % 16]);
        let title = match at % 6 {
            0 => format!("The {a} and the {b}"),
            1 => format!("{a}"),
            2 => format!("A Short History of the {a} at the End of the {b}"),
            3 => format!("Beyond the {b}"),
            4 => format!("{a} {b}"),
            _ => format!("What the {a} Said"),
        } + &if at >= 48 { format!(" {}", at / 48 + 1) } else { String::new() };
        let folder = if at % 4 == 0 { root.join(&author).join(format!("{a} Tales")).join(format!("{} - {title}", at % 5 + 1)) } else { root.join(&author).join(&title) };
        if at % 3 == 0 {
            link(&m4a, &folder.join(format!("{title}.m4b")));
        } else {
            for part in 1..=(at % 9 + 4) {
                link(&mp3, &folder.join(format!("{part:02} - {}.mp3", if at % 2 == 0 { format!("The {}", WORDS[(at + part) % 16]) } else { format!("Chapter {part}") })));
            }
        }
        if at % 4 != 3 {
            picture(at).save(folder.join("cover.jpg")).unwrap();
        }
    }
    fs::write(root.join("Bought Book.aax"), b"locked").unwrap();
    fs::write(root.join("Half a Download.mp3"), b"nothing").unwrap();
    for part in 1..=6 {
        link(&mp3, &downloads.join(format!("The Quiet Station (Unabridged)/Disc 1/{part:02}.mp3")));
        link(&mp3, &downloads.join(format!("night_train_{part:02}.mp3")));
    }
    link(&m4a, &downloads.join("Paul Placeholder - Seven Lighthouses.m4b"));
    fs::write(downloads.join("invoice.pdf"), b"x").unwrap();
    let mut zip = zip::ZipWriter::new(fs::File::create(downloads.join("Winter Stories.zip")).unwrap());
    for part in 1..=3 {
        zip.start_file(format!("Winter Stories/{part}.mp3"), zip::write::SimpleFileOptions::default()).unwrap();
        std::io::copy(&mut fs::File::open(&mp3).unwrap(), &mut zip).unwrap();
    }
    zip.finish().unwrap();
}
