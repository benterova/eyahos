// SPDX-License-Identifier: GPL-3.0-only

//! Paints covers for books that have none: a calm colour, the title and the author.

use audiobooks::covers::color;
use audiobooks::library::Book;
use cosmic_text::{Align, Attrs, Buffer, Color, Ellipsize, EllipsizeHeightLimit, Family, FontSystem, Metrics, Shaping, SwashCache, Weight};
use image::{Rgb, RgbImage};

/// Knows the fonts. That takes some memory, so it only lives as long as there is something to paint.
pub struct Painter {
    fonts: FontSystem,
    cache: SwashCache,
}

impl Painter {
    pub fn new() -> Self {
        Self { fonts: FontSystem::new(), cache: SwashCache::new() }
    }

    pub fn cover(&mut self, book: &Book, size: u32) -> RgbImage {
        let author = book.author();
        let base = color(if author.is_empty() { book.title() } else { author }).map(f32::from);
        let side = size as f32;
        let mut image = RgbImage::from_fn(size, size, |x, y| {
            let (x, y) = (x as f32 / side, y as f32 / side);
            // Light from the top left, and the fold of a book beside its spine
            let light = 1.18 - 0.42 * y - 0.10 * x;
            let fold = 1.0 - 0.28 * (1.0 - ((x - 0.055).abs() / 0.012).min(1.0));
            Rgb(base.map(|value| (value * light * fold).clamp(0.0, 255.0) as u8))
        });
        let left = side * 0.12;
        let width = side * 0.77;
        let letters = book.title().chars().count();
        let title = side * if letters < 16 { 0.125 } else if letters < 40 { 0.098 } else { 0.078 };
        self.text(&mut image, book.title(), title, 4, Weight::BOLD, (left, side * 0.13, width), 245);
        if !author.is_empty() {
            // A short line between title and author
            for y in (side * 0.80) as u32..(side * 0.806) as u32 {
                for x in left as u32..(left + side * 0.12) as u32 {
                    image.put_pixel(x, y, Rgb(base.map(|value| (value * 0.4 + 150.0) as u8)));
                }
            }
            self.text(&mut image, author, side * 0.056, 1, Weight::NORMAL, (left, side * 0.835, width), 215);
        }
        image
    }

    fn text(&mut self, image: &mut RgbImage, text: &str, size: f32, lines: usize, weight: Weight, (left, top, width): (f32, f32, f32), light: u8) {
        let mut buffer = Buffer::new(&mut self.fonts, Metrics::new(size, size * 1.18));
        buffer.set_size(Some(width), None);
        buffer.set_ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(lines)));
        let attrs = Attrs::new().family(Family::Name("Open Sans")).weight(weight);
        buffer.set_text(text, &attrs, Shaping::Advanced, Some(Align::Left));
        buffer.draw(&mut self.fonts, &mut self.cache, Color::rgb(light, light, light), |x, y, w, h, color| {
            let alpha = f32::from(color.a()) / 255.0;
            for (x, y) in (0..h as i32).flat_map(|dy| (0..w as i32).map(move |dx| (x + dx, y + dy))) {
                let (x, y) = (x + left as i32, y + top as i32);
                if let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y))
                    && let Some(pixel) = image.get_pixel_mut_checked(x, y)
                {
                    for (old, new) in pixel.0.iter_mut().zip([color.r(), color.g(), color.b()]) {
                        *old = (f32::from(*old) * (1.0 - alpha) + f32::from(new) * alpha) as u8;
                    }
                }
            }
        });
    }
}
