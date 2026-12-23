// SPDX-License-Identifier: GPL-3.0-only

//! Lines of text in the interface font, ready to be drawn.

use crate::canvas::Rect;
use cosmic_text::{
    Attrs, Buffer, CacheKey, Family, FontSystem, Metrics, Shaping, SwashCache, SwashContent,
    Weight, Wrap,
};
use std::collections::HashMap;
use std::rc::Rc;

pub struct GlyphImage {
    left: i32,
    top: i32,
    pub w: i32,
    pub h: i32,
    /// One byte of coverage per pixel, or RGBA for coloured glyphs such as emoji.
    pub data: Vec<u8>,
    pub color: bool,
}

/// A glyph and its top left corner, relative to the start of the baseline.
pub struct Glyph {
    pub image: Rc<GlyphImage>,
    pub x: i32,
    pub y: i32,
}

/// One line of text.
pub struct Run {
    pub glyphs: Vec<Glyph>,
    /// The part that has ink, relative to the start of the baseline.
    pub ink: Rect,
    pub width: f32,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    text: String,
    /// In sixteenths of a pixel.
    size: u32,
    weight: u16,
    /// In pixels.
    max_width: u32,
}

pub struct Fonts {
    system: FontSystem,
    swash: SwashCache,
    family: String,
    glyphs: HashMap<CacheKey, Option<Rc<GlyphImage>>>,
    runs: HashMap<Key, (Rc<Run>, u32)>,
    /// Height of a capital letter relative to the font size, by weight.
    capitals: HashMap<u16, f32>,
    frame: u32,
}

const ELLIPSIS: char = '…';

/// Used in this order if the interface font is not installed.
const SUBSTITUTES: [&str; 10] = [
    "Open Sans",
    "Noto Sans",
    "Inter",
    "Fira Sans",
    "Roboto",
    "Cantarell",
    "Ubuntu",
    "DejaVu Sans",
    "Liberation Sans",
    "FreeSans",
];

/// The family itself if there is such a font, otherwise one similar family for all text. Without this every letter would
/// come from whatever font has it, digits even from an emoji font.
fn installed(system: &FontSystem, family: String) -> String {
    let exists = |family: &str| {
        system.db().faces().any(|face| {
            face.families
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case(family))
        })
    };
    if exists(&family) {
        return family;
    }
    let substitute = SUBSTITUTES
        .into_iter()
        .find(|substitute| exists(substitute))
        .map(ToOwned::to_owned)
        .or_else(|| {
            let unfit = ["emoji", "symbol", "icon", "math", "serif", "awesome"];
            system
                .db()
                .faces()
                .filter(|face| !face.monospaced)
                .filter_map(|face| face.families.first())
                .map(|(name, _)| name)
                .find(|name| {
                    let name = name.to_lowercase();
                    name.contains("sans") && !unfit.iter().any(|word| name.contains(word))
                })
                .cloned()
        })
        .unwrap_or_else(|| family.clone());
    tracing::warn!("the font {family} is not installed, using {substitute}");
    substitute
}

impl Fonts {
    pub fn new(family: String) -> Self {
        let system = FontSystem::new();
        Self {
            family: installed(&system, family),
            system,
            swash: SwashCache::new(),
            glyphs: HashMap::new(),
            runs: HashMap::new(),
            capitals: HashMap::new(),
            frame: 0,
        }
    }

    pub fn set_family(&mut self, family: String) {
        let family = installed(&self.system, family);
        if family != self.family {
            self.family = family;
            self.runs.clear();
            self.capitals.clear();
        }
    }

    /// Forgets text that was not used for a while.
    pub fn next_frame(&mut self) {
        self.frame += 1;
        if self.frame.is_multiple_of(64) || self.runs.len() > 1200 {
            let oldest = self
                .frame
                .saturating_sub(if self.runs.len() > 1200 { 1 } else { 128 });
            self.runs.retain(|_, (_, used)| *used >= oldest);
            if self.glyphs.len() > 600 {
                self.glyphs.retain(|_, glyph| {
                    glyph
                        .as_ref()
                        .is_none_or(|glyph| Rc::strong_count(glyph) > 1)
                });
            }
        }
    }

    /// Text at `size` pixels. Longer text than `max_width` ends with an ellipsis.
    pub fn run(&mut self, text: &str, size: f32, weight: u16, max_width: Option<f32>) -> Rc<Run> {
        // One line only.
        let text: String = text
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let key = Key {
            text: text.clone(),
            size: (size * 16.0).round() as u32,
            weight,
            max_width: max_width.map_or(u32::MAX, |width| width.max(0.0) as u32),
        };
        if let Some((run, used)) = self.runs.get_mut(&key) {
            *used = self.frame;
            return run.clone();
        }
        let size = key.size as f32 / 16.0;
        let (mut run, ends) = self.shape(&text, size, weight);
        if let Some(max_width) = max_width
            && run.width > max_width
        {
            let room = max_width - self.shape("…", size, weight).0.width;
            let end = ends
                .iter()
                .take_while(|(_, right)| *right <= room)
                .last()
                .map_or(0, |(end, _)| *end);
            let mut shorter = text[..end].trim_end().to_owned();
            shorter.push(ELLIPSIS);
            run = self.shape(&shorter, size, weight).0;
        }
        let run = Rc::new(run);
        self.runs.insert(key, (run.clone(), self.frame));
        run
    }

    /// Height of a capital letter. Text looks centred if its capitals are.
    pub fn capital(&mut self, size: f32, weight: u16) -> f32 {
        if let Some(capital) = self.capitals.get(&weight) {
            return capital * size;
        }
        let capital = -(self.shape("H", 200.0, weight).0.ink.y as f32) / 200.0;
        let capital = if capital > 0.3 { capital } else { 0.7 };
        self.capitals.insert(weight, capital);
        capital * size
    }

    /// Also returns the end of each glyph, as an index into the text and as a position.
    fn shape(&mut self, text: &str, size: f32, weight: u16) -> (Run, Vec<(usize, f32)>) {
        let mut buffer = Buffer::new(
            &mut self.system,
            Metrics::new(size.max(1.0), size.max(1.0) * 1.3),
        );
        buffer.set_wrap(Wrap::None);
        let attrs = Attrs::new()
            .family(Family::Name(&self.family))
            .weight(Weight(weight));
        buffer.set_text(text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.system, false);

        let (mut glyphs, mut ends) = (Vec::new(), Vec::new());
        let (mut ink, mut width) = (Rect::default(), 0.0);
        if let Some(line) = buffer.layout_runs().next() {
            width = line.line_w;
            for glyph in line.glyphs {
                ends.push((glyph.end, glyph.x + glyph.w));
                let physical = glyph.physical((0.0, 0.0), 1.0);
                let image = self
                    .glyphs
                    .entry(physical.cache_key)
                    .or_insert_with(|| {
                        let image = self
                            .swash
                            .get_image_uncached(&mut self.system, physical.cache_key)?;
                        Some(Rc::new(GlyphImage {
                            left: image.placement.left,
                            top: image.placement.top,
                            w: image.placement.width as i32,
                            h: image.placement.height as i32,
                            color: image.content == SwashContent::Color,
                            data: image.data,
                        }))
                    })
                    .clone();
                let Some(image) = image.filter(|image| image.w > 0 && image.h > 0) else {
                    continue;
                };
                let (x, y) = (physical.x + image.left, physical.y - image.top);
                ink = ink.union(&Rect::new(x, y, image.w, image.h));
                glyphs.push(Glyph { image, x, y });
            }
        }
        ends.sort_by_key(|(end, _)| *end);
        (Run { glyphs, ink, width }, ends)
    }
}
