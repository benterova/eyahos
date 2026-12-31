//! When a hidden application gives memory back.
//!
//! Three rules on top of "hidden for so many seconds":
//! - Going through the overview shows every window for a second or two. That is no use of the application, so its clock goes on
//!   and memory that was compressed before is not compressed once more.
//! - An application that was wanted again soon after it had given memory back waits longer the next time: reading 100 MB back takes
//!   between 0.4 and 1.2 s of processor time, just when somebody looks at it. When memory is really short nobody gets extra time.
//! - What an application takes back while it stays hidden is compressed again after a while.
use crate::Class;
use std::time::{Duration, Instant};

/// In view for no longer than this, without being in front: only passed by.
const GLIMPSE: Duration = Duration::from_secs(20);
/// Back in front this soon after it gave memory back: that was too early.
const SOON: Duration = Duration::from_secs(300);
/// Again after this time, if it is still hidden.
const AGAIN: Duration = Duration::from_secs(600);
/// The longest wait, as a multiple of the shortest.
const PATIENCE: u32 = 8;

pub struct Clock {
    /// Hidden since.
    since: Option<Instant>,
    /// In view since, after it was hidden.
    glimpse: Option<Instant>,
    /// Gave memory back.
    done: Option<Instant>,
    patience: u32,
}

impl Default for Clock {
    fn default() -> Self {
        Clock { since: None, glimpse: None, done: None, patience: 1 }
    }
}

impl Clock {
    /// The application changed to this class.
    pub fn change(&mut self, class: Class, now: Instant) {
        match class {
            Class::Hidden => {
                let passed_by = self.glimpse.take().is_some_and(|g| now.saturating_duration_since(g) <= GLIMPSE);
                if self.since.is_none() || !passed_by {
                    (self.since, self.done) = (Some(now), None)
                }
            }
            Class::Perceptible => self.glimpse = self.since.map(|_| now),
            Class::Call | Class::Top => {
                if let Some(d) = self.done {
                    let soon = now.saturating_duration_since(d) < SOON;
                    self.patience = if soon { (self.patience * 2).min(PATIENCE) } else { 1 }
                }
                (self.since, self.glimpse, self.done) = (None, None, None)
            }
        }
    }

    /// When it should give memory back. `after` is the shortest wait. `urgent`: memory is really short.
    pub fn due(&self, after: Duration, urgent: bool) -> Option<Instant> {
        if self.glimpse.is_some() {
            return None;
        }
        let wait = after * if urgent { 1 } else { self.patience };
        Some(self.done.map_or(self.since? + wait, |d| d + AGAIN.max(wait)))
    }

    /// It never gave memory back since it was hidden. Only then is a timer worth it.
    pub fn first(&self) -> bool {
        self.done.is_none()
    }

    pub fn done(&mut self, now: Instant) {
        self.done = Some(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Class::*;
    const MIN: Duration = Duration::from_secs(60);
    const S: Duration = Duration::from_secs(1);

    #[test]
    fn the_overview_does_not_restart_the_clock() {
        let (mut c, t) = (Clock::default(), Instant::now());
        assert_eq!(c.due(MIN, false), None);
        c.change(Hidden, t);
        assert_eq!(c.due(MIN, false), Some(t + MIN));
        c.change(Perceptible, t + 30 * S);
        assert_eq!(c.due(MIN, false), None, "not while somebody can see it");
        c.change(Hidden, t + 32 * S);
        assert_eq!(c.due(MIN, false), Some(t + MIN));
        c.done(t + MIN);
        // Ten more visits: it is not asked again before its time.
        for i in 0..10 {
            c.change(Perceptible, t + MIN + i * 30 * S);
            c.change(Hidden, t + MIN + (i * 30 + 2) * S);
        }
        assert_eq!((c.due(MIN, false), c.first()), (Some(t + MIN + AGAIN), false));
    }

    #[test]
    fn a_long_look_counts_as_use() {
        let (mut c, t) = (Clock::default(), Instant::now());
        c.change(Hidden, t);
        c.done(t + MIN);
        c.change(Perceptible, t + 2 * MIN);
        c.change(Hidden, t + 5 * MIN);
        assert_eq!((c.due(MIN, false), c.first()), (Some(t + 6 * MIN), true));
    }

    #[test]
    fn wanted_back_soon_waits_longer() {
        let (mut c, mut t) = (Clock::default(), Instant::now());
        for wait in [1, 2, 4, 8, 8] {
            c.change(Hidden, t);
            assert_eq!(c.due(MIN, false), Some(t + wait * MIN));
            assert_eq!(c.due(MIN, true), Some(t + MIN), "memory is short: no extra time");
            c.done(t + wait * MIN);
            t += wait * MIN + 30 * S;
            c.change(Top, t);
        }
        // Back before anything was compressed: nothing learned.
        c.change(Hidden, t);
        c.change(Top, t + 5 * S);
        c.change(Hidden, t);
        assert_eq!(c.due(MIN, false), Some(t + 8 * MIN));
        // Not wanted for a long time: from the start.
        c.done(t + 8 * MIN);
        c.change(Top, t + 60 * MIN);
        c.change(Hidden, t + 61 * MIN);
        assert_eq!(c.due(MIN, false), Some(t + 62 * MIN));
    }

    /// The owner's evening of 23 December 2026, 22:28:45 to 22:33:42, as seen on the tablet.
    /// (seconds, class) of Claude and of Brave, which was never opened.
    #[test]
    fn a_real_evening() {
        let claude = [(0, Hidden), (23, Top), (31, Hidden), (114, Perceptible), (115, Hidden), (117, Perceptible), (119, Hidden), (120, Perceptible), (122, Top),
            (171, Perceptible), (172, Hidden), (267, Perceptible), (269, Top), (295, Perceptible), (297, Hidden)];
        let brave = [(0, Hidden), (114, Perceptible), (115, Hidden), (117, Perceptible), (119, Hidden), (120, Perceptible), (122, Hidden),
            (171, Perceptible), (172, Hidden), (267, Perceptible), (269, Hidden), (295, Perceptible), (297, Hidden)];
        let count = |events: &[(u64, Class)]| {
            let (mut c, t, mut n) = (Clock::default(), Instant::now(), 0);
            for s in 0..400 {
                let now = t + s as u32 * S;
                events.iter().filter(|e| e.0 == s).for_each(|e| c.change(e.1, now));
                if c.due(MIN, false).is_some_and(|d| d <= now) {
                    c.done(now);
                    n += 1
                }
            }
            n
        };
        // The rule before: once for every minute without a change.
        let before = |events: &[(u64, Class)]| {
            let end = |i: usize| events.get(i + 1).map_or(400, |e| e.0);
            events.iter().enumerate().filter(|(i, e)| e.1 == Hidden && end(*i) - e.0 > 60).count()
        };
        assert_eq!((before(&claude), before(&brave)), (3, 3));
        assert_eq!((count(&claude), count(&brave)), (1, 1));
    }
}
