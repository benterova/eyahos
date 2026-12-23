// SPDX-License-Identifier: GPL-3.0-only

//! The row of open windows on the home view. The one used last is at the right end, older ones follow to the left, as in
//! the overview of the compositor.

use crate::anim::{Scroller, Spring, rubber_band};
use crate::apps::App;
use crate::canvas::Image;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Space between two cards.
pub const GAP: f32 = 24.0;
pub const RADIUS: f32 = 16.0;
/// Height of the line with icon and name above a card, with the space below it.
pub const LABEL: f32 = 32.0;
/// The part of its height that a card has to be moved by to close the window, and the speed that is enough for it.
const CLOSE_PART: f32 = 1.0 / 3.0;
const CLOSE_SPEED: f32 = 500.0;
/// A window that is still open after this time, for example because it asks whether to save, gets its card back.
const CLOSE_LIMIT: Duration = Duration::from_millis(1500);
/// Sliding along the gesture bar activates every window that passes by. Only one that stays was used.
const USED_AFTER: Duration = Duration::from_millis(1000);
/// Between two windows there is a moment without an active one.
const HOME_AFTER: Duration = Duration::from_millis(250);

/// A window, as the compositor describes it.
#[derive(Debug, Clone, Default)]
pub struct Window {
    pub id: u32,
    pub app_id: String,
    pub title: String,
    pub active: bool,
}

pub struct Task {
    pub id: u32,
    pub app_id: String,
    pub title: String,
    pub app: Option<Arc<App>>,
    pub picture: Option<Rc<Image>>,
    /// Width of the card divided by its height.
    aspect: f32,
    /// Left end of the card, counted from the right end of the row to the left.
    place: Spring,
    /// How far the card is moved up. Negative is up.
    pub lift: Spring,
    closing: Option<Instant>,
}

impl Task {
    pub fn name(&self) -> &str {
        match &self.app {
            Some(app) => &app.name,
            None if self.title.is_empty() => &self.app_id,
            None => &self.title,
        }
    }
}

/// The part of the screen for the row, in the coordinates of the home view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub left: f32,
    pub right: f32,
    /// Where the first card starts if there are only a few.
    pub start: f32,
    /// Top of the pictures and their height.
    pub top: f32,
    pub height: f32,
}

pub struct Tasks {
    /// The one used last is first.
    pub all: Vec<Task>,
    pub scroll: Scroller,
    pub area: Area,
    /// 0 without open windows, 1 with. The clock makes room.
    pub shown: Spring,
    /// The active window, the one that was active last, and when that changed.
    active: Option<u32>,
    last: Option<u32>,
    changed: Instant,
    settled: bool,
}

impl Tasks {
    pub fn new() -> Self {
        Self {
            all: Vec::new(),
            scroll: Scroller::new(),
            area: Area {
                left: 0.0,
                right: 0.0,
                start: 0.0,
                top: 0.0,
                height: 1.0,
            },
            shown: Spring::new(0.0, 18.0, 1.0),
            active: None,
            last: None,
            changed: Instant::now(),
            settled: true,
        }
    }

    /// Whether a window covers the home view.
    pub const fn covered(&self) -> bool {
        self.active.is_some()
    }

    pub const fn active(&self) -> Option<u32> {
        self.active
    }

    pub fn find(&self, id: u32) -> Option<&Task> {
        self.all.iter().find(|task| task.id == id)
    }

    fn find_mut(&mut self, id: u32) -> Option<&mut Task> {
        self.all.iter_mut().find(|task| task.id == id)
    }

    /// A window opened or changed. Returns whether it became active or stopped being so.
    pub fn update(&mut self, window: Window, screen: f32, now: Instant) -> bool {
        let id = window.id;
        if let Some(task) = self.find_mut(id) {
            task.app_id = window.app_id;
            task.title = window.title;
        } else {
            self.all.push(Task {
                id,
                app_id: window.app_id,
                title: window.title,
                app: None,
                picture: None,
                aspect: screen,
                place: Spring::new(0.0, 20.0, 0.95),
                lift: Spring::new(0.0, 22.0, 0.9),
                closing: None,
            });
            self.place(true);
        }
        let was = self.active == Some(id);
        if window.active == was {
            return false;
        }
        if window.active {
            self.active = Some(id);
            self.last = Some(id);
        } else {
            self.active = None;
            if now.duration_since(self.changed) >= USED_AFTER || self.settled {
                self.used(id);
            }
        }
        self.changed = now;
        self.settled = false;
        true
    }

    pub fn closed(&mut self, id: u32, now: Instant) {
        self.all.retain(|task| task.id != id);
        if self.active == Some(id) {
            self.active = None;
            self.changed = now;
        }
        self.place(false);
    }

    fn used(&mut self, id: u32) {
        if let Some(at) = self.all.iter().position(|task| task.id == id) {
            let task = self.all.remove(at);
            self.all.insert(0, task);
            self.scroll.jump(0.0);
            self.place(true);
        }
    }

    /// Finds the applications of the windows: the one that fits best.
    pub fn name_all(&mut self, apps: &[Arc<App>]) {
        for task in &mut self.all {
            task.app = apps
                .iter()
                .map(|app| (app.kinship(&task.app_id), app))
                .filter(|(kinship, _)| *kinship > 0)
                // The first of several that fit equally well.
                .reduce(|best, other| if other.0 > best.0 { other } else { best })
                .map(|(_, app)| app.clone());
        }
    }

    /// The windows of an application, the one used last first.
    pub fn of<'a>(&'a self, app: &'a App) -> impl Iterator<Item = u32> + 'a {
        self.all
            .iter()
            .filter(|task| {
                task.app.as_ref().is_some_and(|best| {
                    // The same application may be installed twice, for example also as a Flatpak.
                    let own = app.kinship(&task.app_id);
                    best.id == app.id || (own > 0 && own == best.kinship(&task.app_id))
                })
            })
            .map(|task| task.id)
    }

    pub fn set_picture(&mut self, id: u32, picture: Image) {
        if let Some(task) = self.find_mut(id) {
            task.aspect = picture.w as f32 / picture.h.max(1) as f32;
            task.picture = Some(Rc::new(picture));
            self.place(false);
        }
    }

    pub fn forget_pictures(&mut self) {
        for task in &mut self.all {
            task.picture = None;
        }
    }

    pub fn set_area(&mut self, area: Area) {
        if self.area != area {
            self.area = area;
            self.place(true);
        }
    }

    /// Width of the picture of a window with this shape. Very wide and very narrow windows are cut.
    pub fn width(aspect: f32, height: f32) -> f32 {
        (aspect.clamp(0.5, 1.9) * height).round()
    }

    fn place(&mut self, jump: bool) {
        let height = self.area.height;
        let mut offset = 0.0;
        for task in &mut self.all {
            offset += Self::width(task.aspect, height);
            task.place.target = offset;
            if jump {
                task.place.hold(offset);
            }
            offset += GAP;
        }
        let room = self.area.right - self.area.start;
        self.scroll.max = (offset - GAP - room).max(0.0);
        if self.scroll.pos > self.scroll.max && !self.scroll.moving() {
            self.scroll.glide_to(self.scroll.max);
        }
        self.shown.target = f32::from(u8::from(!self.all.is_empty()));
    }

    /// Left end and width of a card.
    pub fn span(&self, task: &Task) -> (f32, f32) {
        let width = Self::width(task.aspect, self.area.height);
        let total = self.all.last().map_or(0.0, |last| last.place.target);
        // A row that does not fill its place starts below the clock.
        let end = self.area.right.min(self.area.start + total);
        (end - task.place.pos + self.scroll.pos, width)
    }

    // Closing

    pub fn drag(&mut self, id: u32, dy: f32) {
        if let Some(task) = self.find_mut(id) {
            task.closing = None;
            task.lift
                .hold(if dy > 0.0 { rubber_band(dy, 30.0) } else { dy });
        }
    }

    /// The finger let go of a card. Returns whether the window has to close.
    pub fn drop_card(&mut self, id: u32, speed: f32, now: Instant) -> bool {
        let height = self.area.height;
        let Some(task) = self.find_mut(id) else {
            return false;
        };
        let far = -task.lift.pos > height * CLOSE_PART;
        let close = speed < -CLOSE_SPEED || (far && speed < CLOSE_SPEED);
        task.lift.vel = speed.clamp(-5000.0, 5000.0);
        task.lift.target = 0.0;
        if close {
            task.lift.target = -(height * 1.6);
            task.closing = Some(now + CLOSE_LIMIT);
        }
        close
    }

    pub fn opacity(&self, task: &Task) -> f32 {
        1.0 - (-task.lift.pos / (self.area.height * 1.3)).clamp(0.0, 1.0)
    }

    // Time

    /// Returns whether anything moves.
    pub fn step(&mut self, dt: f32, now: Instant) -> bool {
        if !self.settled && self.next_change().is_some_and(|at| now >= at) {
            self.settled = true;
            // Whoever goes home has used the last window, however short it was.
            if let Some(id) = self.active.or(self.last) {
                self.used(id);
            }
        }
        // Nobody sees the way there.
        if self.covered() {
            self.shown.hold(self.shown.target);
        }
        self.shown.step(dt, 0.004);
        self.scroll.step(dt);
        let mut moving = !self.shown.resting() || self.scroll.moving();
        for task in &mut self.all {
            if task.closing.is_some_and(|limit| now >= limit) {
                task.closing = None;
                task.lift.target = 0.0;
            }
            task.place.step(dt, 0.3);
            task.lift.step(dt, 0.3);
            moving |= !task.place.resting() || !task.lift.resting();
        }
        moving
    }

    fn next_change(&self) -> Option<Instant> {
        let after = if self.active.is_some() {
            USED_AFTER
        } else {
            HOME_AFTER
        };
        (!self.settled).then(|| self.changed + after)
    }

    pub fn next_wake(&self) -> Option<Instant> {
        let closing = self.all.iter().filter_map(|task| task.closing).min();
        [closing, self.next_change()].into_iter().flatten().min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u32, active: bool) -> Window {
        Window {
            id,
            active,
            ..Window::default()
        }
    }

    fn tasks() -> (Tasks, Instant) {
        let mut tasks = Tasks::new();
        tasks.set_area(Area {
            left: 0.0,
            right: 760.0,
            start: 72.0,
            top: 500.0,
            height: 180.0,
        });
        (tasks, Instant::now())
    }

    fn order(tasks: &Tasks) -> Vec<u32> {
        tasks.all.iter().map(|task| task.id).collect()
    }

    #[test]
    fn a_window_comes_first_once_it_was_used() {
        let (mut tasks, start) = tasks();
        let at = |ms| start + Duration::from_millis(ms);
        for id in 1..=3 {
            tasks.update(window(id, false), 1.6, start);
        }
        tasks.update(window(2, true), 1.6, at(0));
        tasks.step(0.01, at(1100));
        assert_eq!(order(&tasks), [2, 1, 3]);
        // Going home changes nothing.
        tasks.update(window(2, false), 1.6, at(2000));
        tasks.step(0.01, at(4000));
        assert_eq!(order(&tasks), [2, 1, 3]);
        assert!(!tasks.covered() && tasks.next_wake().is_none());
    }

    #[test]
    fn windows_that_pass_by_keep_their_place() {
        let (mut tasks, start) = tasks();
        let at = |ms| start + Duration::from_millis(ms);
        for id in 1..=3 {
            tasks.update(window(id, false), 1.6, start);
        }
        for (i, id) in [1, 2, 3].into_iter().enumerate() {
            let now = i as u64 * 300;
            tasks.update(window(id, true), 1.6, at(now));
            tasks.step(0.01, at(now + 100));
            if id < 3 {
                tasks.update(window(id, false), 1.6, at(now + 250));
            }
        }
        tasks.step(0.01, at(5000));
        assert_eq!(order(&tasks), [3, 1, 2]);
    }

    #[test]
    fn few_cards_start_at_the_clock_and_many_end_at_the_right() {
        let (mut tasks, now) = tasks();
        tasks.update(window(1, false), 1.6, now);
        assert_eq!(tasks.span(&tasks.all[0]), (72.0, 288.0));
        for id in 2..=5 {
            tasks.update(window(id, false), 1.6, now);
        }
        assert_eq!(tasks.span(&tasks.all[0]).0, 760.0 - 288.0);
        let oldest = tasks.span(&tasks.all[4]).0;
        tasks.scroll.jump(tasks.scroll.max);
        assert!(oldest < 72.0 && tasks.span(&tasks.all[4]).0 == 72.0);
    }

    #[test]
    fn a_card_closes_by_a_flick_and_returns_if_the_window_stays() {
        let (mut tasks, now) = tasks();
        tasks.update(window(1, false), 1.6, now);
        tasks.drag(1, -20.0);
        assert!(!tasks.drop_card(1, -100.0, now));
        tasks.drag(1, -20.0);
        assert!(tasks.drop_card(1, -900.0, now));
        let mut time = now;
        while tasks.next_wake().is_some() {
            time += Duration::from_millis(11);
            tasks.step(0.011, time);
        }
        assert!(time.duration_since(now) >= CLOSE_LIMIT);
        for _ in 0..200 {
            tasks.step(0.011, time);
        }
        assert_eq!(tasks.all[0].lift.pos, 0.0);
    }
}
