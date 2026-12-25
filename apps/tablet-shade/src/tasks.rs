// SPDX-License-Identifier: GPL-3.0-only

//! The open windows in the order of their use, as the home screen keeps them.

use crate::apps::App;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Sliding along the gesture bar activates every window that passes by. Only one that stays was used.
const USED_AFTER: Duration = Duration::from_millis(1000);

/// A window, as the compositor describes it.
#[derive(Debug, Clone, Default)]
pub struct Window {
    pub id: u32,
    pub app_id: String,
    pub title: String,
    pub active: bool,
}

#[derive(Debug, Clone)]
pub struct Task {
    pub id: u32,
    pub app_id: String,
    pub title: String,
    pub app: Option<Arc<App>>,
}

#[derive(Debug, Clone)]
pub struct Tasks {
    /// The one used last is first.
    pub all: Vec<Task>,
    active: Option<u32>,
    changed: Instant,
    /// No window became active or stopped being so yet.
    settled: bool,
}

impl Tasks {
    pub fn new() -> Self {
        Self {
            all: Vec::new(),
            active: None,
            changed: Instant::now(),
            settled: true,
        }
    }

    pub const fn active(&self) -> Option<u32> {
        self.active
    }

    /// A window opened or changed.
    pub fn update(&mut self, window: Window, now: Instant) {
        let id = window.id;
        if let Some(task) = self.all.iter_mut().find(|task| task.id == id) {
            task.app_id = window.app_id;
            task.title = window.title;
        } else {
            self.all.push(Task {
                id,
                app_id: window.app_id,
                title: window.title,
                app: None,
            });
        }
        if window.active == (self.active == Some(id)) {
            return;
        }
        if window.active {
            // The compositor may name the new window before it says that the old one is not active any more.
            if let Some(old) = self.active {
                self.left(old, now);
            }
            self.active = Some(id);
        } else {
            self.active = None;
            self.left(id, now);
        }
        self.changed = now;
        self.settled = false;
    }

    pub fn closed(&mut self, id: u32, now: Instant) {
        self.all.retain(|task| task.id != id);
        if self.active == Some(id) {
            self.active = None;
            self.changed = now;
        }
    }

    fn left(&mut self, id: u32, now: Instant) {
        if self.settled || now.duration_since(self.changed) >= USED_AFTER {
            self.bring_to_front(id);
        }
    }

    fn bring_to_front(&mut self, id: u32) {
        if let Some(at) = self.all.iter().position(|task| task.id == id) {
            self.all[..=at].rotate_right(1);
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

    /// The list to look for a player in: the window in front counts as the one used last.
    pub fn named(mut self, apps: &[Arc<App>]) -> Self {
        if let Some(active) = self.active {
            self.bring_to_front(active);
        }
        self.name_all(apps);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_used_last_is_first() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut tasks = Tasks::new();
        let window = |id, active| Window {
            id,
            active,
            ..Window::default()
        };
        let order = |tasks: &Tasks| tasks.all.iter().map(|task| task.id).collect::<Vec<_>>();
        for id in 1..=3 {
            tasks.update(window(id, false), at(0));
        }
        tasks.update(window(2, true), at(0));
        assert_eq!(tasks.active(), Some(2));
        tasks.update(window(2, false), at(3000));
        // Passed by on the way to the third.
        tasks.update(window(1, true), at(3000));
        tasks.update(window(1, false), at(3200));
        tasks.update(window(3, true), at(3200));
        assert_eq!(order(&tasks), [2, 1, 3]);
        assert_eq!(order(&tasks.clone().named(&[])), [3, 2, 1]);
        // The new one is active before the old one is told.
        tasks.update(window(1, true), at(6000));
        tasks.update(window(3, false), at(6000));
        assert_eq!((order(&tasks), tasks.active()), (vec![3, 2, 1], Some(1)));
        tasks.closed(1, at(7000));
        assert_eq!((order(&tasks), tasks.active()), (vec![3, 2], None));
    }
}
