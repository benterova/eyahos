// SPDX-License-Identifier: GPL-3.0-only

//! Motion: springs, flings, and the speed of a finger.

use std::time::{Duration, Instant};

/// A damped spring. The step is the exact solution of the motion, so it does not depend on the frame rate, and the
/// target can change at any time without a jump in position or speed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    pub pos: f32,
    pub vel: f32,
    pub target: f32,
    /// Undamped angular frequency in 1/s. The motion takes roughly `6 / omega` seconds.
    omega: f32,
    /// 1 stops without passing the target, less than 1 passes it a little.
    zeta: f32,
}

impl Spring {
    pub const fn new(pos: f32, omega: f32, zeta: f32) -> Self {
        Self {
            pos,
            vel: 0.0,
            target: pos,
            omega,
            zeta,
        }
    }

    /// Stops the motion and stays at `pos`, for example under a finger.
    pub fn hold(&mut self, pos: f32) {
        *self = Self::new(pos, self.omega, self.zeta);
    }

    pub fn resting(&self) -> bool {
        self.pos == self.target && self.vel == 0.0
    }

    /// Advances by `dt` seconds. `rest` is the distance at which nobody sees a difference any more.
    pub fn step(&mut self, dt: f32, rest: f32) {
        if self.resting() || dt <= 0.0 {
            return;
        }
        let (x, v, w, z) = (self.pos - self.target, self.vel, self.omega, self.zeta);
        let (x, v) = if z < 1.0 {
            let wd = w * (1.0 - z * z).sqrt();
            let b = (v + z * w * x) / wd;
            let decay = (-z * w * dt).exp();
            let (sin, cos) = (wd * dt).sin_cos();
            let position = decay * (x * cos + b * sin);
            let speed = -z * w * position + decay * wd * (b * cos - x * sin);
            (position, speed)
        } else {
            let b = v + w * x;
            let decay = (-w * dt).exp();
            let position = decay * (x + b * dt);
            (position, decay * b - w * position)
        };
        if x.abs() < rest && v.abs() < rest * w {
            self.pos = self.target;
            self.vel = 0.0;
        } else {
            self.pos = self.target + x;
            self.vel = v;
        }
    }
}

/// Lets a value pass its end by less and less, up to `limit`.
pub fn rubber_band(over: f32, limit: f32) -> f32 {
    let distance = over.abs();
    (distance * limit * 0.55 / (limit + 0.55 * distance)).copysign(over)
}

/// A scroll position between 0 and `max`, moved by a finger, by its own speed, or towards a target.
#[derive(Debug, Clone, Copy)]
pub struct Scroller {
    pub pos: f32,
    pub vel: f32,
    pub max: f32,
    glide: Option<Spring>,
    held: bool,
}

const FRICTION: f32 = 2.6;

impl Scroller {
    pub const fn new() -> Self {
        Self {
            pos: 0.0,
            vel: 0.0,
            max: 0.0,
            glide: None,
            held: false,
        }
    }

    /// Follows a finger. `raw` may lie outside of the range.
    pub fn drag(&mut self, raw: f32) {
        self.held = true;
        self.glide = None;
        self.vel = 0.0;
        self.pos = if raw < 0.0 {
            rubber_band(raw, 160.0)
        } else if raw > self.max {
            self.max + rubber_band(raw - self.max, 160.0)
        } else {
            raw
        };
    }

    pub fn release(&mut self, vel: f32) {
        self.held = false;
        self.vel = vel;
    }

    /// Moves towards `target` and keeps the current speed.
    pub fn glide_to(&mut self, target: f32) {
        let mut spring = self
            .glide
            .unwrap_or_else(|| Spring::new(self.pos, 20.0, 0.92));
        if self.glide.is_none() {
            spring.vel = self.vel;
        }
        spring.target = target;
        self.held = false;
        self.vel = 0.0;
        self.glide = Some(spring);
    }

    pub fn jump(&mut self, pos: f32) {
        self.pos = pos;
        self.vel = 0.0;
        self.held = false;
        self.glide = None;
    }

    pub fn moving(&self) -> bool {
        !self.held
            && (self.vel != 0.0
                || self.glide.is_some_and(|glide| !glide.resting())
                || (self.glide.is_none() && self.outside() != 0.0))
    }

    fn outside(&self) -> f32 {
        self.pos.min(0.0) + (self.pos - self.max).max(0.0)
    }

    pub fn step(&mut self, dt: f32) {
        if self.held {
            return;
        }
        if let Some(glide) = &mut self.glide {
            glide.step(dt, 0.3);
            self.pos = glide.pos;
            return;
        }
        if self.outside() == 0.0 {
            let decay = (-FRICTION * dt).exp();
            self.pos += self.vel * (1.0 - decay) / FRICTION;
            self.vel *= decay;
            if self.vel.abs() < 12.0 {
                self.vel = 0.0;
            }
        } else {
            // Past the end: come back, starting with the speed that is left.
            let mut spring = Spring::new(self.pos, 18.0, 1.0);
            spring.vel = self.vel;
            spring.target = self.pos.clamp(0.0, self.max);
            spring.step(dt, 0.3);
            (self.pos, self.vel) = (spring.pos, spring.vel);
        }
    }
}

/// Speed of a finger over its last few positions.
#[derive(Debug, Default, Clone)]
pub struct Velocity {
    samples: Vec<(Instant, f32, f32)>,
}

const WINDOW: Duration = Duration::from_millis(80);

impl Velocity {
    pub fn push(&mut self, at: Instant, x: f32, y: f32) {
        self.samples
            .retain(|(t, ..)| at.duration_since(*t) <= WINDOW);
        self.samples.push((at, x, y));
    }

    /// Speed in units per second when the finger is lifted at `at`. A finger that paused before has none.
    pub fn at(&self, at: Instant) -> (f32, f32) {
        let mut recent = self
            .samples
            .iter()
            .filter(|(t, ..)| at.duration_since(*t) <= WINDOW);
        let (Some(first), Some(last)) = (recent.next(), recent.next_back()) else {
            return (0.0, 0.0);
        };
        if at.duration_since(last.0) > Duration::from_millis(50) {
            return (0.0, 0.0);
        }
        let dt = last.0.duration_since(first.0).as_secs_f32().max(0.004);
        ((last.1 - first.1) / dt, (last.2 - first.2) / dt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_reaches_its_target_at_any_frame_rate() {
        for rate in [30.0, 60.0, 90.0] {
            let mut spring = Spring::new(0.0, 20.0, 0.85);
            spring.target = 100.0;
            for _ in 0..(rate as usize) {
                spring.step(1.0 / rate, 0.1);
            }
            assert!(spring.resting(), "{rate} Hz: {spring:?}");
        }
    }

    #[test]
    fn spring_does_not_depend_on_the_step() {
        let mut coarse = Spring::new(0.0, 15.0, 0.7);
        coarse.target = 50.0;
        let mut fine = coarse;
        coarse.step(0.1, 0.0);
        for _ in 0..100 {
            fine.step(0.001, 0.0);
        }
        assert!((coarse.pos - fine.pos).abs() < 0.01);
        assert!((coarse.vel - fine.vel).abs() < 0.2);
    }

    #[test]
    fn critical_spring_does_not_pass_the_target() {
        let mut spring = Spring::new(0.0, 20.0, 1.0);
        spring.target = 1.0;
        for _ in 0..200 {
            spring.step(0.005, 0.0001);
            assert!(spring.pos <= 1.0);
        }
    }

    #[test]
    fn spring_keeps_its_speed_when_the_target_changes() {
        let mut spring = Spring::new(0.0, 20.0, 1.0);
        spring.target = 100.0;
        spring.step(0.05, 0.1);
        let before = spring.vel;
        spring.target = 0.0;
        spring.step(0.0001, 0.1);
        assert!((spring.vel - before).abs() < before * 0.05);
    }

    #[test]
    fn rubber_band_is_odd_and_bounded() {
        assert_eq!(rubber_band(0.0, 100.0), 0.0);
        assert_eq!(rubber_band(-30.0, 100.0), -rubber_band(30.0, 100.0));
        assert!(rubber_band(10_000.0, 100.0) < 100.0);
        assert!(rubber_band(10.0, 100.0) < 10.0);
    }

    #[test]
    fn fling_comes_back_into_range() {
        let mut scroller = Scroller::new();
        scroller.max = 100.0;
        scroller.drag(90.0);
        scroller.release(3000.0);
        let mut furthest: f32 = 0.0;
        for _ in 0..200 {
            scroller.step(1.0 / 60.0);
            furthest = furthest.max(scroller.pos);
        }
        assert!(furthest > 100.0);
        assert!(!scroller.moving());
        assert_eq!(scroller.pos, 100.0);
    }

    #[test]
    fn glide_takes_over_the_speed_of_a_fling() {
        let mut scroller = Scroller::new();
        scroller.max = 1000.0;
        scroller.release(500.0);
        scroller.glide_to(600.0);
        scroller.step(0.001);
        assert!(scroller.pos > 0.4, "{}", scroller.pos);
        for _ in 0..120 {
            scroller.step(1.0 / 60.0);
        }
        assert_eq!(scroller.pos, 600.0);
    }

    #[test]
    fn velocity_of_a_steady_and_of_a_resting_finger() {
        let start = Instant::now();
        let mut velocity = Velocity::default();
        for i in 0..10 {
            velocity.push(start + Duration::from_millis(i * 10), 0.0, i as f32 * 10.0);
        }
        let (x, y) = velocity.at(start + Duration::from_millis(95));
        assert_eq!(x, 0.0);
        assert!((y - 1000.0).abs() < 1.0);
        assert_eq!(velocity.at(start + Duration::from_millis(300)), (0.0, 0.0));
    }
}
