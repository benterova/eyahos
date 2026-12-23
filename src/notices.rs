// SPDX-License-Identifier: GPL-3.0-only

//! Unread notifications on the start view: one row for each application, the latest first. A row follows the finger
//! sideways and is dismissed that way.

use crate::anim::Spring;
use crate::apps::App;
use crate::services::Notice;
use std::sync::Arc;
use std::time::Instant;

pub const ROW: f32 = 68.0;
/// A faster flick than this dismisses, whatever the distance.
const FLICK: f32 = 500.0;

pub struct Group {
    /// The id of the application, or its name if it is not in the list.
    pub key: String,
    pub app: Option<Arc<App>>,
    /// Oldest first.
    ids: Vec<u32>,
    pub title: String,
    pub detail: String,
    pub at: Instant,
    /// How far the finger moved it sideways.
    pub offset: Spring,
    /// Its place in the list.
    pub place: Spring,
    /// 0 when it is new, then 1.
    pub shown: Spring,
    leaving: bool,
}

impl Group {
    pub fn count(&self) -> usize {
        self.ids.len()
    }

    /// Fades on its way to the side.
    pub fn opacity(&self, width: f32) -> f32 {
        let way = 1.0 - (self.offset.pos.abs() / width.max(1.0)).min(1.0);
        way * self.shown.pos.clamp(0.0, 1.0)
    }
}

pub struct Notices {
    pub all: Vec<Group>,
    /// How many rows there is room for.
    pub limit: usize,
    /// The number of rows that other things make room for.
    pub rows: Spring,
}

impl Notices {
    pub fn new() -> Self {
        Self {
            all: Vec::new(),
            limit: 0,
            rows: Spring::new(0.0, 18.0, 1.0),
        }
    }

    /// Takes over the list of the notification service, which has the oldest first.
    pub fn update(&mut self, notices: &[Notice], apps: &[Arc<App>]) {
        let mut old = std::mem::take(&mut self.all);
        for notice in notices.iter().rev() {
            let app = apps
                .iter()
                .find(|app| notice.names.iter().any(|name| app.is_called(name)));
            let key = app.map_or_else(|| notice.names.concat(), |app| app.id.clone());
            if let Some(group) = self.all.iter_mut().find(|group| group.key == key) {
                group.ids.insert(0, notice.id);
                continue;
            }
            let name = notice.names.iter().rev().find(|name| !name.is_empty());
            let name = app.map(|app| &app.name).or(name);
            let texts = [&notice.summary, &notice.body];
            let mut texts = texts.into_iter().chain(name).filter(|t| !t.is_empty());
            // What arrives while the row leaves is new and stays.
            let known = old.iter().position(|group| group.key == key);
            let known = known
                .map(|i| old.remove(i))
                .filter(|group| !group.leaving || group.ids.contains(&notice.id));
            let leaving = known.as_ref().is_some_and(|group| group.leaving);
            let (offset, place, shown) = known.map_or_else(
                || {
                    let mut shown = Spring::new(0.0, 16.0, 1.0);
                    shown.target = 1.0;
                    let place = Spring::new(self.all.len() as f32, 20.0, 1.0);
                    (Spring::new(0.0, 22.0, 0.9), place, shown)
                },
                |group| (group.offset, group.place, group.shown),
            );
            self.all.push(Group {
                key,
                app: app.cloned(),
                ids: vec![notice.id],
                title: texts.next().cloned().unwrap_or_default(),
                detail: texts.next().cloned().unwrap_or_default(),
                at: notice.at,
                offset,
                place,
                shown,
                leaving,
            });
        }
        // What was dismissed here may still be on its way out.
        for group in old {
            if group.leaving && !group.offset.resting() {
                let at = (group.place.target.max(0.0) as usize).min(self.all.len());
                self.all.insert(at, group);
            }
        }
    }

    pub fn get(&self, key: &str) -> Option<&Group> {
        self.all.iter().find(|group| group.key == key)
    }

    /// The rows on the screen.
    pub fn visible(&self) -> impl Iterator<Item = &Group> {
        let limit = self.limit as f32;
        self.all
            .iter()
            .filter(move |group| group.place.target < limit)
    }

    /// The number of applications whose notifications do not fit.
    pub fn more(&self) -> usize {
        let staying = self.all.iter().filter(|group| !group.leaving).count();
        staying.saturating_sub(self.limit)
    }

    pub fn drag(&mut self, key: &str, by: f32) {
        if let Some(group) = self.all.iter_mut().find(|group| group.key == key) {
            group.offset.hold(by);
        }
    }

    /// The finger lets go. Returns the notifications to dismiss, if it went far or fast enough.
    pub fn drop(&mut self, key: &str, speed: f32, width: f32) -> Vec<u32> {
        let Some(group) = self.all.iter_mut().find(|group| group.key == key) else {
            return Vec::new();
        };
        let way = group.offset.pos;
        let back = speed * way < 0.0 && speed.abs() > FLICK;
        group.offset.vel = speed;
        if way == 0.0 || back || (way.abs() < width / 3.0 && speed.abs() < FLICK) {
            group.offset.target = 0.0;
            return Vec::new();
        }
        self.dismiss(key, width.copysign(way))
    }

    /// Lets a row leave to the side. Returns its notifications.
    pub fn dismiss(&mut self, key: &str, to: f32) -> Vec<u32> {
        let Some(group) = self.all.iter_mut().find(|group| group.key == key) else {
            return Vec::new();
        };
        group.leaving = true;
        group.offset.target = to;
        group.ids.clone()
    }

    pub fn step(&mut self, dt: f32, held: Option<&str>) -> bool {
        let mut place = 0.0;
        let mut moving = false;
        for group in &mut self.all {
            // The others close up at once.
            group.place.target = place;
            if !group.leaving {
                place += 1.0;
            }
            if held != Some(group.key.as_str()) {
                group.offset.step(dt, 0.5);
                moving |= !group.offset.resting();
            }
            group.place.step(dt, 0.004);
            group.shown.step(dt, 0.004);
            moving |= !group.place.resting() || !group.shown.resting();
        }
        self.all
            .retain(|group| !group.leaving || !group.offset.resting());
        self.rows.target = place.min(self.limit as f32);
        self.rows.step(dt, 0.004);
        moving || !self.rows.resting()
    }
}

/// The text of a notification in one line. It may have some markup.
pub fn plain(text: &str) -> String {
    let mut plain = String::with_capacity(text.len().min(256));
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if plain.len() > 240 {
            break;
        }
        let tag = rest.strip_prefix('<').filter(|tag| {
            tag.starts_with(|c: char| c == '/' || c.is_ascii_alphabetic()) && tag.contains('>')
        });
        if let Some(tag) = tag {
            rest = &tag[tag.find('>').map_or(0, |end| end + 1)..];
            continue;
        }
        let entities = [
            ("&lt;", '<'),
            ("&gt;", '>'),
            ("&quot;", '"'),
            ("&apos;", '\''),
            ("&#39;", '\''),
            ("&amp;", '&'),
        ];
        let entity = entities.iter().find(|(name, _)| rest.starts_with(name));
        let (length, c) = entity.map_or((c.len_utf8(), c), |(name, c)| (name.len(), *c));
        rest = &rest[length..];
        if !c.is_whitespace() {
            plain.push(c);
        } else if !plain.is_empty() && !plain.ends_with(' ') {
            plain.push(' ');
        }
    }
    plain.truncate(plain.trim_end().len());
    plain
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::tests::installed;

    fn notice(id: u32, app: &str, summary: &str) -> Notice {
        Notice {
            id,
            names: [String::new(), app.into()],
            summary: summary.into(),
            body: String::new(),
            at: Instant::now(),
        }
    }

    fn settle(notices: &mut Notices) {
        for _ in 0..300 {
            notices.step(0.02, None);
        }
    }

    #[test]
    fn one_row_for_each_application() {
        let apps = [Arc::new(installed("mail", "mail", None))];
        let mut notices = Notices::new();
        notices.limit = 1;
        let list = [
            notice(1, "Mail", "a"),
            notice(2, "chat", "b"),
            notice(3, "Mail", "c"),
        ];
        notices.update(&list, &apps);
        settle(&mut notices);
        assert_eq!(notices.all.len(), 2);
        let first = &notices.all[0];
        assert_eq!((first.key.as_str(), first.title.as_str()), ("mail", "c"));
        assert_eq!(first.ids, [1, 3]);
        // Without a text the name of the application is there.
        assert_eq!(first.detail, apps[0].name);
        assert_eq!((notices.visible().count(), notices.more()), (1, 1));
        assert_eq!(notices.rows.pos, 1.0);
    }

    #[test]
    fn a_row_follows_the_finger_and_leaves() {
        let mut notices = Notices::new();
        notices.limit = 3;
        let list = [notice(1, "a", "a"), notice(2, "b", "b")];
        notices.update(&list, &[]);
        settle(&mut notices);
        notices.drag("b", 60.0);
        notices.step(0.02, Some("b"));
        assert_eq!(notices.get("b").unwrap().offset.pos, 60.0);
        // Not far enough: back again.
        assert!(notices.drop("b", 0.0, 420.0).is_empty());
        settle(&mut notices);
        assert_eq!(notices.get("b").unwrap().offset.pos, 0.0);
        // Far, but thrown back.
        notices.drag("b", 200.0);
        assert!(notices.drop("b", -900.0, 420.0).is_empty());
        settle(&mut notices);
        // A flick. The service confirms it before the row is gone.
        notices.drag("b", -40.0);
        assert_eq!(notices.drop("b", -900.0, 420.0), [2]);
        notices.update(&list[..1], &[]);
        notices.step(0.02, None);
        assert_eq!(notices.all.len(), 2);
        assert_eq!(notices.get("a").unwrap().place.target, 0.0);
        settle(&mut notices);
        assert_eq!(notices.all.len(), 1);
        assert_eq!(notices.rows.pos, 1.0);
    }

    #[test]
    fn something_new_stays_when_the_old_leaves() {
        let mut notices = Notices::new();
        notices.limit = 3;
        notices.update(&[notice(1, "a", "old")], &[]);
        settle(&mut notices);
        assert_eq!(notices.dismiss("a", 420.0), [1]);
        notices.update(&[notice(1, "a", "old"), notice(2, "a", "new")], &[]);
        settle(&mut notices);
        assert_eq!(notices.get("a").unwrap().title, "new");
        assert_eq!(notices.get("a").unwrap().offset.pos, 0.0);
    }

    #[test]
    fn markup_and_line_breaks_go() {
        assert_eq!(plain("<b>Hi</b>  there,\n<i>you</i> "), "Hi there, you");
        assert_eq!(plain("1 < 2 &amp; 3 &gt; 2"), "1 < 2 & 3 > 2");
        assert_eq!(plain("&amp;lt; <3 é"), "&lt; <3 é");
        assert!(plain(&"é".repeat(5000)).len() < 260);
    }
}
