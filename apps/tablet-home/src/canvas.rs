// SPDX-License-Identifier: GPL-3.0-only

//! What is on a surface, as a list of simple shapes, and the software renderer for it.
//!
//! Every frame makes a new list. Comparing it with the list that a buffer shows gives the parts that changed, and only
//! those are drawn and uploaded. All coordinates here are physical pixels.

use crate::text::Run;
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    pub const fn right(&self) -> i32 {
        self.x + self.w
    }

    pub const fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub fn intersect(&self, other: &Self) -> Self {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        Self {
            x,
            y,
            w: (self.right().min(other.right()) - x).max(0),
            h: (self.bottom().min(other.bottom()) - y).max(0),
        }
    }

    pub fn union(&self, other: &Self) -> Self {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Self {
            x,
            y,
            w: self.right().max(other.right()) - x,
            h: self.bottom().max(other.bottom()) - y,
        }
    }

    const fn area(&self) -> i64 {
        self.w as i64 * self.h as i64
    }
}

/// A colour with straight alpha.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// The same colour, more transparent.
    pub fn fade(self, alpha: f32) -> Self {
        Self {
            a: self.a * alpha.clamp(0.0, 1.0),
            ..self
        }
    }

    pub fn mix(self, other: Self, amount: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * amount.clamp(0.0, 1.0);
        Self {
            r: mix(self.r, other.r),
            g: mix(self.g, other.g),
            b: mix(self.b, other.b),
            a: mix(self.a, other.a),
        }
    }

    /// Premultiplied ARGB, as in the buffers.
    pub fn pack(self) -> u32 {
        let a = self.a.clamp(0.0, 1.0);
        let part = |value: f32| (value.clamp(0.0, 1.0) * a * 255.0 + 0.5) as u32;
        (((a * 255.0 + 0.5) as u32) << 24)
            | (part(self.r) << 16)
            | (part(self.g) << 8)
            | part(self.b)
    }
}

/// Premultiplied ARGB pixels.
pub struct Image {
    pub w: i32,
    pub h: i32,
    pub data: Vec<u32>,
}

/// Coverage values, drawn in one colour.
pub struct Mask {
    pub w: i32,
    pub h: i32,
    pub data: Vec<u8>,
}

/// A soft gradient behind the text, so that it stays readable over any wallpaper. It replaces what is below it.
pub struct Scrim {
    /// Four versions of a row (or column) of pixels. They differ by ordered dithering, which hides the steps.
    rows: [Vec<u32>; 4],
    across: bool,
}

impl Scrim {
    /// `alpha` gives the opacity from 0 to 1 at each pixel along the gradient. `across` runs it from left to right.
    pub fn new(color: Color, length: usize, across: bool, alpha: impl Fn(f32) -> f32) -> Self {
        const BAYER: [[f32; 4]; 4] = [
            [0.0, 8.0, 2.0, 10.0],
            [12.0, 4.0, 14.0, 6.0],
            [3.0, 11.0, 1.0, 9.0],
            [15.0, 7.0, 13.0, 5.0],
        ];
        let rows = std::array::from_fn(|row| {
            (0..length)
                .map(|i| {
                    let alpha = alpha((i as f32 + 0.5) / length as f32).clamp(0.0, 1.0);
                    let step = (alpha * 255.0 + (BAYER[row][i % 4] + 0.5) / 16.0).floor() / 255.0;
                    Color { a: step, ..color }.pack()
                })
                .collect()
        });
        Self { rows, across }
    }

    fn draw(&self, target: &mut Target<'_>, clip: Rect) {
        for y in clip.y..clip.bottom() {
            if self.across {
                let source = &self.rows[(y & 3) as usize];
                let end = clip.right().min(source.len() as i32);
                if end > clip.x {
                    target
                        .row(y, clip.x, end)
                        .copy_from_slice(&source[clip.x as usize..end as usize]);
                }
            } else {
                let at = |x: i32| self.rows[(x & 3) as usize].get(y as usize).copied();
                let Some(_) = at(0) else { return };
                for (i, pixel) in target.row(y, clip.x, clip.right()).iter_mut().enumerate() {
                    *pixel = at(clip.x + i as i32).unwrap_or(0);
                }
            }
        }
    }
}

#[derive(Clone)]
pub enum Shape {
    Scrim(Rc<Scrim>),
    /// A filled rectangle with round corners.
    Fill {
        color: u32,
        radius: f32,
    },
    /// The origin is the start of the baseline.
    Text {
        run: Rc<Run>,
        x: i32,
        y: i32,
        color: u32,
    },
    /// Drawn without scaling at the origin of the bounds.
    Image {
        image: Rc<Image>,
        opacity: u8,
    },
    /// Scaled to the bounds.
    Scaled {
        image: Rc<Image>,
        opacity: u8,
    },
    Mask {
        mask: Rc<Mask>,
        color: u32,
    },
}

impl PartialEq for Shape {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Scrim(a), Self::Scrim(b)) => Rc::ptr_eq(a, b),
            (
                Self::Fill { color, radius },
                Self::Fill {
                    color: other_color,
                    radius: other_radius,
                },
            ) => color == other_color && radius == other_radius,
            (
                Self::Text { run, x, y, color },
                Self::Text {
                    run: other_run,
                    x: other_x,
                    y: other_y,
                    color: other_color,
                },
            ) => Rc::ptr_eq(run, other_run) && (x, y, color) == (other_x, other_y, other_color),
            (
                Self::Image { image, opacity },
                Self::Image {
                    image: other,
                    opacity: other_opacity,
                },
            )
            | (
                Self::Scaled { image, opacity },
                Self::Scaled {
                    image: other,
                    opacity: other_opacity,
                },
            ) => Rc::ptr_eq(image, other) && opacity == other_opacity,
            (
                Self::Mask { mask, color },
                Self::Mask {
                    mask: other,
                    color: other_color,
                },
            ) => Rc::ptr_eq(mask, other) && color == other_color,
            _ => false,
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct Item {
    pub bounds: Rect,
    /// The visible part of the bounds.
    pub clip: Rect,
    pub shape: Shape,
}

pub type Scene = Vec<Item>;

/// The parts of the surface that look different in the two scenes.
pub fn damage(old: &[Item], new: &[Item]) -> Vec<Rect> {
    let same = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[same..], &new[same..]);
    let tail = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (old, new) = (&old[..old.len() - tail], &new[..new.len() - tail]);

    let mut rects: Vec<Rect> = Vec::new();
    let mut add = |items: &[Item], others: &[Item]| {
        for item in items {
            if !item.clip.is_empty() && !others.contains(item) {
                merge(&mut rects, item.clip);
            }
        }
    };
    add(old, new);
    add(new, old);
    while rects.len() > 6 {
        let last = rects.pop().unwrap();
        // Join it with the neighbour where that adds the least.
        let best = (0..rects.len())
            .min_by_key(|i| rects[*i].union(&last).area() - rects[*i].area())
            .unwrap();
        rects[best] = rects[best].union(&last);
    }
    rects
}

fn merge(rects: &mut Vec<Rect>, mut rect: Rect) {
    // Drawing one larger area costs less than two that nearly touch.
    while let Some(i) = rects.iter().position(|other| {
        let union = other.union(&rect).area();
        union <= (other.area() + rect.area()) * 5 / 4
    }) {
        rect = rects.swap_remove(i).union(&rect);
    }
    rects.push(rect);
}

pub struct Target<'a> {
    pub pixels: &'a mut [u32],
    pub w: i32,
    pub h: i32,
}

impl Target<'_> {
    fn row(&mut self, y: i32, start: i32, end: i32) -> &mut [u32] {
        let offset = y as usize * self.w as usize;
        &mut self.pixels[offset + start as usize..offset + end as usize]
    }

    /// Draws the scene inside of `area` and replaces what was there.
    pub fn draw(&mut self, scene: &[Item], area: Rect) {
        let area = area.intersect(&Rect::new(0, 0, self.w, self.h));
        if area.is_empty() {
            return;
        }
        let covered = scene.first().is_some_and(|item| {
            matches!(item.shape, Shape::Scrim(_)) && item.clip.intersect(&area) == area
        });
        if !covered {
            for y in area.y..area.bottom() {
                self.row(y, area.x, area.right()).fill(0);
            }
        }
        for item in scene {
            let clip = item.clip.intersect(&area);
            if clip.is_empty() {
                continue;
            }
            match &item.shape {
                Shape::Scrim(scrim) => scrim.draw(self, clip),
                Shape::Fill { color, radius } => self.fill(item.bounds, *radius, *color, clip),
                Shape::Text { run, x, y, color } => {
                    for glyph in &run.glyphs {
                        let (x, y) = (x + glyph.x, y + glyph.y);
                        if glyph.image.color {
                            self.color_glyph(glyph, x, y, *color >> 24, clip);
                        } else {
                            let bounds = Rect::new(x, y, glyph.image.w, glyph.image.h);
                            self.mask(&glyph.image.data, bounds, *color, clip);
                        }
                    }
                }
                Shape::Image { image, opacity } => {
                    self.image(
                        image,
                        item.bounds.x,
                        item.bounds.y,
                        u32::from(*opacity),
                        clip,
                    );
                }
                Shape::Scaled { image, opacity } => {
                    self.scaled(image, item.bounds, u32::from(*opacity), clip);
                }
                Shape::Mask { mask, color } => {
                    let bounds = Rect::new(item.bounds.x, item.bounds.y, mask.w, mask.h);
                    self.mask(&mask.data, bounds, *color, clip);
                }
            }
        }
    }

    fn fill(&mut self, bounds: Rect, radius: f32, color: u32, clip: Rect) {
        let radius = radius.min(bounds.w.min(bounds.h) as f32 / 2.0);
        let corner = radius.ceil() as i32;
        for y in clip.y..clip.bottom() {
            let from_edge = (y - bounds.y).min(bounds.bottom() - 1 - y);
            let inset = if from_edge < corner { corner } else { 0 };
            let (left, right) = (bounds.x + inset, bounds.right() - inset);
            let row = self.row(y, clip.x, clip.right());
            let (start, end) = (left.max(clip.x), right.min(clip.right()));
            if start < end {
                blend(
                    &mut row[(start - clip.x) as usize..(end - clip.x) as usize],
                    color,
                );
            }
            if inset > 0 {
                let dy = radius - (from_edge as f32 + 0.5);
                let mut edge = |x: i32, dx: f32| {
                    if x >= clip.x && x < clip.right() {
                        let coverage = (radius - dx.hypot(dy) + 0.5).clamp(0.0, 1.0);
                        let pixel = &mut row[(x - clip.x) as usize];
                        *pixel = over(*pixel, scale(color, (coverage * 255.0) as u32));
                    }
                };
                for i in 0..inset {
                    let dx = radius - (i as f32 + 0.5);
                    edge(bounds.x + i, dx);
                    if bounds.right() - 1 - i >= bounds.x + inset {
                        edge(bounds.right() - 1 - i, dx);
                    }
                }
            }
        }
    }

    fn mask(&mut self, data: &[u8], bounds: Rect, color: u32, clip: Rect) {
        let clip = clip.intersect(&bounds);
        if clip.is_empty() {
            return;
        }
        for y in clip.y..clip.bottom() {
            let offset = ((y - bounds.y) * bounds.w - bounds.x) as isize;
            let source = &data
                [(offset + clip.x as isize) as usize..(offset + clip.right() as isize) as usize];
            for (pixel, coverage) in self.row(y, clip.x, clip.right()).iter_mut().zip(source) {
                match coverage {
                    0 => {}
                    255 => *pixel = over(*pixel, color),
                    _ => *pixel = over(*pixel, scale(color, u32::from(*coverage))),
                }
            }
        }
    }

    fn color_glyph(
        &mut self,
        glyph: &crate::text::Glyph,
        x: i32,
        y: i32,
        opacity: u32,
        clip: Rect,
    ) {
        let bounds = Rect::new(x, y, glyph.image.w, glyph.image.h);
        let clip = clip.intersect(&bounds);
        if clip.is_empty() {
            return;
        }
        for py in clip.y..clip.bottom() {
            for px in clip.x..clip.right() {
                let i = (((py - y) * bounds.w + px - x) * 4) as usize;
                let [r, g, b, a] = glyph.image.data[i..i + 4] else {
                    return;
                };
                let source = premultiply(r, g, b, a);
                let pixel = &mut self.row(py, px, px + 1)[0];
                *pixel = over(*pixel, scale(source, opacity));
            }
        }
    }

    fn image(&mut self, image: &Image, x: i32, y: i32, opacity: u32, clip: Rect) {
        let clip = clip.intersect(&Rect::new(x, y, image.w, image.h));
        if clip.is_empty() {
            return;
        }
        for py in clip.y..clip.bottom() {
            let offset = ((py - y) * image.w) as usize;
            let source =
                &image.data[offset + (clip.x - x) as usize..offset + (clip.right() - x) as usize];
            for (pixel, source) in self.row(py, clip.x, clip.right()).iter_mut().zip(source) {
                let source = if opacity == 255 {
                    *source
                } else {
                    scale(*source, opacity)
                };
                *pixel = over(*pixel, source);
            }
        }
    }

    fn scaled(&mut self, image: &Image, bounds: Rect, opacity: u32, clip: Rect) {
        let clip = clip.intersect(&bounds);
        if clip.is_empty() || image.w == 0 || image.h == 0 {
            return;
        }
        // 16.8 fixed point positions in the source, at the centre of each pixel.
        let step = |source: i32, target: i32| ((source as i64) << 16) / i64::from(target);
        let (sx, sy) = (step(image.w, bounds.w), step(image.h, bounds.h));
        let locate = |i: i32, step: i64, size: i32| {
            let at =
                ((i64::from(i) * step + step / 2 - 0x8000).max(0)).min(i64::from(size - 1) << 16);
            let low = (at >> 16) as i32;
            (low, (low + 1).min(size - 1), ((at >> 8) & 0xff) as u32)
        };
        for py in clip.y..clip.bottom() {
            let (y0, y1, fy) = locate(py - bounds.y, sy, image.h);
            let row = self.row(py, clip.x, clip.right());
            for (i, pixel) in row.iter_mut().enumerate() {
                let (x0, x1, fx) = locate(clip.x + i as i32 - bounds.x, sx, image.w);
                let at = |x: i32, y: i32| image.data[(y * image.w + x) as usize];
                let top = lerp(at(x0, y0), at(x1, y0), fx);
                let bottom = lerp(at(x0, y1), at(x1, y1), fx);
                *pixel = over(*pixel, scale(lerp(top, bottom, fy), opacity));
            }
        }
    }
}

const EVEN: u32 = 0x00ff_00ff;

/// Multiplies all four channels with `factor / 255`.
#[inline(always)]
pub fn scale(color: u32, factor: u32) -> u32 {
    let mul = |part: u32| {
        let product = part * factor + 0x0080_0080;
        ((product + ((product >> 8) & EVEN)) >> 8) & EVEN
    };
    mul(color & EVEN) | (mul((color >> 8) & EVEN) << 8)
}

#[inline(always)]
fn over(below: u32, above: u32) -> u32 {
    above + scale(below, 255 - (above >> 24))
}

#[inline(always)]
fn lerp(a: u32, b: u32, amount: u32) -> u32 {
    let mix = |a: u32, b: u32| ((a * (256 - amount) + b * amount) >> 8) & EVEN;
    mix(a & EVEN, b & EVEN) | (mix((a >> 8) & EVEN, (b >> 8) & EVEN) << 8)
}

fn blend(row: &mut [u32], color: u32) {
    match color >> 24 {
        0 => {}
        255 => row.fill(color),
        _ => {
            for pixel in row {
                *pixel = over(*pixel, color);
            }
        }
    }
}

pub fn premultiply(r: u8, g: u8, b: u8, a: u8) -> u32 {
    let opaque = 0xff00_0000 | (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b);
    scale(opaque, u32::from(a))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(x: i32, y: i32, w: i32, h: i32, color: u32) -> Item {
        let bounds = Rect::new(x, y, w, h);
        Item {
            bounds,
            clip: bounds,
            shape: Shape::Fill { color, radius: 0.0 },
        }
    }

    #[test]
    fn shapes_may_be_partly_or_fully_outside_of_the_clip() {
        let mask = Mask {
            w: 6,
            h: 6,
            data: vec![255; 36],
        };
        let image = Image {
            w: 6,
            h: 6,
            data: vec![u32::MAX; 36],
        };
        let mut pixels = vec![0; 20 * 20];
        let mut target = Target {
            pixels: &mut pixels,
            w: 20,
            h: 20,
        };
        let clip = Rect::new(5, 5, 8, 8);
        for x in -8..24 {
            for y in -8..24 {
                target.mask(&mask.data, Rect::new(x, y, 6, 6), u32::MAX, clip);
                target.image(&image, x, y, 255, clip);
                target.scaled(&image, Rect::new(x, y, 9, 9), 255, clip);
            }
        }
        for (i, pixel) in pixels.iter().enumerate() {
            let inside = (5..13).contains(&(i % 20)) && (5..13).contains(&(i / 20));
            assert_eq!(*pixel != 0, inside, "{i}");
        }
    }

    #[test]
    fn blending_keeps_the_extremes() {
        assert_eq!(over(0xff12_3456, 0), 0xff12_3456);
        assert_eq!(over(0xff12_3456, 0xffab_cdef), 0xffab_cdef);
        assert_eq!(scale(0xffff_ffff, 255), 0xffff_ffff);
        assert_eq!(scale(0xffff_ffff, 0), 0);
        assert_eq!(lerp(0x1122_3344, 0x1122_3344, 77), 0x1122_3344);
    }

    #[test]
    fn premultiplied_channels_never_exceed_alpha() {
        for a in 0..=255u8 {
            let pixel = premultiply(255, 128, 3, a);
            let alpha = pixel >> 24;
            assert_eq!(alpha, u32::from(a));
            assert!(
                (pixel >> 16) & 0xff <= alpha
                    && (pixel >> 8) & 0xff <= alpha
                    && pixel & 0xff <= alpha
            );
        }
    }

    #[test]
    fn equal_scenes_have_no_damage() {
        let scene = vec![fill(0, 0, 10, 10, 1), fill(5, 5, 10, 10, 2)];
        assert!(damage(&scene, &scene.clone()).is_empty());
    }

    #[test]
    fn damage_covers_the_old_and_the_new_place() {
        let old = vec![fill(0, 0, 100, 100, 1), fill(0, 0, 10, 10, 2)];
        let new = vec![fill(0, 0, 100, 100, 1), fill(80, 80, 10, 10, 2)];
        let mut rects = damage(&old, &new);
        rects.sort_by_key(|rect| rect.x);
        assert_eq!(rects, [Rect::new(0, 0, 10, 10), Rect::new(80, 80, 10, 10)]);
    }

    #[test]
    fn an_item_in_between_does_not_damage_the_rest() {
        let old = vec![fill(0, 0, 5, 5, 1), fill(20, 0, 5, 5, 2)];
        let new = vec![
            fill(0, 0, 5, 5, 1),
            fill(40, 0, 5, 5, 3),
            fill(20, 0, 5, 5, 2),
        ];
        assert_eq!(damage(&old, &new), [Rect::new(40, 0, 5, 5)]);
    }

    #[test]
    fn many_changes_become_few_areas() {
        let new: Vec<_> = (0..40).map(|i| fill(i * 100, i * 50, 5, 5, 1)).collect();
        let rects = damage(&[], &new);
        assert!(rects.len() <= 6);
        for item in &new {
            assert!(
                rects
                    .iter()
                    .any(|rect| rect.intersect(&item.bounds) == item.bounds)
            );
        }
    }

    #[test]
    fn partial_drawing_gives_the_same_pixels_as_full_drawing() {
        let scene = vec![
            Item {
                bounds: Rect::new(2, 3, 30, 20),
                clip: Rect::new(2, 3, 30, 20),
                shape: Shape::Fill {
                    color: Color::new(0.2, 0.6, 0.9, 0.7).pack(),
                    radius: 8.5,
                },
            },
            fill(10, 10, 25, 25, Color::new(1.0, 0.0, 0.0, 0.3).pack()),
        ];
        let draw = |areas: &[Rect]| {
            let mut pixels = vec![0xdead_beef; 40 * 40];
            let mut target = Target {
                pixels: &mut pixels,
                w: 40,
                h: 40,
            };
            for area in areas {
                target.draw(&scene, *area);
            }
            pixels
        };
        let full = draw(&[Rect::new(0, 0, 40, 40)]);
        let parts = draw(&[
            Rect::new(0, 0, 13, 40),
            Rect::new(13, 0, 27, 11),
            Rect::new(13, 11, 27, 29),
            Rect::new(5, 5, 20, 20),
        ]);
        assert!(full == parts);
    }

    #[test]
    fn a_scrim_gets_darker_without_large_steps() {
        let scrim = Scrim::new(Color::new(0.0, 0.0, 0.0, 1.0), 256, true, |at| at);
        for row in &scrim.rows {
            for pair in row.windows(2) {
                let (a, b) = ((pair[0] >> 24) as i32, (pair[1] >> 24) as i32);
                assert!((b - a).abs() <= 2);
            }
        }
    }
}
