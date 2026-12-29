// SPDX-License-Identifier: GPL-3.0-only

//! Colours, fonts and icons, and a painter that turns logical pixels into the shapes of a scene.

use crate::apps::App;
use crate::canvas::{Color, Image, Item, Mask, Rect, Scene, Scrim, Shape};
use crate::icons::{self, Loaded, Request, Source, Symbol};
use crate::text::Fonts;
use crate::ui::{Hit, Target};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::Sender;

#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    /// Text on the wallpaper.
    pub text: Color,
    /// The gradient between the wallpaper and the text.
    pub shade: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub sheet: Color,
    pub on_sheet: Color,
    /// Fields and cards.
    pub card: Color,
    pub on_card: Color,
    /// Text on a card about something that cannot be undone.
    pub danger: Color,
    pub icon_theme: String,
    pub font: String,
}

impl Theme {
    pub fn load() -> Self {
        let theme = cosmic_theme::Theme::get_active().unwrap_or_else(|(errors, theme)| {
            for error in errors {
                tracing::debug!("theme: {error}");
            }
            theme
        });
        macro_rules! color {
            ($color:expr) => {{
                let color = $color;
                Color::new(color.red, color.green, color.blue, color.alpha)
            }};
        }
        let solid = |color: Color| Color { a: 1.0, ..color };
        let (text, shade) = if theme.is_dark {
            (
                Color::new(1.0, 1.0, 1.0, 1.0),
                Color::new(0.0, 0.0, 0.0, 1.0),
            )
        } else {
            (
                Color::new(0.06, 0.06, 0.07, 1.0),
                Color::new(1.0, 1.0, 1.0, 1.0),
            )
        };
        let accent = solid(color!(theme.accent_text_color()));
        // A light accent would be hard to read on light ground.
        let accent = if theme.is_dark {
            accent
        } else {
            accent.mix(text, 0.3)
        };
        Self {
            text,
            shade,
            accent,
            on_accent: solid(color!(theme.on_accent_color())),
            sheet: solid(color!(theme.bg_color())),
            on_sheet: solid(color!(theme.on_bg_color())),
            card: solid(color!(theme.primary_component_color())),
            on_card: solid(color!(theme.on_primary_component_color())),
            danger: solid(color!(theme.destructive_text_color())),
            icon_theme: theme.icon_theme.clone(),
            font: theme.font.family.clone(),
        }
    }
}

pub struct Resources {
    pub theme: Theme,
    pub fonts: Fonts,
    pub scale: f32,
    icons: HashMap<(Source, u32), Option<Rc<Image>>>,
    symbols: HashMap<(Symbol, u32), Rc<Mask>>,
    scrim: Option<((i32, i32, bool), Rc<Scrim>)>,
    loader: Sender<Request>,
}

impl Resources {
    pub fn new(loader: Sender<Request>) -> Self {
        let theme = Theme::load();
        Self {
            fonts: Fonts::new(theme.font.clone()),
            theme,
            scale: 1.0,
            icons: HashMap::new(),
            symbols: HashMap::new(),
            scrim: None,
            loader,
        }
    }

    pub fn set_theme(&mut self, theme: Theme) {
        if theme != self.theme {
            self.fonts.set_family(theme.font.clone());
            if theme.icon_theme != self.theme.icon_theme {
                self.icons.clear();
            }
            self.theme = theme;
            self.scrim = None;
        }
    }

    pub fn set_scale(&mut self, scale: f32) {
        if scale != self.scale {
            self.scale = scale;
            self.icons.clear();
            self.symbols.clear();
        }
    }

    /// Looks again for icons that were missing, because a new application may bring its icon late.
    pub fn retry_icons(&mut self) {
        self.icons.retain(|_, image| image.is_some());
    }

    pub fn icon_loaded(&mut self, loaded: Loaded) {
        if let Source::Cover(_) = loaded.source {
            // Only the current cover is needed.
            self.icons
                .retain(|(source, _), _| !matches!(source, Source::Cover(_)));
        }
        let image = loaded.image.map(|image| Rc::new(Image::from(image)));
        self.icons.insert((loaded.source, loaded.size), image);
    }

    /// The icon if it is loaded already. Otherwise the loader starts to work on it.
    fn image(&mut self, source: &Source, size: u32) -> Option<Rc<Image>> {
        let key = (source.clone(), size);
        if let Some(image) = self.icons.get(&key) {
            return image.clone();
        }
        let request = Request {
            source: source.clone(),
            size,
            theme: self.theme.icon_theme.clone(),
        };
        _ = self.loader.send(request);
        self.icons.insert(key, None);
        None
    }

    /// The cover that is loaded, if this is one, too. There is never more than one, and none after one that failed.
    fn cover_before(&self, source: &Source) -> Option<Rc<Image>> {
        let is_cover = |source: &Source| matches!(source, Source::Cover(_));
        if !is_cover(source) {
            return None;
        }
        let mut covers = self.icons.iter().filter(|((source, _), _)| is_cover(source));
        covers.find_map(|(_, image)| image.clone())
    }

    fn symbol(&mut self, symbol: Symbol, size: u32) -> Rc<Mask> {
        self.symbols
            .entry((symbol, size))
            .or_insert_with(|| Rc::new(icons::symbol(symbol, size)))
            .clone()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy)]
pub struct Style {
    pub size: f32,
    pub weight: u16,
    pub color: Color,
}

pub const fn style(size: f32, weight: u16, color: Color) -> Style {
    Style {
        size,
        weight,
        color,
    }
}

pub struct Painter<'a> {
    pub res: &'a mut Resources,
    pub scene: Scene,
    pub hits: Vec<Hit>,
    clip: Rect,
    /// Height of the panel above everything.
    origin: f32,
    /// Everything is moved by this much.
    pub shift: (f32, f32),
    /// Everything is this opaque.
    pub alpha: f32,
}

impl<'a> Painter<'a> {
    /// `origin` is the height of the bar above, `below` that of the dock. Only the background goes behind them.
    pub fn new(res: &'a mut Resources, size: (f32, f32), origin: f32, below: f32) -> Self {
        res.fonts.next_frame();
        let scale = res.scale;
        let clip = Rect::new(
            0,
            0,
            (size.0 * scale).round() as i32,
            ((size.1 + origin + below) * scale).round() as i32,
        );
        Self {
            res,
            scene: Vec::with_capacity(160),
            hits: Vec::new(),
            clip,
            origin,
            shift: (0.0, 0.0),
            alpha: 1.0,
        }
    }

    fn px(&self, length: f32) -> i32 {
        (length * self.res.scale).round() as i32
    }

    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        let (x, y) = (x + self.shift.0, y + self.shift.1 + self.origin);
        let (left, top) = (self.px(x), self.px(y));
        Rect::new(left, top, self.px(x + w) - left, self.px(y + h) - top)
    }

    fn push(&mut self, bounds: Rect, shape: Shape) {
        let clip = bounds.intersect(&self.clip);
        if !clip.is_empty() {
            self.scene.push(Item {
                bounds,
                clip,
                shape,
            });
        }
    }

    /// Draws only inside of this area while `draw` runs.
    pub fn clipped(&mut self, area: [f32; 4], draw: impl FnOnce(&mut Self)) {
        let before = self.clip;
        self.clip = before.intersect(&self.rect(area[0], area[1], area[2], area[3]));
        draw(self);
        self.clip = before;
    }

    pub fn hit(&mut self, x: f32, y: f32, w: f32, h: f32, target: Target) {
        self.hits.push(Hit {
            x: x + self.shift.0,
            y: y + self.shift.1,
            w,
            h,
            target,
        });
    }

    pub fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Color) {
        let color = color.fade(self.alpha).pack();
        if color >> 24 > 0 {
            let radius = radius * self.res.scale;
            self.push(self.rect(x, y, w, h), Shape::Fill { color, radius });
        }
    }

    /// Text whose capitals are centred at `y`. Returns the width.
    pub fn text(
        &mut self,
        text: &str,
        x: f32,
        y: f32,
        style: Style,
        align: Align,
        max_width: Option<f32>,
    ) -> f32 {
        let scale = self.res.scale;
        let size = style.size * scale;
        let run = self.res.fonts.run(
            text,
            size,
            style.weight,
            max_width.map(|width| width * scale),
        );
        let width = run.width / scale;
        let color = style.color.fade(self.alpha).pack();
        if color >> 24 == 0 {
            return width;
        }
        let capital = self.res.fonts.capital(size, style.weight);
        let left = match align {
            Align::Left => x,
            Align::Center => x - width / 2.0,
            Align::Right => x - width,
        };
        let origin_x = self.px(left + self.shift.0);
        let origin_y = ((y + self.shift.1 + self.origin) * scale + capital / 2.0).round() as i32;
        let bounds = Rect::new(
            origin_x + run.ink.x,
            origin_y + run.ink.y,
            run.ink.w,
            run.ink.h,
        );
        self.push(
            bounds,
            Shape::Text {
                run,
                x: origin_x,
                y: origin_y,
                color,
            },
        );
        width
    }

    /// Offset between the start of the text and its first ink. Large text has to be aligned by its ink.
    pub fn bearing(&mut self, text: &str, size: f32, weight: u16) -> f32 {
        let scale = self.res.scale;
        self.res.fonts.run(text, size * scale, weight, None).ink.x as f32 / scale
    }

    /// Font size at which capitals and digits are this high.
    pub fn size_for_height(&mut self, height: f32, weight: u16) -> f32 {
        height / self.res.fonts.capital(1.0, weight)
    }

    pub fn symbol(&mut self, symbol: Symbol, x: f32, y: f32, size: f32, color: Color) {
        let color = color.fade(self.alpha).pack();
        if color >> 24 == 0 {
            return;
        }
        let mask = self.res.symbol(symbol, self.px(size) as u32);
        let left = self.px(x + self.shift.0 - size / 2.0);
        let top = self.px(y + self.shift.1 + self.origin - size / 2.0);
        self.push(
            Rect::new(left, top, mask.w, mask.h),
            Shape::Mask { mask, color },
        );
    }

    /// An application icon with its centre at this place.
    pub fn app_icon(&mut self, app: &App, x: f32, y: f32, size: f32, zoom: f32) {
        let source = Source::Icon(app.icon.clone());
        if self.picture(&source, x, y, size, zoom) {
            return;
        }
        // No icon, or not yet: the first letter on a plate.
        let (accent, half) = (self.res.theme.accent, size * zoom / 2.0);
        self.fill(
            x - half,
            y - half,
            half * 2.0,
            half * 2.0,
            half * 0.5,
            accent.fade(0.22),
        );
        self.text(
            &app.letter().to_string(),
            x,
            y,
            style(size * 0.46, 600, accent),
            Align::Center,
            None,
        );
    }

    pub fn picture(&mut self, source: &Source, x: f32, y: f32, size: f32, zoom: f32) -> bool {
        let pixels = self.px(size);
        let loaded = self.res.image(source, pixels as u32);
        // Until a cover is loaded, the one before stays: the same one in another size after the tablet was turned, or
        // that of the last title.
        let Some(image) = loaded.or_else(|| self.res.cover_before(source)) else {
            return false;
        };
        let opacity = (self.alpha * 255.0).round().clamp(0.0, 255.0) as u8;
        if opacity == 0 {
            return true;
        }
        let zoomed = (pixels as f32 * zoom).round() as i32;
        let left = self.px(x + self.shift.0) - zoomed / 2;
        let top = self.px(y + self.shift.1 + self.origin) - zoomed / 2;
        let bounds = Rect::new(left, top, zoomed, zoomed);
        self.push(
            bounds,
            if image.w == zoomed {
                Shape::Image { image, opacity }
            } else {
                Shape::Scaled { image, opacity }
            },
        );
        true
    }

    /// The picture of a window. While it is pressed it is a little smaller.
    pub fn card(&mut self, image: &Rc<Image>, x: f32, y: f32, zoom: f32) {
        let opacity = (self.alpha * 255.0).round().clamp(0.0, 255.0) as u8;
        if opacity == 0 {
            return;
        }
        let image = image.clone();
        let left = self.px(x + self.shift.0);
        let top = self.px(y + self.shift.1 + self.origin);
        let (w, h) = (image.w as f32 * zoom, image.h as f32 * zoom);
        let (w, h) = (w.round() as i32, h.round() as i32);
        let bounds = Rect::new(left + (image.w - w) / 2, top + (image.h - h) / 2, w, h);
        self.push(
            bounds,
            if zoom == 1.0 {
                Shape::Image { image, opacity }
            } else {
                Shape::Scaled { image, opacity }
            },
        );
    }

    /// The gradient below everything on the home surface.
    pub fn scrim(&mut self, across: bool, alpha: impl Fn(f32) -> f32, mirrored: bool) {
        let key = (self.clip.w, self.clip.h, mirrored);
        let scrim = match &self.res.scrim {
            Some((old, scrim)) if *old == key => scrim.clone(),
            _ => {
                let length = if across { self.clip.w } else { self.clip.h };
                // Dark text on a dark picture needs more help than light text on a light one.
                let base = if self.res.theme.shade.r > 0.5 {
                    0.35
                } else {
                    0.0
                };
                let at = |t: f32| base + (1.0 - base) * alpha(if mirrored { 1.0 - t } else { t });
                let scrim = Rc::new(Scrim::new(
                    self.res.theme.shade,
                    length as usize,
                    across,
                    at,
                ));
                self.res.scrim = Some((key, scrim.clone()));
                scrim
            }
        };
        self.push(self.clip, Shape::Scrim(scrim));
    }
}
