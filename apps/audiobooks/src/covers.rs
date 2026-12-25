// SPDX-License-Identifier: GPL-3.0-only

//! Covers in the sizes in which they are shown, kept as files. Books without one get a picture with a colour of their own.

use crate::library::Book;
use crate::media;
use crate::paths::{self, Dirs};
use image::{DynamicImage, ImageReader, Limits, RgbImage, imageops::FilterType};
use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

/// Pixels of the picture for the player page. The panel has 1.5 pixels for each unit.
pub const LARGE: u32 = 640;
/// Pixels of the picture for the grid
pub const SMALL: u32 = 280;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cover {
    pub small: PathBuf,
    pub large: PathBuf,
}

/// Where the pictures of a book are or will be. The name changes with the cover.
#[must_use]
pub fn place(dirs: &Dirs, book: &Book) -> Cover {
    let folder = dirs.cache.join("covers");
    let name = |size: &str| folder.join(format!("{}-{:016x}-{size}.jpg", book.id, book.cover));
    Cover { small: name("s"), large: name("l") }
}

/// The cover that the user chose
#[must_use]
pub fn chosen(dirs: &Dirs, book: &str) -> PathBuf {
    dirs.data.join("covers").join(book)
}

/// Decodes a picture, within limits.
#[must_use]
pub fn decode(bytes: &[u8]) -> Option<DynamicImage> {
    let read = || {
        let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
        let mut limits = Limits::default();
        limits.max_image_width = Some(10_000);
        limits.max_image_height = Some(10_000);
        limits.max_alloc = Some(160 << 20);
        reader.limits(limits);
        reader.decode().ok()
    };
    catch_unwind(AssertUnwindSafe(read)).ok().flatten().filter(|image| image.width() > 8 && image.height() > 8)
}

/// Pictures in the folders of the book, the likely covers first
#[must_use]
pub fn pictures(book: &Book) -> Vec<PathBuf> {
    let folder = book.folder();
    // The library itself, or an author with several books, is not the folder of this book.
    let is_own = folder != book.root && (book.files.len() > 1 || std::fs::read_dir(&folder).is_ok_and(|dir| dir.flatten().filter(|entry| media::is_audio(&entry.path())).count() == 1));
    let mut found: Vec<(u8, u64, PathBuf)> = Vec::new();
    let mut folders = vec![folder.clone()];
    if is_own {
        folders.extend(std::fs::read_dir(&folder).into_iter().flatten().flatten().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir())).map(|entry| entry.path()));
    }
    let own_name = book.files.first().and_then(|file| file.file_stem()).unwrap_or_default();
    for folder in folders.iter().take(40) {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten().take(500) {
            let path = entry.path();
            if !media::is_image(&path) {
                continue;
            }
            let name = path.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
            let rank = match name.as_str() {
                _ if path.file_stem() == Some(own_name) => 0,
                "cover" | "folder" | "front" if is_own => 1,
                _ if is_own && (name.contains("cover") || name.contains("front")) => 2,
                _ if is_own && !name.contains("back") => 3,
                _ => continue,
            };
            // Of several others, the largest is the most likely one.
            let size = entry.metadata().map_or(0, |meta| meta.len());
            found.push((rank, u64::MAX - size, path));
        }
    }
    found.sort();
    found.into_iter().map(|(_, _, path)| path).collect()
}

fn find(dirs: &Dirs, book: &Book) -> Option<DynamicImage> {
    if let Some(image) = media::picture_file(&chosen(dirs, &book.id)).and_then(|bytes| decode(&bytes)) {
        return Some(image);
    }
    let first = book.paths().next();
    let embedded = first.and_then(|path| media::cover(&path)).and_then(|bytes| decode(&bytes));
    embedded.or_else(|| pictures(book).iter().take(3).find_map(|path| decode(&media::picture_file(path)?)))
}

/// Makes the pictures of a book, if they are not there. `draw` paints one for books that have none.
pub fn make(dirs: &Dirs, book: &Book, draw: impl FnOnce(u32) -> RgbImage) -> std::io::Result<Cover> {
    let cover = place(dirs, book);
    if cover.small.exists() && cover.large.exists() {
        return Ok(cover);
    }
    let large = find(dirs, book).map_or_else(
        || draw(LARGE),
        |image| {
            // Pictures that are much wider or higher than a cover are cut to a square, others keep their shape.
            let image = if image.width() > image.height() * 13 / 10 || image.height() > image.width() * 17 / 10 {
                let side = image.width().min(image.height());
                image.crop_imm((image.width() - side) / 2, (image.height() - side) / 2, side, side)
            } else {
                image
            };
            let shrink = image.width() > LARGE || image.height() > LARGE;
            if shrink { image.resize(LARGE, LARGE, FilterType::Triangle).to_rgb8() } else { image.to_rgb8() }
        },
    );
    let small = DynamicImage::ImageRgb8(large.clone()).resize(SMALL, SMALL, FilterType::Triangle).to_rgb8();
    write(&cover.large, &large)?;
    write(&cover.small, &small)?;
    remove_old(&cover, &book.id);
    Ok(cover)
}

fn write(path: &Path, image: &RgbImage) -> std::io::Result<()> {
    let mut bytes = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 88);
    encoder.encode_image(image).map_err(std::io::Error::other)?;
    paths::write_atomic(path, &bytes)
}

fn remove_old(cover: &Cover, id: &str) {
    let folder = cover.small.parent().unwrap_or(Path::new("/nonexistent"));
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path != cover.small && path != cover.large && entry.file_name().to_string_lossy().starts_with(id) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// A calm colour that depends on the name only: hue, and always the same strength
#[must_use]
pub fn color(name: &str) -> [u8; 3] {
    const COLORS: [[u8; 3]; 10] = [
        [0x2f, 0x5d, 0x50],
        [0x3b, 0x4f, 0x7a],
        [0x7a, 0x48, 0x3b],
        [0x5b, 0x46, 0x78],
        [0x6b, 0x5a, 0x2c],
        [0x2c, 0x62, 0x6e],
        [0x7b, 0x3f, 0x57],
        [0x46, 0x63, 0x33],
        [0x4b, 0x55, 0x63],
        [0x83, 0x55, 0x2b],
    ];
    COLORS[(paths::hash(name.as_bytes()) % COLORS.len() as u64) as usize]
}

/// The average colour of a picture, strong colours counted more. The player page is tinted with it.
#[must_use]
pub fn tint(pixels: &[u8], channels: usize) -> [u8; 3] {
    let mut sum = [0_u64; 3];
    let mut weights = 1_u64;
    for pixel in pixels.chunks_exact(channels.max(3)).step_by(37) {
        let (max, min) = (pixel[..3].iter().max().copied().unwrap_or(0), pixel[..3].iter().min().copied().unwrap_or(0));
        let weight = 4 + u64::from(max - min);
        for (sum, value) in sum.iter_mut().zip(pixel) {
            *sum += u64::from(*value) * weight;
        }
        weights += weight;
    }
    sum.map(|sum| (sum / weights).min(255) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Library;
    use crate::media::tests::data;
    use std::fs;

    fn drawn(size: u32) -> RgbImage {
        RgbImage::from_pixel(size, size, image::Rgb([1, 2, 200]))
    }

    fn library(root: &Path) -> Library {
        let mut library = Library::default();
        library.scan(&[root.to_owned()], |_, _| true);
        library
    }

    fn is_green(path: &Path) -> bool {
        let pixel = image::open(path).unwrap().to_rgb8().get_pixel(20, 20).0;
        pixel[1] > pixel[2] && pixel[1] > pixel[0]
    }

    #[test]
    fn from_the_file_the_folder_or_drawn() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::below(dir.path());
        let root = dir.path().join("books");
        fs::create_dir_all(root.join("rain")).unwrap();
        fs::create_dir_all(root.join("plain")).unwrap();
        fs::copy(data("chapters.m4b"), root.join("garden.m4b")).unwrap();
        for name in ["rain/1.mp3", "rain/2.mp3", "plain/1.mp3", "plain/2.mp3"] {
            fs::copy(data("vbr.mp3"), root.join(name)).unwrap();
        }
        fs::copy(data("cover.jpg"), root.join("rain/Folder.jpg")).unwrap();
        // A picture beside single books belongs to none of them.
        fs::copy(data("cover.jpg"), root.join("holiday.jpg")).unwrap();
        fs::write(root.join("plain/cover.jpg"), b"\xff\xd8\xff not a picture").unwrap();
        let library = library(&root);
        for (title, green) in [("The Tone Garden", true), ("rain", true), ("plain", false)] {
            let book = library.books.iter().find(|book| book.title() == title).unwrap();
            let cover = make(&dirs, book, drawn).unwrap();
            assert_eq!(is_green(&cover.small), green, "{title}");
            assert_eq!(image::image_dimensions(&cover.small).unwrap(), (SMALL, SMALL));
        }
    }

    #[test]
    fn a_chosen_cover_wins_and_old_ones_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::below(dir.path());
        let root = dir.path().join("books");
        fs::create_dir_all(&root).unwrap();
        fs::copy(data("vbr.mp3"), root.join("a.mp3")).unwrap();
        let mut library = library(&root);
        let first = make(&dirs, &library.books[0], drawn).unwrap();
        let id = library.books[0].id.clone();
        paths::write_atomic(&chosen(&dirs, &id), &fs::read(data("cover.jpg")).unwrap()).unwrap();
        library.cover_changed(&id, true);
        let second = make(&dirs, &library.books[0], drawn).unwrap();
        assert!(is_green(&second.large) && !first.large.exists());
    }

    #[test]
    fn huge_and_broken_pictures() {
        // A PNG that claims 60000 x 60000 pixels
        let mut png = Vec::new();
        DynamicImage::ImageRgb8(drawn(16)).write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        assert!(decode(&png).is_some());
        png[16..24].copy_from_slice(&[0, 0, 0xea, 0x60, 0, 0, 0xea, 0x60]);
        assert!(decode(&png).is_none());
        let jpg = fs::read(data("cover.jpg")).unwrap();
        for end in (0..jpg.len()).step_by(61) {
            let _ = decode(&jpg[..end]);
        }
        assert!(decode(b"").is_none());
    }
}
