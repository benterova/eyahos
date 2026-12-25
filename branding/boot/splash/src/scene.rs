//! The story: an egg wobbles, cracks and opens; a yolk looks out, blinks and grins. Below it stands "eyahOS".
//! After `LOOP` the picture repeats a calm loop, so the start may end at any moment.
use crate::raster::{bounds, Affine, Canvas, Rect};
use crate::shapes::PARTS;
use std::f32::consts::PI;

/// Near-black of the wallpaper and lock screen.
pub const BACK: u32 = 0x090C0D;
/// Seconds after which the hatching is done and the loop begins, and the length of the loop.
pub const LOOP: f32 = 5.2;
pub const PERIOD: f32 = 6.0;
/// Seconds until the egg is closed again in the shutdown story.
pub const CLOSED: f32 = 1.6;
/// Width of the word in its own units.
const WORD: f32 = 1354.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Story {
    Start,
    Stop,
}

/// How the panel is turned against the way the picture is seen: where the picture's top edge lies on the panel.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Turn {
    None,
    /// The top of the picture is at the panel's right edge. With the bootloader's display setup (simpledrm) this is the
    /// tablet's landscape with the front camera up.
    Right,
    Half,
    Left,
}

impl Turn {
    pub fn from_degrees(d: u32) -> Option<Turn> {
        Some(match d {
            0 => Turn::None,
            90 => Turn::Right,
            180 => Turn::Half,
            270 => Turn::Left,
            _ => return None,
        })
    }

    /// The direction for the display driver `name`, when `self` is right for simpledrm. The real driver scans the panel out
    /// the other way round (seen on the tablet), so the same direction would be upside down there.
    pub fn on_driver(self, name: &str) -> Turn {
        if name.starts_with("simpledrm") {
            return self;
        }
        match self {
            Turn::None => Turn::Half,
            Turn::Right => Turn::Left,
            Turn::Half => Turn::None,
            Turn::Left => Turn::Right,
        }
    }

    /// From picture pixels to panel pixels, for a panel of w x h.
    fn to_panel(self, w: f32, h: f32) -> Affine {
        let m = |a, b, c, d, e, f| Affine { a, b, c, d, e, f };
        match self {
            Turn::None => Affine::ONE,
            Turn::Right => m(0.0, 1.0, -1.0, 0.0, w, 0.0),
            Turn::Half => m(-1.0, 0.0, 0.0, -1.0, w, h),
            Turn::Left => m(0.0, -1.0, 1.0, 0.0, 0.0, h),
        }
    }
}

/// 0 before a, 1 after b, smooth between.
fn ease(t: f32, a: f32, b: f32) -> f32 {
    let x = ((t - a) / (b - a)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Rises quickly, goes a little too far and settles at 1.
fn spring(t: f32, a: f32, b: f32) -> f32 {
    let x = ((t - a) / (b - a)).clamp(0.0, 1.0);
    if x >= 1.0 {
        return 1.0;
    }
    1.0 - (-6.0 * x).exp() * (x * 3.0 * PI).cos() * (1.0 - x)
}

/// One bump from 0 up to 1 and back to 0 between a and b.
fn bump(t: f32, a: f32, b: f32) -> f32 {
    let x = (t - a) / (b - a);
    if (0.0..1.0).contains(&x) {
        (x * PI).sin()
    } else {
        0.0
    }
}

/// A wobble that dies out: angle in radians.
fn wobble(t: f32, a: f32, b: f32, size: f32) -> f32 {
    let x = (t - a) / (b - a);
    if (0.0..1.0).contains(&x) {
        size * (x * 4.0 * PI).sin() * (1.0 - x)
    } else {
        0.0
    }
}

/// Everything that changes, in simple numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    lean: f32,
    hop: f32,
    squash: f32,
    cracks: usize,
    open: f32,
    tip: f32,
    awake: f32,
    grin: f32,
    look: f32,
    letters: [f32; 6],
}

fn pose(story: Story, t: f32) -> Pose {
    match story {
        Story::Start => {
            let l = if t > LOOP { (t - LOOP) % PERIOD } else { 0.0 };
            let blink = [(3.72, 3.88), (4.0, 4.16)].iter().map(|&(a, b)| bump(t, a, b)).fold(0.0, f32::max);
            let blink = blink.max(bump(l, 1.0, 1.18)).max(bump(l, 4.3, 4.48)).max(bump(l, 4.6, 4.78));
            Pose {
                lean: wobble(t, 0.4, 1.0, 0.10) + wobble(t, 1.2, 1.8, -0.13) + wobble(t, 2.0, 2.55, 0.16),
                hop: 14.0 * bump(t, 2.86, 3.10) + 9.0 * bump(l, 3.2, 3.5),
                squash: 0.05 * bump(t, 2.62, 2.86) + 0.03 * bump(t, 3.10, 3.28) + 0.018 * bump(l, 3.5, 3.7),
                cracks: [1.25, 1.42, 1.6, 2.05, 2.2, 2.35, 2.45].iter().filter(|&&a| t >= a).count(),
                open: if t < 2.86 { 0.0 } else { spring(t, 2.86, 3.7) },
                tip: 0.05 * (ease(l, 1.7, 2.0) - ease(l, 2.6, 2.9)),
                awake: ease(t, 3.4, 3.56) * (1.0 - blink),
                grin: ease(t, 4.15, 4.35),
                look: ease(l, 1.6, 1.8) - ease(l, 2.6, 2.8),
                letters: std::array::from_fn(|i| bump(t, 4.3 + 0.08 * i as f32, 4.62 + 0.08 * i as f32)),
            }
        }
        Story::Stop => Pose {
            lean: wobble(t, 1.1, CLOSED, 0.05),
            hop: 0.0,
            squash: 0.03 * bump(t, 0.95, 1.1),
            cracks: 7,
            open: 1.0 - ease(t, 0.6, 0.95),
            tip: 0.0,
            awake: 1.0 - ease(t, 0.35, 0.5),
            grin: 1.0 - ease(t, 0.15, 0.35),
            look: 0.0,
            letters: [0.0; 6],
        },
    }
}

/// Where each part is drawn, or None if it is hidden. In units of the figure or of the word.
fn place(name: &str, p: &Pose) -> Option<Affine> {
    let shut = p.open <= 0.001;
    let shown = |yes: bool| yes.then_some(());
    // The whole egg stands on (256, 480).
    let egg = Affine::shift(0.0, -p.hop).of(Affine::around(256.0, 480.0, 1.0 + p.squash, 1.0 - p.squash, p.lean));
    let yolk = egg.of(Affine::shift(0.0, 34.0 - 44.0 * p.open));
    let eye = |x: f32| yolk.of(Affine::shift(p.look * 9.0, 0.0)).of(Affine::around(x, 238.0, 1.0, p.awake.max(0.2), 0.0));
    if let Some(i) = name.strip_prefix("crack-") {
        // The crack starts in the middle and runs to both sides.
        let turn = [6, 3, 1, 0, 2, 4, 5][i.parse::<usize>().ok()?];
        return shown(shut && turn < p.cracks).map(|_| egg);
    }
    if let Some(i) = name.strip_prefix("letter-") {
        return Some(Affine::shift(0.0, -34.0 * p.letters.get(i.parse::<usize>().ok()?)?));
    }
    match name {
        // Smaller when the egg is in the air.
        "shadow" => Some(Affine::around(256.0, 494.0, 1.0 - p.hop / 60.0, 1.0 - p.hop / 60.0, 0.0)),
        "whole" => shown(shut).map(|_| egg),
        "bowl" => shown(!shut).map(|_| egg),
        "cap" => shown(!shut).map(|_| {
            // Lifted, tilted and foreshortened, so that it sits like a hat.
            let up = Affine::shift(6.0 * p.open, -161.0 * p.open);
            egg.of(up).of(Affine::around(256.0, 316.0, 1.0 - 0.14 * p.open, 1.0 - 0.32 * p.open, 0.21 * p.open + p.tip))
        }),
        "yolk" => shown(!shut).map(|_| yolk),
        "eye-l" => shown(!shut && p.awake > 0.15).map(|_| eye(206.0)),
        "eye-r" => shown(!shut && p.awake > 0.15).map(|_| eye(302.0)),
        "lid-l" | "lid-r" => shown(!shut && p.awake <= 0.15).map(|_| yolk),
        "smile" => shown(!shut && p.grin < 0.1).map(|_| yolk),
        "mouth" => shown(!shut && p.grin >= 0.1).map(|_| yolk.of(Affine::around(254.0, 268.0, 1.0, p.grin, 0.0))),
        _ => None,
    }
}

pub struct Scene {
    pub canvas: Canvas,
    pub turn: Turn,
    figure: Affine,
    word: Affine,
    now: Vec<Option<(Affine, Rect)>>,
}

impl Scene {
    pub fn new(w: i32, h: i32, turn: Turn) -> Self {
        let (vw, vh) = if matches!(turn, Turn::Right | Turn::Left) { (h, w) } else { (w, h) };
        let (vw, vh) = (vw as f32, vh as f32);
        // Everything fits a square in the middle, so it looks the same whichever way the tablet is held.
        let s = vw.min(vh) / 1200.0;
        let panel = turn.to_panel(w as f32, h as f32).of(Affine::shift(vw / 2.0, vh / 2.0)).of(Affine::around(0.0, 0.0, s, s, 0.0));
        let ws = 0.47;
        Scene {
            canvas: Canvas::new(w, h),
            turn,
            figure: panel.of(Affine::shift(-256.0 * 0.95, -284.0)).of(Affine::around(0.0, 0.0, 0.95, 0.95, 0.0)),
            word: panel.of(Affine::shift(-WORD * ws / 2.0, 352.0)).of(Affine::around(0.0, 0.0, ws, ws, 0.0)),
            now: Vec::new(),
        }
    }

    /// Draws the moment t (seconds since the story began) and returns the areas that changed.
    pub fn draw(&mut self, story: Story, t: f32) -> Vec<Rect> {
        let p = pose(story, t);
        let next: Vec<_> = PARTS
            .iter()
            .map(|part| {
                let base = if part.name.starts_with("letter") { self.word } else { self.figure };
                place(part.name, &p).map(|m| base.of(m)).map(|m| (m, bounds(part, &m).cut(self.canvas.all())))
            })
            .collect();
        let mut dirty = Vec::new();
        if self.now.is_empty() {
            dirty.push(self.canvas.all());
        } else {
            // One area for the figure, and one for each letter.
            let mut figure = Rect::EMPTY;
            for ((part, old), new) in PARTS.iter().zip(&self.now).zip(&next) {
                if old == new {
                    continue;
                }
                let r = [old, new].into_iter().flatten().fold(Rect::EMPTY, |r, (_, b)| r.union(*b));
                if part.name.starts_with("letter") {
                    dirty.push(r);
                } else {
                    figure = figure.union(r);
                }
            }
            dirty.push(figure);
            dirty.retain(|r| !r.is_empty());
        }
        for &r in &dirty {
            self.canvas.clear(r, BACK);
            for (part, m) in PARTS.iter().zip(&next) {
                if let Some((m, b)) = m {
                    if !b.cut(r).is_empty() {
                        part.shapes.iter().for_each(|s| self.canvas.fill(s, m, b.cut(r)));
                    }
                }
            }
        }
        self.now = next;
        dirty
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_parts_are_known() {
        let open = pose(Story::Start, LOOP);
        let shut = pose(Story::Start, 2.6);
        for part in PARTS {
            let asleep = Pose { awake: 0.0, grin: 0.0, ..open };
            assert!([&open, &shut, &asleep].iter().any(|p| place(part.name, p).is_some()), "{} is never drawn", part.name);
        }
    }

    #[test]
    fn small_areas_give_the_same_picture_as_a_full_drawing() {
        for turn in [Turn::Right, Turn::None] {
            let mut a = Scene::new(300, 480, turn);
            for i in 0..300 {
                let t = i as f32 / 24.0;
                a.draw(Story::Start, t);
                if i % 7 == 0 {
                    let mut b = Scene::new(300, 480, turn);
                    b.draw(Story::Start, t);
                    assert!(a.canvas.px == b.canvas.px, "different at {t} s");
                }
            }
        }
    }

    #[test]
    fn loop_joins_without_a_jump() {
        let a = pose(Story::Start, LOOP + PERIOD - 0.001);
        let b = pose(Story::Start, LOOP + PERIOD + 0.001);
        assert!((a.look - b.look).abs() < 0.01 && (a.hop - b.hop).abs() < 0.1 && a.awake == b.awake && a.lean == b.lean);
    }

    #[test]
    fn calm_most_of_the_loop() {
        let mut s = Scene::new(300, 480, Turn::Right);
        s.draw(Story::Start, LOOP);
        let n = 25 * PERIOD as usize;
        let busy = (1..=n).filter(|i| !s.draw(Story::Start, LOOP + *i as f32 / 25.0).is_empty()).count();
        assert!(busy * 2 < n, "{busy} of {n} frames change");
    }

    #[test]
    fn stays_away_from_the_edges_and_is_centred() {
        for turn in [Turn::None, Turn::Right, Turn::Half, Turn::Left] {
            let mut s = Scene::new(1200, 1920, turn);
            let mut used = Rect::EMPTY;
            for i in 0..130 {
                s.draw(Story::Start, i as f32 / 25.0);
                used = s.now.iter().flatten().fold(used, |r, (_, b)| r.union(*b));
            }
            assert!(used.x0 > 90 && used.x1 < 1110 && used.y0 > 450 && used.y1 < 1470, "{turn:?} {used:?}");
        }
    }

    #[test]
    fn upright_with_both_drivers() {
        // Measured on the tablet: upright is the panel's right edge with simpledrm, and with msm the left edge, which is
        // the desktop's "rotate90": picture pixel (x, y) at panel pixel (y, 1920 - x).
        assert_eq!(Turn::Right.on_driver("simpledrmdrmfb").to_panel(1200.0, 1920.0).apply((100.0, 30.0)), (1170.0, 100.0));
        assert_eq!(Turn::Right.on_driver("msmdrmfb").to_panel(1200.0, 1920.0).apply((100.0, 30.0)), (30.0, 1820.0));
    }
}
