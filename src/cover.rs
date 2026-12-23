// SPDX-License-Identifier: GPL-3.0-only

//! Loads album covers from files.

use cosmic::widget::image::Handle;
use std::io::Cursor;
use std::path::{Path, PathBuf};

/// Width and height in pixels: enough for the card on a screen with a scale of 2.
const SIZE: u32 = 160;
/// Of the round corners, as a part of the width.
const RADIUS: f32 = 0.18;
const MAX_BYTES: u64 = 32 << 20;

/// The path of a `file://` address. Covers from the network are not loaded.
pub fn file_path(url: &str) -> Option<PathBuf> {
    let path = url.strip_prefix("file://")?;
    let mut bytes = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let Some((first, tail)) = rest.split_first() {
        let code = (*first == b'%')
            .then(|| tail.get(..2))
            .flatten()
            .and_then(|code| u8::from_str_radix(std::str::from_utf8(code).ok()?, 16).ok());
        bytes.push(code.unwrap_or(*first));
        rest = if code.is_some() { &tail[2..] } else { tail };
    }
    Some(PathBuf::from(String::from_utf8(bytes).ok()?))
}

/// Reads a cover and makes it small and square. Decoding takes a while, so do not call this in the thread that draws.
pub fn load(path: &Path) -> Option<Handle> {
    // The path comes from another program. Do not read something that is no file, or a huge one.
    let file = std::fs::metadata(path).ok()?;
    if !file.is_file() || file.len() > MAX_BYTES {
        return None;
    }
    let data = std::fs::read(path).ok()?;
    let mut reader = image::ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(96 << 20);
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    // A video has a wide preview. The card shows the middle of it.
    let side = picture.width().min(picture.height());
    let left = (picture.width() - side) / 2;
    let top = (picture.height() - side) / 2;
    let mut picture = picture
        .crop_imm(left, top, side, side)
        .thumbnail_exact(SIZE, SIZE)
        .into_rgba8();
    // The image widget can round corners as well, but it leaves a bright edge.
    for (x, y, pixel) in picture.enumerate_pixels_mut() {
        pixel.0[3] = (f32::from(pixel.0[3]) * coverage(x, y)) as u8;
    }
    Some(Handle::from_rgba(SIZE, SIZE, picture.into_raw()))
}

/// How much of a pixel is inside of the round corners.
fn coverage(x: u32, y: u32) -> f32 {
    let (size, radius) = (SIZE as f32, SIZE as f32 * RADIUS);
    let into_corner = |at: u32| {
        let at = at as f32 + 0.5;
        (radius - at.min(size - at)).max(0.0)
    };
    (radius - into_corner(x).hypot(into_corner(y)) + 0.5).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_become_paths() {
        let path = file_path("file:///tmp/Album%20Art/a%C3%A9.png").unwrap();
        assert_eq!(path, PathBuf::from("/tmp/Album Art/a\u{e9}.png"));
        assert_eq!(file_path("file:///a%zz"), Some(PathBuf::from("/a%zz")));
        assert_eq!(file_path("https://example.org/a.png"), None);
    }

    #[test]
    fn corners_are_round() {
        let end = SIZE - 1;
        for (x, y) in [(0, 0), (end, 0), (0, end), (end, end)] {
            assert_eq!(coverage(x, y), 0.0);
        }
        for (x, y) in [(SIZE / 2, 0), (0, SIZE / 2), (end, SIZE / 2), (20, 20)] {
            assert_eq!(coverage(x, y), 1.0);
        }
    }

    #[test]
    fn a_cover_must_be_a_picture_in_a_file() {
        for path in ["/dev/zero", "/tmp", "/proc/self/cmdline", "/does/not/exist"] {
            assert!(load(Path::new(path)).is_none(), "{path}");
        }
    }
}
