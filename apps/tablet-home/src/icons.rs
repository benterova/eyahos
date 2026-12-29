// SPDX-License-Identifier: GPL-3.0-only

//! Application icons, album covers and the symbols of this program, all drawn once at their final size.

use crate::canvas::{Image, Mask, premultiply};
use calloop::channel;
use image::imageops::FilterType;
use resvg::{tiny_skia, usvg};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Source {
    /// A name from the icon theme, or a path.
    Icon(String),
    /// A picture that fills a square with round corners.
    Cover(PathBuf),
}

pub struct Request {
    pub source: Source,
    pub size: u32,
    pub theme: String,
}

pub struct Loaded {
    pub source: Source,
    pub size: u32,
    pub image: Option<(i32, i32, Vec<u32>)>,
}

/// Starts the thread that finds and draws icons. It ends when the sender is dropped.
pub fn loader(done: channel::Sender<Loaded>) -> mpsc::Sender<Request> {
    let (requests, queue) = mpsc::channel::<Request>();
    std::thread::Builder::new()
        .name("icons".into())
        .spawn(move || {
            for request in queue {
                let image = match &request.source {
                    Source::Icon(name) => find(name, &request.theme, request.size)
                        .and_then(|path| load(&path, request.size, false)),
                    Source::Cover(path) => load(path, request.size, true),
                };
                let loaded = Loaded {
                    source: request.source,
                    size: request.size,
                    image,
                };
                if done.send(loaded).is_err() {
                    break;
                }
            }
        })
        .expect("cannot start a thread");
    requests
}

fn find(name: &str, theme: &str, size: u32) -> Option<PathBuf> {
    if name.starts_with('/') {
        return Some(PathBuf::from(name)).filter(|path| path.is_file());
    }
    // Some desktop files name an image file, which the theme specification does not allow.
    let name = [".png", ".svg", ".xpm"]
        .iter()
        .find_map(|ending| name.strip_suffix(ending))
        .unwrap_or(name);
    // Prefer a larger image over a blurred one.
    let size = u16::try_from(size)
        .unwrap_or(128)
        .next_power_of_two()
        .max(64);
    let lookup = |theme: &str, svg: bool| {
        let lookup = freedesktop_icons::lookup(name)
            .with_theme(theme)
            .with_size(size);
        if svg { lookup.force_svg() } else { lookup }.find()
    };
    let is_svg = |path: &PathBuf| path.extension().is_some_and(|ending| ending == "svg");
    [theme, "Cosmic", "hicolor"].iter().find_map(|theme| {
        lookup(theme, true)
            .filter(is_svg)
            .or_else(|| lookup(theme, false))
    })
}

fn load(path: &Path, size: u32, cover: bool) -> Option<(i32, i32, Vec<u32>)> {
    // Album covers can be huge. Do not read something that is no picture.
    let data = std::fs::metadata(path)
        .ok()
        .filter(|file| file.is_file() && file.len() < 32 << 20)
        .and_then(|_| std::fs::read(path).ok())?;
    if path
        .extension()
        .is_some_and(|ending| ending == "svg" || ending == "svgz")
    {
        let pixmap = render_svg(&data, size)?;
        let pixels = pixmap
            .pixels()
            .iter()
            .map(|p| u32::from_be_bytes([p.alpha(), p.red(), p.green(), p.blue()]))
            .collect();
        return Some((size as i32, size as i32, pixels));
    }

    let mut reader = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(96 << 20);
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    let filter = FilterType::CatmullRom;
    if !cover {
        // Transparent pixels must not bleed their colour into the edges, so blend after premultiplying.
        let mut picture = picture.into_rgba8();
        for pixel in picture.pixels_mut() {
            let [r, g, b, a] = pixel.0;
            let [_, r, g, b] = premultiply(r, g, b, a).to_be_bytes();
            pixel.0 = [r, g, b, a];
        }
        let picture = image::DynamicImage::from(picture)
            .resize(size, size, filter)
            .into_rgba8();
        let (left, top) = ((size - picture.width()) / 2, (size - picture.height()) / 2);
        let mut pixels = vec![0; (size * size) as usize];
        for (x, y, pixel) in picture.enumerate_pixels() {
            let [r, g, b, a] = pixel.0;
            let pixel = u32::from_be_bytes([a, r.min(a), g.min(a), b.min(a)]);
            pixels[((y + top) * size + x + left) as usize] = pixel;
        }
        return Some((size as i32, size as i32, pixels));
    }

    let picture = picture.resize_to_fill(size, size, filter).into_rgba8();
    let radius = size as f32 * 0.18;
    let pixels = picture
        .enumerate_pixels()
        .map(|(x, y, pixel)| {
            let [r, g, b, a] = pixel.0;
            let inside = |at: u32| {
                let at = at as f32 + 0.5;
                (radius - at.min(size as f32 - at)).max(0.0)
            };
            let coverage = (radius - inside(x).hypot(inside(y)) + 0.5).clamp(0.0, 1.0);
            premultiply(r, g, b, (f32::from(a) * coverage) as u8)
        })
        .collect();
    Some((size as i32, size as i32, pixels))
}

fn render_svg(data: &[u8], size: u32) -> Option<tiny_skia::Pixmap> {
    let tree = usvg::Tree::from_data(data, &usvg::Options::default()).ok()?;
    let mut pixmap = tiny_skia::Pixmap::new(size, size)?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let scale = size as f32 / w.max(h);
    let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(
        (size as f32 - w * scale) / 2.0,
        (size as f32 - h * scale) / 2.0,
    );
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Some(pixmap)
}

impl From<(i32, i32, Vec<u32>)> for Image {
    fn from((w, h, data): (i32, i32, Vec<u32>)) -> Self {
        Self { w, h, data }
    }
}

macro_rules! symbols {
    ($($name:ident = $file:literal),* $(,)?) => {
        /// The symbols of this program. Only their shape counts, the colour comes from the theme.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Symbol { $($name),* }

        impl Symbol {
            #[cfg(test)]
            const ALL: &[Self] = &[$(Self::$name),*];

            const fn data(self) -> &'static [u8] {
                match self {
                    $(Self::$name => include_bytes!(concat!("../data/ui/", $file, ".svg"))),*
                }
            }
        }
    };
}

symbols! {
    Battery = "battery",
    Bell = "bell",
    Charging = "charging",
    Check = "check",
    Close = "close",
    Download = "download",
    Edit = "edit",
    Grip = "grip",
    Hand = "hand",
    Heart = "heart",
    HeartFilled = "heart-filled",
    Hide = "hide",
    Minus = "minus",
    NewWindow = "new-window",
    Muted = "muted",
    Next = "next",
    Note = "note",
    Open = "open",
    Pause = "pause",
    Pin = "pin",
    Play = "play",
    Power = "power",
    Previous = "previous",
    Recents = "recents",
    Search = "search",
    Settings = "settings",
    Show = "show",
    Speaker = "speaker",
    Storage = "storage",
    Wallpaper = "wallpaper",
    Windows = "windows",
}

pub fn symbol(symbol: Symbol, size: u32) -> Mask {
    let data = render_svg(symbol.data(), size)
        .map(|pixmap| pixmap.pixels().iter().map(|pixel| pixel.alpha()).collect())
        .unwrap_or_else(|| vec![0; (size * size) as usize]);
    Mask {
        w: size as i32,
        h: size as i32,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_symbol_can_be_drawn() {
        for name in Symbol::ALL {
            let mask = symbol(*name, 36);
            let ink = mask.data.iter().filter(|coverage| **coverage > 128).count();
            assert!(ink > 30, "{name:?} is nearly empty: {ink}");
        }
    }
}
