//! Fills polygons with smooth edges into a 32-bit picture. Overlapping outlines of a shape count as one (non-zero winding).

pub struct Shape {
    pub color: u32,
    pub outlines: &'static [&'static [(f32, f32)]],
}

pub struct Part {
    pub name: &'static str,
    pub shapes: &'static [Shape],
}

/// x' = a*x + c*y + e, y' = b*x + d*y + f
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl Affine {
    pub const ONE: Affine = Affine { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    pub fn shift(x: f32, y: f32) -> Self {
        Affine { e: x, f: y, ..Self::ONE }
    }

    /// Scale and then turn (radians, clockwise on the screen) around a point.
    pub fn around(x: f32, y: f32, sx: f32, sy: f32, turn: f32) -> Self {
        let (s, c) = turn.sin_cos();
        let m = Affine { a: c * sx, b: s * sx, c: -s * sy, d: c * sy, e: 0.0, f: 0.0 };
        Affine::shift(x, y).of(m).of(Affine::shift(-x, -y))
    }

    /// `self` applied after `i`.
    pub fn of(self, i: Affine) -> Self {
        Affine {
            a: self.a * i.a + self.c * i.b,
            b: self.b * i.a + self.d * i.b,
            c: self.a * i.c + self.c * i.d,
            d: self.b * i.c + self.d * i.d,
            e: self.a * i.e + self.c * i.f + self.e,
            f: self.b * i.e + self.d * i.f + self.f,
        }
    }

    pub fn apply(&self, p: (f32, f32)) -> (f32, f32) {
        (self.a * p.0 + self.c * p.1 + self.e, self.b * p.0 + self.d * p.1 + self.f)
    }
}

/// Whole pixels, right and bottom not included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Rect {
    pub const EMPTY: Rect = Rect { x0: i32::MAX, y0: i32::MAX, x1: i32::MIN, y1: i32::MIN };

    pub fn is_empty(&self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }
    pub fn union(self, o: Rect) -> Rect {
        Rect { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }
    pub fn cut(self, o: Rect) -> Rect {
        Rect { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) }
    }
}

/// Lines sampled per pixel row; along the row the coverage is exact.
const SUB: i32 = 4;

pub struct Canvas {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
    hits: Vec<(i32, f32, i32)>,
    cover: Vec<f32>,
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Self {
        Canvas { w, h, px: vec![0; (w * h) as usize], hits: Vec::new(), cover: vec![0.0; w as usize + 2] }
    }

    pub fn all(&self) -> Rect {
        Rect { x0: 0, y0: 0, x1: self.w, y1: self.h }
    }

    pub fn clear(&mut self, r: Rect, color: u32) {
        let r = r.cut(self.all());
        if r.is_empty() {
            return;
        }
        for y in r.y0..r.y1 {
            let o = (y * self.w) as usize;
            self.px[o + r.x0 as usize..o + r.x1 as usize].fill(color);
        }
    }

    pub fn fill(&mut self, s: &Shape, t: &Affine, clip: Rect) {
        let clip = clip.cut(self.all());
        if clip.is_empty() {
            return;
        }
        self.hits.clear();
        let (top, bottom) = (clip.y0 * SUB, clip.y1 * SUB);
        for o in s.outlines {
            let Some(&last) = o.last() else { continue };
            let mut p = t.apply(last);
            for &q in o.iter() {
                let q = t.apply(q);
                let (dir, a, b) = if p.1 < q.1 { (1, p, q) } else { (-1, q, p) };
                // Sample lines lie at (n + 0.5) / SUB.
                let n0 = ((a.1 * SUB as f32 - 0.5).ceil() as i32).max(top);
                let n1 = ((b.1 * SUB as f32 - 0.5).ceil() as i32).min(bottom);
                if n0 < n1 {
                    let slope = (b.0 - a.0) / (b.1 - a.1);
                    for n in n0..n1 {
                        let y = (n as f32 + 0.5) / SUB as f32;
                        self.hits.push((n, a.0 + (y - a.1) * slope, dir));
                    }
                }
                p = q;
            }
        }
        self.hits.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));

        let (mut i, x0, width) = (0, clip.x0 as f32, (clip.x1 - clip.x0) as usize);
        while i < self.hits.len() {
            let row = self.hits[i].0.div_euclid(SUB);
            let (mut lo, mut hi) = (width, 0);
            while i < self.hits.len() && self.hits[i].0.div_euclid(SUB) == row {
                // One sample line: spans where the winding number is not zero.
                let n = self.hits[i].0;
                let (mut wind, mut from) = (0, 0.0);
                while i < self.hits.len() && self.hits[i].0 == n {
                    let (_, x, d) = self.hits[i];
                    if wind == 0 {
                        from = x;
                    }
                    wind += d;
                    if wind == 0 {
                        let (a, b) = ((from - x0).clamp(0.0, width as f32), (x - x0).clamp(0.0, width as f32));
                        if b > a {
                            step(&mut self.cover, a, 1.0);
                            step(&mut self.cover, b, -1.0);
                            lo = lo.min(a as usize);
                            hi = hi.max(b as usize + 2);
                        }
                    }
                    i += 1;
                }
            }
            let (mut sum, line) = (0.0, (row * self.w + clip.x0) as usize);
            for x in lo..hi.min(self.cover.len()) {
                sum += self.cover[x];
                self.cover[x] = 0.0;
                if x < width {
                    let p = &mut self.px[line + x];
                    *p = mix(*p, s.color, sum / SUB as f32);
                }
            }
        }
    }
}

/// Adds the edge of a span to the list of changes, so that the running sum gives the exact cover of each pixel.
fn step(cover: &mut [f32], x: f32, v: f32) {
    let (i, part) = (x as usize, x.fract());
    cover[i] += v * (1.0 - part);
    cover[i + 1] += v * part;
}

fn mix(under: u32, over: u32, a: f32) -> u32 {
    let a = (a * 256.0 + 0.5) as u32;
    if a >= 256 {
        return over;
    }
    if a == 0 {
        return under;
    }
    let one = |s: u32| ((((under >> s) & 255) * (256 - a) + ((over >> s) & 255) * a + 128) >> 8) << s;
    one(0) | one(8) | one(16)
}

pub fn bounds(p: &Part, t: &Affine) -> Rect {
    let mut b = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &q in p.shapes.iter().flat_map(|s| s.outlines.iter()).flat_map(|o| o.iter()) {
        let q = t.apply(q);
        b = (b.0.min(q.0), b.1.min(q.1), b.2.max(q.0), b.3.max(q.1));
    }
    if b.0 > b.2 {
        return Rect::EMPTY;
    }
    Rect { x0: b.0.floor() as i32, y0: b.1.floor() as i32, x1: b.2.ceil() as i32 + 1, y1: b.3.ceil() as i32 + 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    static SQUARE: Shape = Shape { color: 0xFFFFFF, outlines: &[&[(2.0, 2.0), (6.0, 2.0), (6.0, 6.0), (2.0, 6.0)]] };
    // Two squares that overlap and turn the same way: the overlap must be neither brighter nor a hole.
    static TWICE: Shape = Shape {
        color: 0xFFFFFF,
        outlines: &[
            &[(2.0, 2.0), (6.0, 2.0), (6.0, 6.0), (2.0, 6.0)],
            &[(4.0, 2.0), (8.0, 2.0), (8.0, 6.0), (4.0, 6.0)],
        ],
    };

    fn sum(c: &Canvas) -> u32 {
        c.px.iter().map(|p| p & 255).sum()
    }

    #[test]
    fn square_is_exact() {
        let mut c = Canvas::new(10, 10);
        c.fill(&SQUARE, &Affine::ONE, c.all());
        for y in 0..10 {
            for x in 0..10 {
                let inside = (2..6).contains(&x) && (2..6).contains(&y);
                assert_eq!(c.px[y * 10 + x], if inside { 0xFFFFFF } else { 0 }, "{x},{y}");
            }
        }
    }

    #[test]
    fn half_pixels_are_half_covered() {
        let mut c = Canvas::new(10, 10);
        c.fill(&SQUARE, &Affine::shift(0.5, 0.5), c.all());
        assert_eq!(c.px[4 * 10 + 4], 0xFFFFFF);
        for at in [4 * 10 + 2, 2 * 10 + 4, 4 * 10 + 6, 6 * 10 + 4] {
            assert!((c.px[at] & 255).abs_diff(128) <= 1);
        }
    }

    #[test]
    fn overlaps_count_once() {
        let mut c = Canvas::new(10, 10);
        c.fill(&TWICE, &Affine::ONE, c.all());
        assert_eq!(sum(&c), 6 * 4 * 255);
    }

    #[test]
    fn drawing_outside_or_across_the_edge_is_safe() {
        for (x, y) in [(-4.0, 0.0), (5.5, 0.0), (0.0, -4.5), (0.0, 7.0), (-100.0, 0.0), (100.0, 100.0)] {
            let mut c = Canvas::new(10, 10);
            c.fill(&SQUARE, &Affine::shift(x, y), c.all());
            c.fill(&SQUARE, &Affine::shift(x, y), Rect { x0: -5, y0: -5, x1: 50, y1: 50 });
        }
    }

    #[test]
    fn clip_is_kept() {
        let mut c = Canvas::new(10, 10);
        c.fill(&SQUARE, &Affine::ONE, Rect { x0: 3, y0: 3, x1: 5, y1: 4 });
        assert_eq!(sum(&c), 2 * 255);
    }

    #[test]
    fn affine_order_and_turn() {
        let t = Affine::around(10.0, 10.0, 2.0, 1.0, std::f32::consts::FRAC_PI_2);
        let (x, y) = t.apply((11.0, 10.0));
        assert!((x - 10.0).abs() < 1e-4 && (y - 12.0).abs() < 1e-4, "{x} {y}");
    }
}
