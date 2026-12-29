// SPDX-License-Identifier: GPL-3.0-only

//! What the two surfaces look like.

use crate::anim::Spring;
use crate::apps::App;
use crate::canvas::{Color, Scene};
use crate::fl;
use crate::icons::{Source, Symbol};
use crate::notices::{self, Group};
use crate::paint::{Align, Painter, Resources, style};
use crate::scrub::{BULGE, Strip};
use crate::services::{Liked, Media, MediaCommand};
use crate::tasks::{LABEL, RADIUS};
use crate::ui::{
    CELL, CardKind, Focus, GRID_TOP, Host, Layout, MenuAction, RAISED, RECENTS, RECENTS_HEIGHT,
    ROW, ROW_SWIPE, STRIP_ZONE, State, Target,
};

/// The highlight of a row is this much wider on both sides.
const ROW_PAD: f32 = 12.0;
const MENU_WIDTH: f32 = 264.0;
const MENU_ROW: f32 = 48.0;

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl State {
    fn hovered(&self, host: Host, target: &Target) -> bool {
        self.press.is_none()
            && self
                .hover
                .as_ref()
                .is_some_and(|(at, hover)| *at == host && hover == target)
    }

    /// Strength of the highlight behind something that can be pressed.
    pub fn glow(&self, host: Host, target: &Target) -> f32 {
        let hovered = if self.hovered(host, target) { 0.07 } else { 0.0 };
        (0.16 * self.pressed(host, target)).max(hovered)
    }

    /// How far a row is pulled aside.
    fn pull(&self, target: &Target) -> f32 {
        self.pulled
            .as_ref()
            .filter(|(pulled, _)| pulled == target)
            .map_or(0.0, |(_, pull)| pull.pos)
    }
}

pub fn home(state: &mut State, res: &mut Resources) -> Scene {
    let layout = state.layout();
    let mut painter = Painter::new(res, state.size, state.inset, state.below);
    let p = &mut painter;
    if layout.portrait {
        // Darker towards the clock and towards the rows.
        p.scrim(
            false,
            |t| 0.36 + 0.22 * smooth(1.0 - t * 3.0) + 0.20 * smooth(t * 2.2 - 0.6),
            false,
        );
    } else {
        p.scrim(
            true,
            |t| 0.16 + 0.34 * smooth(1.0 - t * 1.9) + 0.44 * smooth((t - 0.44) * 2.6),
            layout.left,
        );
    }

    let menu_open = state
        .menu
        .as_ref()
        .filter(|menu| menu.host == Host::Home)
        .map_or(0.0, |menu| menu.open.pos.clamp(0.0, 1.0));
    let list = state.list.pos.clamp(0.0, 1.0);
    // In portrait the list needs the place of the clock.
    let clock = if layout.portrait {
        (1.0 - 2.0 * list).max(0.0)
    } else {
        1.0
    };
    if state.task_area().is_some() {
        tasks_row(state, p, &layout, 1.0 - 0.55 * menu_open);
    }
    if clock > 0.0 {
        clock_column(state, p, &layout, clock * (1.0 - 0.55 * menu_open));
    }
    if list < 0.5 {
        favorites(state, p, &layout, 1.0 - 2.0 * list, menu_open);
    } else {
        listed(state, p, &layout, 2.0 * list - 1.0, menu_open);
    }
    recents_button(state, p, (1.0 - 2.0 * list) * (1.0 - 0.6 * menu_open));
    if !state.editing {
        p.alpha = 1.0 - 0.6 * menu_open;
        alphabet(
            state,
            p,
            Host::Home,
            state.layout().strip,
            &layout,
            state.size.0,
        );
        p.alpha = 1.0;
    }
    menu(state, p, Host::Home, state.size);
    let Painter { scene, hits, .. } = painter;
    state.hits[Host::Home as usize] = hits;
    scene
}

// Clock

/// The lines below the digits.
const LINES: f32 = 82.0;
/// Two lines of digits and the gaps below them, relative to the height of one.
pub const DIGITS: f32 = 2.3;
const CLOCK_TOP: f32 = 60.0;

/// The height of the digits when nothing else needs the room.
pub fn clock_digits(state: &State) -> f32 {
    let height = state.size.1;
    if state.layout().portrait {
        (height * 0.125).clamp(60.0, 168.0)
    } else {
        (height * 0.232).clamp(56.0, 190.0)
    }
}

/// The height of the clock with everything that belongs to it.
pub fn clock_size(state: &State) -> f32 {
    clock_digits(state) * DIGITS + LINES
}

/// Where the clock ends in portrait.
pub fn clock_end(state: &State) -> f32 {
    CLOCK_TOP + clock_size(state)
}

/// Top and height of the digits. In landscape the clock is as high as the favourites, or above what else there is.
pub fn clock_place(state: &State) -> (f32, f32) {
    if state.layout().portrait {
        return (CLOCK_TOP, clock_digits(state));
    }
    let rows = state.notices.rows.pos * notices::ROW;
    let end = cards_end(state) - cards_height(state) - rows;
    let digits = clock_digits(state)
        .min((end - 24.0 - LINES) / DIGITS)
        .max(56.0);
    let block = digits * DIGITS + LINES;
    // To the eye it ends with the text of the last line.
    let top = state.size.1 / 2.0 - RAISED - (block - 28.0) / 2.0;
    (top.min(end - block).max(20.0), digits)
}

/// Opens the overview of the compositor. It is only there while there is something to see in it, and on the start view.
fn recents_button(state: &State, p: &mut Painter<'_>, alpha: f32) {
    let alpha = alpha * state.tasks.shown.pos.clamp(0.0, 1.0);
    if alpha <= 0.0 || state.editing {
        return;
    }
    let text = p.res.theme.text;
    let (x, y) = state.recents_place();
    let target = Target::Recents;
    let half = RECENTS / 2.0;
    let zoom = 1.0 - 0.06 * state.pressed(Host::Home, &target);
    let disc = RECENTS * zoom;
    let strength = 0.08 + state.glow(Host::Home, &target);
    p.alpha = alpha;
    p.fill(
        x - disc / 2.0,
        y - disc / 2.0,
        disc,
        disc,
        disc / 2.0,
        text.fade(strength),
    );
    p.symbol(Symbol::Recents, x, y, 24.0, text.fade(0.85));
    p.alpha = 1.0;
    // Not while it leaves.
    if !state.tasks.all.is_empty() {
        let height = RECENTS_HEIGHT;
        p.hit(x - half, y - height / 2.0, RECENTS, height, target);
    }
}

fn clock_column(state: &State, p: &mut Painter<'_>, layout: &Layout, alpha: f32) {
    let theme = p.res.theme.clone();
    let (x, width) = layout.column;
    p.alpha = alpha;

    let now = jiff::ZonedDateTime::now();
    let hour = if state.clock_24h {
        format!("{:02}", now.hour())
    } else {
        format!("{:02}", (now.hour() + 11) % 12 + 1)
    };
    let minute = format!("{:02}", now.minute());

    // Two lines of large digits. Their left edges are aligned by what is visible of them.
    // Below them are the date and the battery.
    let (top, digits) = clock_place(state);
    let gap = digits * 0.15;
    if layout.portrait {
        let end = x + digits_width(p, digits);
        media_beside(state, p, end, x + width, top, digits);
    }
    // Without the corner below the alphabet, the button for the overview is at the end of the lines.
    let (button, _) = state.recents_place();
    let width = if layout.portrait && (x..x + width).contains(&button) {
        button - RECENTS / 2.0 - 16.0 - x
    } else {
        width
    };
    let mut y = top;
    for (text, weight, color) in [(&hour, 700, theme.text), (&minute, 300, theme.text)] {
        let size = p.size_for_height(digits, weight);
        let bearing = p.bearing(text, size, weight);
        p.text(
            text,
            x - bearing,
            y + digits / 2.0,
            style(size, weight, color),
            Align::Left,
            None,
        );
        y += digits + gap;
    }

    y += 14.0;
    let weekday = i32::from(now.weekday().to_monday_one_offset());
    let date = fl!(
        "date",
        weekday = fl!("weekday", number = weekday),
        day = i32::from(now.day()).to_string(),
        month = fl!("month", number = i32::from(now.month()))
    );
    p.text(
        &date,
        x,
        y,
        style(24.0, 600, theme.text),
        Align::Left,
        Some(width),
    );
    y += 34.0;

    let small = style(17.0, 400, theme.text.fade(0.78));
    let mut left = x;
    if let Some(battery) = state.battery {
        let low = battery.percent <= 15 && !battery.charging;
        let color = if low { theme.accent } else { small.color };
        // The shell of the battery, filled as far as it is charged.
        if battery.charging {
            p.symbol(Symbol::Charging, left + 13.0, y, 26.0, color);
        } else {
            p.symbol(Symbol::Battery, left + 13.0, y, 26.0, color);
            let level = 13.0 * f32::from(battery.percent) / 100.0;
            p.fill(left + 5.2, y - 2.9, level.max(2.0), 5.8, 1.6, color);
        }
        left += 34.0;
        let text = if battery.charging {
            fl!("battery-charging", percent = i32::from(battery.percent))
        } else {
            fl!("battery", percent = i32::from(battery.percent))
        };
        left += p.text(&text, left, y, style(17.0, 400, color), Align::Left, None) + 24.0;
    }
    let more = state.notices.more();
    if state.config.show_notifications && more > 0 {
        let target = Target::Notifications;
        let text = fl!("more-notices", count = more);
        let glow = state.glow(Host::Home, &target);
        let room = (x + width - left - 30.0).max(40.0);
        let text_width = p.text(&text, left + 26.0, y, small, Align::Left, Some(room));
        p.symbol(Symbol::Bell, left + 9.0, y, 20.0, theme.accent);
        p.fill(
            left - 12.0,
            y - 22.0,
            text_width + 50.0,
            44.0,
            14.0,
            theme.text.fade(glow),
        );
        p.hit(left - 12.0, y - 24.0, text_width + 50.0, 48.0, target);
    }
    y += 34.0;

    cards(state, p, layout, y);
    p.alpha = 1.0;
}

/// The width of two digits of the clock, whatever the time is.
fn digits_width(p: &mut Painter<'_>, digits: f32) -> f32 {
    let mut widest = 0.0_f32;
    for weight in [700, 300] {
        let size = p.size_for_height(digits, weight) * p.res.scale;
        for digit in ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"] {
            widest = widest.max(p.res.fonts.run(digit, size, weight, None).width / p.res.scale);
        }
    }
    2.0 * widest
}

/// Height of all cards about files, applications and media. In portrait media is beside the clock.
pub fn cards_height(state: &State) -> f32 {
    let cards = state.cards.len() as f32 * 68.0;
    if state.layout().portrait {
        return cards;
    }
    cards + 92.0 * state.media_shown.pos.clamp(0.0, 1.0)
}

/// Where the cards end in landscape: at the bottom, or above the open windows.
pub fn cards_end(state: &State) -> f32 {
    let end = state.size.1 - 52.0;
    let area = &state.tasks.area;
    let above = area.top - LABEL - 14.0;
    if state.task_area().is_none() {
        return end;
    }
    end + (above - end) * state.tasks.shown.pos.clamp(0.0, 1.0)
}

/// The open windows. A tap returns to one, pulling one up closes it.
fn tasks_row(state: &State, p: &mut Painter<'_>, layout: &Layout, alpha: f32) {
    let theme = p.res.theme.clone();
    let area = state.tasks.area;
    let place = [
        area.left,
        -200.0,
        state.size.0 - area.left,
        state.size.1 + 400.0,
    ];
    let place = if layout.left {
        place
    } else {
        [0.0, place[1], area.right + 24.0, place[3]]
    };
    p.clipped(place, |p| {
        for task in &state.tasks.all {
            let (x, width) = state.tasks.span(task);
            if x > state.size.0 || x + width < 0.0 {
                continue;
            }
            // Cards fade where the favourites begin.
            let over = if layout.left {
                area.left - x
            } else {
                x + width - area.right
            };
            let fade = 1.0 - (over / (width * 0.7)).clamp(0.0, 1.0);
            p.alpha = alpha * fade * state.tasks.opacity(task);
            if p.alpha <= 0.0 {
                continue;
            }
            p.shift.1 = task.lift.pos;
            let target = Target::Task(task.id);
            let pressed = state.pressed(Host::Home, &target);
            let zoom = 1.0 - 0.03 * pressed;
            if let Some(picture) = &task.picture {
                p.card(picture, x, area.top, zoom);
            } else {
                p.fill(
                    x,
                    area.top,
                    width,
                    area.height,
                    RADIUS,
                    theme.shade.fade(0.7),
                );
                p.fill(
                    x,
                    area.top,
                    width,
                    area.height,
                    RADIUS,
                    theme.text.fade(0.10),
                );
                if let Some(app) = &task.app {
                    let middle = area.top + area.height / 2.0;
                    p.app_icon(app, x + width / 2.0, middle, 56.0, zoom);
                }
            }
            let glow = state.glow(Host::Home, &target);
            p.fill(
                x,
                area.top,
                width,
                area.height,
                RADIUS,
                theme.text.fade(glow * 0.5),
            );

            // Icon and name are centred above the card.
            let line = area.top - LABEL / 2.0 - 2.0;
            let room = width - 44.0;
            let run = p.res.fonts.run(
                task.name(),
                15.0 * p.res.scale,
                500,
                Some(room * p.res.scale),
            );
            let wide = run.width / p.res.scale;
            let icon = if task.app.is_some() { 28.0 } else { 0.0 };
            let left = x + (width - wide - icon) / 2.0;
            if let Some(app) = &task.app {
                p.app_icon(app, left + 10.0, line, 20.0, 1.0);
            }
            let name = style(15.0, 500, theme.text);
            p.text(
                task.name(),
                left + icon,
                line,
                name,
                Align::Left,
                Some(room),
            );
            p.hit(x, area.top - LABEL, width, area.height + LABEL, target);
        }
    });
    p.shift.1 = 0.0;
    p.alpha = 1.0;
}

/// What is relevant now: files, new applications and, in landscape, media, from the bottom up.
fn cards(state: &State, p: &mut Painter<'_>, layout: &Layout, top: f32) {
    let theme = p.res.theme.clone();
    let (x, width) = layout.column;
    let shown = state.media_shown.pos.clamp(0.0, 1.0);
    let media = state
        .shown_media()
        .filter(|_| shown > 0.0 && !layout.portrait);
    let needed = cards_height(state) + state.notices.rows.pos * notices::ROW;
    let mut y = if layout.portrait {
        let free = state.favorites_place().0 - top - needed;
        if free < -4.0 {
            return;
        }
        top + (free / 2.0).clamp(0.0, 36.0)
    } else {
        (cards_end(state) - needed).max(top)
    };
    let bottom = if layout.portrait {
        state.favorites_place().0
    } else {
        cards_end(state) + 8.0
    };

    for group in state.notices.visible() {
        let top = y + group.place.pos * notices::ROW;
        notice(state, group, p, x, top, width);
    }
    y += state.notices.rows.pos * notices::ROW;

    for (i, card) in state.cards.iter().enumerate() {
        if y + 60.0 > bottom {
            return;
        }
        let middle = y + 32.0;
        let (title, detail, symbol) = match &card.kind {
            CardKind::NewApp(id) => {
                let Some(app) = state.app(id) else { continue };
                p.app_icon(app, x + 24.0, middle, 44.0, 1.0);
                (app.name.clone(), fl!("new-app"), None)
            }
            CardKind::Download(path) => {
                (file_name(path), fl!("downloaded"), Some(Symbol::Download))
            }
            CardKind::Storage(path) => (file_name(path), fl!("storage"), Some(Symbol::Storage)),
        };
        if let Some(symbol) = symbol {
            p.fill(
                x + 2.0,
                middle - 22.0,
                44.0,
                44.0,
                13.0,
                theme.text.fade(0.14),
            );
            p.symbol(symbol, x + 24.0, middle, 24.0, theme.text);
        }
        let glow = state.glow(Host::Home, &Target::Card(i));
        p.fill(
            x - ROW_PAD,
            y,
            width + 2.0 * ROW_PAD,
            64.0,
            18.0,
            theme.text.fade(glow),
        );
        p.hit(x - ROW_PAD, y, width + 2.0 * ROW_PAD, 64.0, Target::Card(i));

        let mut right = x + width;
        p.symbol(
            Symbol::Close,
            right - 20.0,
            middle,
            20.0,
            theme.text.fade(0.65),
        );
        p.hit(
            right - 44.0,
            middle - 28.0,
            52.0,
            56.0,
            Target::CloseCard(i),
        );
        right -= 52.0;
        if matches!(card.kind, CardKind::NewApp(_)) {
            let target = Target::CardButton(i);
            let label = fl!("add");
            let label_style = style(16.0, 600, theme.on_accent);
            let label_width =
                p.res.fonts.run(&label, 16.0 * p.res.scale, 600, None).width / p.res.scale;
            let button = label_width + 32.0;
            let pressed = state.pressed(Host::Home, &target);
            let color = theme.accent.mix(theme.text, 0.25 * pressed);
            p.fill(right - button, middle - 20.0, button, 40.0, 20.0, color);
            p.text(
                &label,
                right - button / 2.0,
                middle,
                label_style,
                Align::Center,
                None,
            );
            p.hit(right - button, middle - 28.0, button, 56.0, target);
            right -= button + 12.0;
        }
        let room = Some(right - x - 66.0);
        p.text(
            &title,
            x + 64.0,
            middle - 11.0,
            style(19.0, 600, theme.text),
            Align::Left,
            room,
        );
        p.text(
            &detail,
            x + 64.0,
            middle + 13.0,
            style(15.0, 400, theme.text.fade(0.75)),
            Align::Left,
            room,
        );
        y += 68.0;
    }

    if let Some(media) = media
        && y + 80.0 <= bottom
    {
        // It fades in while the others make room for it.
        let (alpha, shift) = (p.alpha, p.shift.1);
        p.alpha *= smooth(shown * 1.6 - 0.6);
        p.shift.1 += 14.0 * (1.0 - shown);
        media_card(state, media, p, x, y, width);
        (p.alpha, p.shift.1) = (alpha, shift);
    }
}

/// The latest notification of an application.
fn notice(state: &State, group: &Group, p: &mut Painter<'_>, x: f32, y: f32, width: f32) {
    let theme = p.res.theme.clone();
    let (alpha, shift) = (p.alpha, p.shift.0);
    p.alpha *= group.opacity(width);
    p.shift.0 += group.offset.pos;
    let middle = y + 32.0;
    let target = Target::Notice(group.key.clone());
    let close = Target::CloseNotice(group.key.clone());
    let glow = theme.text.fade(state.glow(Host::Home, &target));
    p.fill(x - ROW_PAD, y, width + 2.0 * ROW_PAD, 64.0, 18.0, glow);
    let place = [x - ROW_PAD, y, width + 2.0 * ROW_PAD, 64.0];
    p.hit(place[0], place[1], place[2], place[3], target.clone());

    if let Some(app) = &group.app {
        p.app_icon(app, x + 24.0, middle, 44.0, 1.0);
    } else {
        let tile = theme.text.fade(0.14);
        p.fill(x + 2.0, middle - 22.0, 44.0, 44.0, 13.0, tile);
        p.symbol(Symbol::Bell, x + 24.0, middle, 24.0, theme.text);
    }

    let mut right = x + width;
    // For a mouse, which has no swipe.
    let hovered = state
        .hover
        .as_ref()
        .is_some_and(|(host, at)| *host == Host::Home && (*at == target || *at == close));
    if hovered {
        let color = theme.text.fade(0.65);
        p.symbol(Symbol::Close, right - 20.0, middle, 20.0, color);
        p.hit(right - 44.0, middle - 28.0, 52.0, 56.0, close);
        right -= 52.0;
    }
    let minutes = state.now.saturating_duration_since(group.at).as_secs() / 60;
    let age = match minutes {
        0 => fl!("now"),
        1..60 => fl!("minutes", count = minutes),
        _ => fl!("hours", count = (minutes / 60)),
    };
    let small = style(14.0, 400, theme.text.fade(0.7));
    let scale = p.res.scale;
    let age_width = p.res.fonts.run(&age, 14.0 * scale, 400, None).width / scale;
    let age_left = right - age_width;
    p.text(&age, age_left, middle - 11.0, small, Align::Left, None);
    let mut detail_end = right;
    if group.count() > 1 {
        let count = group.count().to_string();
        let badge = (count.len() as f32 * 8.0 + 13.0).max(22.0);
        p.fill(right - badge, middle + 3.0, badge, 22.0, 11.0, theme.accent);
        let count_style = style(13.0, 700, theme.on_accent);
        let center = right - badge / 2.0;
        p.text(
            &count,
            center,
            middle + 14.0,
            count_style,
            Align::Center,
            None,
        );
        detail_end -= badge + 12.0;
    }
    let left = x + 64.0;
    p.text(
        &group.title,
        left,
        middle - 11.0,
        style(19.0, 600, theme.text),
        Align::Left,
        Some(right - age_width - 14.0 - left),
    );
    p.text(
        &group.detail,
        left,
        middle + 13.0,
        style(15.0, 400, theme.text.fade(0.75)),
        Align::Left,
        Some(detail_end - left),
    );
    (p.alpha, p.shift.0) = (alpha, shift);
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// The cover with its centre at this place, or a note.
fn cover(media: &Media, p: &mut Painter<'_>, x: f32, y: f32, size: f32) {
    let text = p.res.theme.text;
    let art = media.art.clone().map(Source::Cover);
    if !art.is_some_and(|art| p.picture(&art, x, y, size, 1.0)) {
        let half = size / 2.0;
        let plate = text.fade(0.14);
        p.fill(x - half, y - half, size, size, size * 0.18, plate);
        // As large as 32 in the small cover.
        let note = (size * 0.42).round();
        p.symbol(Symbol::Note, x, y, note, text.fade(0.8));
    }
}

/// What can be pressed, from left to right, with the size of the symbol.
fn media_buttons(media: &Media) -> Vec<(Symbol, MediaCommand, f32)> {
    let play = if media.playing {
        Symbol::Pause
    } else {
        Symbol::Play
    };
    let mut buttons = vec![(play, MediaCommand::PlayPause, 28.0)];
    if media.can_previous {
        buttons.insert(0, (Symbol::Previous, MediaCommand::Previous, 24.0));
    }
    if media.can_next {
        buttons.push((Symbol::Next, MediaCommand::Next, 24.0));
    }
    buttons
}

fn media_button(
    state: &State,
    p: &mut Painter<'_>,
    x: f32,
    y: f32,
    symbol: Symbol,
    command: MediaCommand,
    size: f32,
) {
    let text = p.res.theme.text;
    let base = if command == MediaCommand::PlayPause {
        0.16
    } else {
        0.0
    };
    let target = Target::Media(command);
    let glow = base + state.glow(Host::Home, &target);
    p.fill(x - 26.0, y - 26.0, 52.0, 52.0, 26.0, text.fade(glow));
    p.symbol(symbol, x, y, size, text);
    p.hit(x - 26.0, y - 30.0, 52.0, 60.0, target);
}

/// The heart, if the player knows whether the track is liked. It keeps its distance from the other buttons.
fn heart(state: &State, media: &Media, p: &mut Painter<'_>, x: f32, y: f32) {
    let symbol = match media.liked {
        Some(Liked::Yes) => Symbol::HeartFilled,
        Some(Liked::No) => Symbol::Heart,
        Some(Liked::Unknown) | None => return,
    };
    let text = p.res.theme.text;
    let glow = state.glow(Host::Home, &Target::Like);
    p.fill(x - 26.0, y - 26.0, 52.0, 52.0, 26.0, text.fade(glow));
    p.symbol(symbol, x, y, 26.0, text);
    p.hit(x - 26.0, y - 30.0, 52.0, 60.0, Target::Like);
}

/// The card about media in portrait: in the room between the digits of the clock and the end of the rows, and exactly
/// as high as the digits. The lines below them stay free.
fn media_beside(
    state: &State,
    p: &mut Painter<'_>,
    clock_end: f32,
    end: f32,
    top: f32,
    digits: f32,
) {
    /// From the middle to the heart. Between it and the button for the previous track are 20 pixels.
    const HEART_ASIDE: f32 = 144.0;
    /// Title, artist and buttons with the gaps above them.
    const BELOW: f32 = 138.0;
    let shown = state.media_shown.pos.clamp(0.0, 1.0);
    let Some(media) = state.shown_media().filter(|_| shown > 0.0) else {
        return;
    };
    let theme = p.res.theme.clone();
    let start = clock_end + 36.0;
    let width = (end - start).min(320.0);
    let height = digits * (DIGITS - 0.15);
    let center = (start + end) / 2.0;
    let left = center - width / 2.0;
    let bottom = top + height;

    let (alpha, shift) = (p.alpha, p.shift.1);
    p.alpha *= smooth(shown * 1.6 - 0.6);
    p.shift.1 += 14.0 * (1.0 - shown);

    let target = Target::OpenPlayer;
    let glow = theme.text.fade(state.glow(Host::Home, &target));
    let place = [
        left - ROW_PAD,
        top - ROW_PAD,
        width + 2.0 * ROW_PAD,
        height + 2.0 * ROW_PAD,
    ];
    p.fill(place[0], place[1], place[2], place[3], 32.0, glow);
    p.hit(place[0], place[1], place[2], place[3], target);

    let art = (height - BELOW).min(width);
    if art >= 48.0 {
        cover(media, p, center, bottom - BELOW - art / 2.0, art);
    }
    // One line is in the middle of the place for two.
    let (title_y, artist_y) = if media.artist.is_empty() {
        (bottom - 95.0, None)
    } else {
        (bottom - 108.0, Some(bottom - 81.0))
    };
    let title = style(20.0, 600, theme.text);
    p.text(
        &media.title,
        center,
        title_y,
        title,
        Align::Center,
        Some(width),
    );
    if let Some(y) = artist_y {
        let artist = style(16.0, 400, theme.text.fade(0.75));
        p.text(&media.artist, center, y, artist, Align::Center, Some(width));
    }

    // Playing and pausing stays in the middle, whichever of the others there are.
    for (symbol, command, size) in media_buttons(media) {
        let aside = match command {
            MediaCommand::Previous => -72.0,
            MediaCommand::Next => 72.0,
            _ => 0.0,
        };
        media_button(state, p, center + aside, bottom - 26.0, symbol, command, size);
    }
    // On a tablet that is too small for it there is none.
    if width / 2.0 + ROW_PAD >= HEART_ASIDE + 26.0 {
        heart(state, media, p, center - HEART_ASIDE, bottom - 26.0);
    }
    (p.alpha, p.shift.1) = (alpha, shift);
}

/// The card about media in landscape.
fn media_card(state: &State, media: &Media, p: &mut Painter<'_>, x: f32, y: f32, width: f32) {
    const ART: f32 = 76.0;
    let theme = p.res.theme.clone();
    let middle = y + 44.0;
    let glow = state.glow(Host::Home, &Target::OpenPlayer);
    p.fill(
        x - ROW_PAD,
        y - 4.0,
        width + 2.0 * ROW_PAD,
        96.0,
        24.0,
        theme.text.fade(glow),
    );
    p.hit(
        x - ROW_PAD,
        y - 4.0,
        width + 2.0 * ROW_PAD,
        96.0,
        Target::OpenPlayer,
    );

    cover(media, p, x + ART / 2.0, middle, ART);

    let mut right = x + width;
    for (symbol, command, size) in media_buttons(media).into_iter().rev() {
        media_button(state, p, right - 26.0, middle, symbol, command, size);
        right -= 56.0;
    }
    // The place stays free while the player does not know, so that the title does not jump.
    if media.liked.is_some() {
        right -= 16.0;
        heart(state, media, p, right - 26.0, middle);
        right -= 56.0;
    }
    let left = x + ART + 18.0;
    let room = Some(right - left - 10.0);
    let title_y = if media.artist.is_empty() {
        middle
    } else {
        middle - 13.0
    };
    p.text(
        &media.title,
        left,
        title_y,
        style(20.0, 600, theme.text),
        Align::Left,
        room,
    );
    p.text(
        &media.artist,
        left,
        middle + 14.0,
        style(16.0, 400, theme.text.fade(0.75)),
        Align::Left,
        room,
    );
}

// Rows

struct Row<'a> {
    app: &'a App,
    target: Target,
    y: f32,
    height: f32,
    /// Selected by the finger in the alphabet, or by the arrow keys.
    chosen: bool,
}

fn row(state: &State, p: &mut Painter<'_>, rows: (f32, f32), row: &Row<'_>) {
    let theme = p.res.theme.clone();
    let (x, right) = rows;
    let middle = row.y + row.height / 2.0;
    let icon = (row.height * 0.68).round();
    let pull = state.pull(&row.target);
    let launching = state
        .launching
        .as_ref()
        .filter(|launching| launching.id == row.app.id);

    // The highlight.
    let glow = if state.editing {
        0.0
    } else {
        state.glow(Host::Home, &row.target)
    };
    let (color, strength) = if launching.is_some() || row.chosen {
        (theme.accent, 0.22 + glow)
    } else if pull != 0.0 {
        (theme.text, 0.12)
    } else {
        (theme.text, glow)
    };
    let (left, wide) = (x - ROW_PAD, right - x + 2.0 * ROW_PAD);
    p.shift.0 += pull;
    p.fill(
        left,
        row.y + 1.0,
        wide,
        row.height - 2.0,
        20.0,
        color.fade(strength),
    );

    let zoom = launching.map_or(1.0, |launching| {
        1.0 + launching.lift.pos.clamp(-0.3, 0.6) * 0.8
    });
    let zoom = zoom * (1.0 - 0.06 * state.pressed(Host::Home, &row.target));
    p.app_icon(row.app, x + icon / 2.0, middle, icon, zoom);

    let text = x + icon + 20.0;
    let mut end = right;
    let media = state.media_of(row.app);
    let mut notices = state.notices_of(row.app);
    let latest = notices.next();
    let detail = if launching.is_some() {
        Some(fl!("opening"))
    } else if state.editing {
        None
    } else if let Some(notice) = latest.filter(|_| {
        // Beside the clock it can be read already.
        !state.notices.visible().any(|group| group.key == row.app.id)
    }) {
        Some(notice.summary.clone())
    } else {
        media.map(|media| match media.artist.as_str() {
            "" => media.title.clone(),
            artist => format!("{} – {artist}", media.title),
        })
    };
    if !state.editing
        && let Some(media) = media
    {
        let glow = state.glow(Host::Home, &Target::RowMedia);
        p.fill(
            end - 46.0,
            middle - 23.0,
            46.0,
            46.0,
            23.0,
            theme.text.fade(0.14 + glow),
        );
        let symbol = if media.playing {
            Symbol::Pause
        } else {
            Symbol::Play
        };
        p.symbol(symbol, end - 23.0, middle, 24.0, theme.text);
        end -= 56.0;
    }
    if !state.editing && latest.is_some() {
        let count = (1 + notices.count()).to_string();
        let count_style = style(14.0, 700, theme.on_accent);
        let badge = (count.len() as f32 * 8.5 + 14.0).max(24.0);
        p.fill(end - badge, middle - 12.0, badge, 24.0, 12.0, theme.accent);
        p.text(
            &count,
            end - badge / 2.0,
            middle,
            count_style,
            Align::Center,
            None,
        );
        end -= badge + 12.0;
    }
    let room = Some((if state.editing { right - 100.0 } else { end }) - text);
    let name = style((row.height * 0.4).round(), 500, theme.text);
    if let Some(detail) = detail {
        p.text(
            &row.app.name,
            text,
            middle - 11.0,
            style((row.height * 0.35).round(), 500, theme.text),
            Align::Left,
            room,
        );
        let color = if launching.is_some() {
            theme.accent
        } else {
            theme.text.fade(0.78)
        };
        p.text(
            &detail,
            text,
            middle + 14.0,
            style(15.0, 400, color),
            Align::Left,
            room,
        );
    } else {
        p.text(&row.app.name, text, middle, name, Align::Left, room);
    }
    p.shift.0 -= pull;
    p.hit(left, row.y, wide, row.height, row.target.clone());
    if !state.editing && media.is_some() {
        p.hit(right - 52.0, row.y, 60.0, row.height, Target::RowMedia);
    }
}

fn favorites(state: &State, p: &mut Painter<'_>, layout: &Layout, alpha: f32, menu_open: f32) {
    let theme = p.res.theme.clone();
    let (top, height) = state.favorites_place();
    let (x, right) = layout.rows;
    // The rows make way for the list in the direction of the edge.
    p.shift.0 = -layout.inward() * 28.0 * (1.0 - alpha);
    let anchor = state.menu.as_ref().and_then(|menu| menu.app.as_ref());
    // The dragged row comes last, above the others.
    let is_dragged = |app: &App| state.dragged.as_ref().is_some_and(|(id, _)| *id == app.id);
    let order = (0..state.favorites.len())
        .filter(|i| !is_dragged(&state.favorites[*i]))
        .chain((0..state.favorites.len()).filter(|i| is_dragged(&state.favorites[*i])));
    for i in order {
        let app = &state.favorites[i];
        let y = state
            .places
            .get(&app.id)
            .map_or(top + i as f32 * height, |place| place.pos);
        let dim = if anchor.is_some_and(|anchor| anchor.id == app.id) {
            0.0
        } else {
            0.7 * menu_open
        };
        p.alpha = alpha * (1.0 - dim);
        if state.editing {
            let lifted = is_dragged(app);
            let strength = if lifted { 0.16 } else { 0.08 };
            if lifted {
                // The rows below it must not shine through.
                p.fill(
                    x - ROW_PAD,
                    y + 2.0,
                    right - x + 2.0 * ROW_PAD,
                    height - 4.0,
                    18.0,
                    theme.card,
                );
            }
            p.fill(
                x - ROW_PAD,
                y + 2.0,
                right - x + 2.0 * ROW_PAD,
                height - 4.0,
                18.0,
                theme.text.fade(strength),
            );
        }
        row(
            state,
            p,
            layout.rows,
            &Row {
                app,
                target: Target::Favorite(i),
                y,
                height,
                chosen: !state.sheet_is_open() && state.selected == Some(i),
            },
        );
        if state.editing {
            let middle = y + height / 2.0;
            let grip = Target::Grip(i);
            let strong = is_dragged(app) || state.hovered(Host::Home, &grip);
            let color = theme.text.fade(if strong { 1.0 } else { 0.75 });
            p.symbol(Symbol::Grip, right - 16.0, middle, 28.0, color);
            p.fill(
                right - 78.0,
                middle - 14.0,
                28.0,
                28.0,
                14.0,
                theme.text.fade(0.16),
            );
            p.symbol(Symbol::Minus, right - 64.0, middle, 20.0, theme.text);
            p.hit(right - 90.0, y, 50.0, height, Target::Remove(i));
            // The alphabet is not there now, so the handle may take some of its room.
            p.hit(right - 40.0, y, 76.0, height, grip);
        }
    }
    p.alpha = alpha;
    if state.editing {
        let y = top + state.favorites.len() as f32 * height + 10.0;
        let pressed = state.pressed(Host::Home, &Target::Done);
        let color = theme.accent.mix(theme.text, 0.25 * pressed);
        p.fill(x - ROW_PAD, y, 132.0, 48.0, 24.0, color);
        p.text(
            &fl!("done"),
            x - ROW_PAD + 66.0,
            y + 24.0,
            style(18.0, 600, theme.on_accent),
            Align::Center,
            None,
        );
        p.hit(x - ROW_PAD, y - 4.0, 132.0, 56.0, Target::Done);
    } else if state.favorites.is_empty() {
        let room = Some(right - x);
        p.text(
            &fl!("empty-home"),
            x,
            state.size.1 / 2.0,
            style(19.0, 400, theme.text.fade(0.8)),
            Align::Left,
            room,
        );
    }
    p.shift.0 = 0.0;
    p.alpha = 1.0;
}

/// All applications in one column, in the place of the favourites.
fn listed(state: &State, p: &mut Painter<'_>, layout: &Layout, alpha: f32, menu_open: f32) {
    let theme = p.res.theme.clone();
    let (x, _) = layout.rows;
    let height = state.size.1;
    p.shift.0 = layout.inward() * 28.0 * (1.0 - alpha);
    let current = state
        .scrub
        .as_ref()
        .filter(|scrub| scrub.host == Host::Home)
        .map(|scrub| (scrub.letter, scrub.row));
    let anchor = state.menu.as_ref().and_then(|menu| menu.app.as_ref());
    for (section, (letter, _)) in state.sections.iter().enumerate() {
        for i in state.section_range(section) {
            let y = state.list_top(i) - state.scroll.pos;
            if y + ROW < 0.0 || y > height {
                continue;
            }
            // Rows fade towards both ends of the screen.
            let edge = ((y + ROW / 2.0) / 64.0)
                .min((height - y - ROW / 2.0) / 64.0)
                .clamp(0.0, 1.0);
            let quiet = if current.is_none_or(|(letter, _)| letter == section) {
                1.0
            } else {
                0.26
            };
            let app = &state.apps[i];
            let dim = if anchor.is_some_and(|anchor| anchor.id == app.id) {
                0.0
            } else {
                0.7 * menu_open
            };
            p.alpha = alpha * edge * quiet * (1.0 - dim);
            if state.section_range(section).start == i {
                let heading = style(17.0, 700, theme.accent);
                p.text(
                    &letter.to_string(),
                    x - 34.0,
                    y + ROW / 2.0,
                    heading,
                    Align::Center,
                    None,
                );
            }
            row(
                state,
                p,
                layout.rows,
                &Row {
                    app,
                    target: Target::Listed(i),
                    y,
                    height: ROW,
                    chosen: current.is_some_and(|(_, row)| row == Some(i)),
                },
            );
        }
    }
    p.shift.0 = 0.0;
    p.alpha = 1.0;
}

// Alphabet

fn alphabet(
    state: &State,
    p: &mut Painter<'_>,
    host: Host,
    strip: Strip,
    layout: &Layout,
    width: f32,
) {
    let theme = &p.res.theme;
    let (text, accent) = if host == Host::Home {
        (theme.text, theme.accent)
    } else {
        (theme.on_sheet, theme.accent)
    };
    let strength = if state.wave_host == host {
        state.wave.pos
    } else {
        0.0
    };
    let current = state
        .scrub
        .as_ref()
        .filter(|scrub| scrub.host == host)
        .map(|scrub| scrub.letter);
    let x = if layout.left { 25.0 } else { width - 25.0 };
    let base = (strip.pitch * 0.62).clamp(8.0, 14.0);
    for (i, (letter, _)) in state.sections.iter().enumerate() {
        let wave = strip.wave(i, state.wave_y) * strength;
        let is_current = current == Some(i);
        // In steps, so that the letters can be reused from frame to frame.
        let size = ((base + 22.0 * wave.max(0.0)) * 2.0).round() / 2.0;
        let color = if is_current {
            accent
        } else {
            text.fade(0.74 + 0.26 * wave)
        };
        p.text(
            &letter.to_string(),
            x + layout.inward() * BULGE * wave,
            strip.center(i),
            style(size, if is_current { 700 } else { 600 }, color),
            Align::Center,
            None,
        );
    }
    let left = if layout.left { 0.0 } else { width - STRIP_ZONE };
    let (top, height) = (strip.top - 16.0, strip.pitch * strip.count as f32 + 32.0);
    if !state.sections.is_empty() && state.menu.is_none() {
        p.hit(left, top, STRIP_ZONE, height, Target::Alphabet);
    }
}

// Menu

fn menu(state: &State, p: &mut Painter<'_>, host: Host, size: (f32, f32)) {
    let Some(menu) = state.menu.as_ref().filter(|menu| menu.host == host) else {
        return;
    };
    let theme = p.res.theme.clone();
    let open = menu.open.pos;
    // The application is next to it and does not have to be named again.
    let has_title = !menu.title.is_empty() && (menu.app.is_none() || menu.rename.is_some());
    let header = if has_title { 62.0 } else { 8.0 };
    let field = if menu.rename.is_some() { 64.0 } else { 0.0 };
    let height = header + field + menu.items.len() as f32 * MENU_ROW + 10.0;
    let (x, mut y, from) = place_menu(menu.anchor, height, size, state.layout().left);
    if menu.rename.is_some() {
        // The on-screen keyboard covers the lower half.
        y = y.min(size.1 * 0.5 - height).max(48.0);
    }

    p.hit(0.0, 0.0, size.0, size.1, Target::Outside);
    // It comes out of the row it belongs to.
    let pull =
        state.pulled.as_ref().map_or(
            0.0,
            |(_, pull)| if pull.pos * from < 0.0 { pull.pos } else { 0.0 },
        );
    p.shift = (from * 26.0 * (1.0 - open) + pull, 0.0);
    p.alpha = open.clamp(0.0, 1.0).powf(1.5);
    p.fill(x, y, MENU_WIDTH, height, 24.0, theme.card);
    p.hit(x, y, MENU_WIDTH, height, Target::MenuBody);
    if has_title {
        let mut left = x + 22.0;
        if let Some(app) = &menu.app {
            p.app_icon(app, x + 38.0, y + 34.0, 32.0, 1.0);
            left = x + 66.0;
        }
        let room = Some(x + MENU_WIDTH - 18.0 - left);
        p.text(
            &menu.title,
            left,
            y + 34.0,
            style(19.0, 700, theme.on_card),
            Align::Left,
            room,
        );
    }
    let mut top = y + header;
    if let Some(field) = &menu.rename {
        p.fill(
            x + 14.0,
            top,
            MENU_WIDTH - 28.0,
            50.0,
            14.0,
            theme.on_card.fade(0.1),
        );
        let text = format!("{}{}", field.text, field.preedit);
        typed_text(
            p,
            &text,
            x + 28.0,
            top + 25.0,
            MENU_WIDTH - 60.0,
            19.0,
            state.focus == Focus::Rename,
        );
        p.hit(x + 14.0, top, MENU_WIDTH - 28.0, 50.0, Target::MenuField);
        top += 64.0;
    }
    for (i, item) in menu.items.iter().enumerate() {
        let target = Target::MenuItem(i);
        let middle = top + MENU_ROW / 2.0;
        let glow = state.glow(host, &target);
        p.fill(
            x + 8.0,
            top + 1.0,
            MENU_WIDTH - 16.0,
            MENU_ROW - 2.0,
            16.0,
            theme.on_card.fade(glow),
        );
        let usable = if item.action == MenuAction::Nothing {
            0.45
        } else {
            1.0
        };
        let color = theme.on_card.fade(usable);
        p.symbol(item.symbol, x + 34.0, middle, 21.0, color.fade(0.85));
        let end = if item.on.is_some() { 76.0 } else { 20.0 };
        let room = Some(MENU_WIDTH - 60.0 - end);
        p.text(
            &item.label,
            x + 60.0,
            middle,
            style(17.0, 500, color),
            Align::Left,
            room,
        );
        if let Some(on) = item.on {
            switch(p, x + MENU_WIDTH - 66.0, middle, on);
        }
        p.hit(x, top, MENU_WIDTH, MENU_ROW, target);
        top += MENU_ROW;
    }
    p.shift = (0.0, 0.0);
    p.alpha = 1.0;
}

/// A switch with its left end at `x`.
pub fn switch(p: &mut Painter<'_>, x: f32, middle: f32, on: bool) {
    let theme = &p.res.theme;
    let (track, knob) = if on {
        (theme.accent, theme.on_accent)
    } else {
        (theme.on_card.fade(0.25), theme.on_card)
    };
    p.fill(x, middle - 14.0, 48.0, 28.0, 14.0, track);
    let knob_x = if on { x + 23.0 } else { x + 3.0 };
    p.fill(knob_x, middle - 11.0, 22.0, 22.0, 11.0, knob);
}

/// Finds a place next to the row or the finger, on the side with room. Also returns the direction it comes from.
fn place_menu(
    anchor: [f32; 4],
    height: f32,
    size: (f32, f32),
    left_handed: bool,
) -> (f32, f32, f32) {
    let [x, y, w, h] = anchor;
    let y_beside = (y + h / 2.0 - 8.0 - MENU_ROW / 2.0)
        .min(size.1 - height - 36.0)
        .max(12.0);
    let (left, right) = (x - MENU_WIDTH - 14.0, x + w + 14.0);
    let fits_right = right + MENU_WIDTH <= size.0 - 16.0;
    // Not below the hand.
    if left >= 16.0 && !(left_handed && fits_right) {
        (left, y_beside, 1.0)
    } else if fits_right {
        (right, y_beside, -1.0)
    } else {
        // No room beside it: below, or above.
        let below = y + h + 8.0;
        let y = if below + height <= size.1 - 36.0 {
            below
        } else {
            (y - height - 8.0).max(12.0)
        };
        ((x + 40.0).min(size.0 - MENU_WIDTH - 16.0).max(16.0), y, 0.0)
    }
}

fn typed_text(p: &mut Painter<'_>, text: &str, x: f32, y: f32, room: f32, size: f32, cursor: bool) {
    let theme = p.res.theme.clone();
    let width = p.res.fonts.run(text, size * p.res.scale, 500, None).width / p.res.scale;
    // Long text ends at the right edge, where the cursor is.
    let left = x + (room - width).min(0.0);
    p.clipped([x - 2.0, y - size, room + 6.0, size * 2.0], |p| {
        p.text(
            text,
            left,
            y,
            style(size, 500, theme.on_card),
            Align::Left,
            None,
        );
        if cursor {
            p.fill(
                left + width + 2.0,
                y - size * 0.62,
                2.0,
                size * 1.24,
                1.0,
                theme.accent,
            );
        }
    });
}

// Sheet

pub fn sheet(state: &mut State, res: &mut Resources) -> Scene {
    let (width, height) = state.sheet_size;
    let layout = state.layout();
    let mut painter = Painter::new(res, state.sheet_size, 0.0, 0.0);
    let p = &mut painter;
    let theme = p.res.theme.clone();
    // Round corners at the top only: the bottom ones are outside of the surface.
    p.fill(0.0, 0.0, width, height + 60.0, 30.0, theme.sheet);
    p.hit(0.0, 0.0, width, GRID_TOP, Target::SheetHeader);
    p.fill(
        width / 2.0 - 20.0,
        10.0,
        40.0,
        4.0,
        2.0,
        theme.on_sheet.fade(0.3),
    );

    let near = STRIP_ZONE + 12.0;
    let (left, right) = if layout.left {
        (near, width - 36.0)
    } else {
        (36.0, width - near)
    };
    search_field(state, p, left, (right - left).min(620.0));

    let columns = state.columns();
    let cell_width = (right - left) / columns as f32;
    let searching = !state.query.text.trim().is_empty();
    let scrubbed = state
        .scrub
        .as_ref()
        .filter(|scrub| scrub.host == Host::Sheet)
        .map(|scrub| scrub.letter);
    let menu_open = state
        .menu
        .as_ref()
        .filter(|menu| menu.host == Host::Sheet)
        .map_or(0.0, |menu| menu.open.pos.clamp(0.0, 1.0));
    let anchor = state.menu.as_ref().and_then(|menu| menu.app.as_ref());
    let cells = state.cells();
    p.clipped([0.0, GRID_TOP - 6.0, width, height], |p| {
        for (i, app) in cells.iter().enumerate() {
            let y = GRID_TOP + (i / columns) as f32 * CELL - state.grid.pos;
            if y + CELL < GRID_TOP - 6.0 || y > height {
                continue;
            }
            let x = left + (i % columns) as f32 * cell_width;
            let letter = app.letter();
            let quiet = match scrubbed {
                Some(section)
                    if state
                        .sections
                        .get(section)
                        .is_none_or(|(at, _)| *at != letter) =>
                {
                    0.3
                }
                _ => 1.0,
            };
            let dim = if anchor.is_some_and(|anchor| anchor.id == app.id) {
                0.0
            } else {
                0.65 * menu_open
            };
            p.alpha = quiet * (1.0 - dim);
            if !searching && (i == 0 || cells[i - 1].letter() != letter) {
                let heading = style(17.0, 700, theme.accent);
                p.text(
                    &letter.to_string(),
                    x + 14.0,
                    y + CELL / 2.0,
                    heading,
                    Align::Center,
                    None,
                );
            }
            let chosen = state
                .selected
                .or((searching && state.focus == Focus::Search).then_some(0))
                == Some(i);
            cell(state, p, app, i, [x + 28.0, y, cell_width - 32.0], chosen);
        }
    });
    p.alpha = 1.0;
    if searching && cells.is_empty() {
        let text = fl!("nothing-found", query = state.query.text.trim());
        let room = Some(right - left);
        p.text(
            &text,
            left + 14.0,
            GRID_TOP + 40.0,
            style(20.0, 400, theme.on_sheet.fade(0.7)),
            Align::Left,
            room,
        );
    }
    if !searching {
        p.alpha = 1.0 - 0.6 * menu_open;
        alphabet(state, p, Host::Sheet, state.sheet_strip(), &layout, width);
        p.alpha = 1.0;
    }
    menu(state, p, Host::Sheet, state.sheet_size);
    let Painter { scene, hits, .. } = painter;
    state.hits[Host::Sheet as usize] = hits;
    scene
}

fn search_field(state: &State, p: &mut Painter<'_>, x: f32, width: f32) {
    let theme = p.res.theme.clone();
    let (y, height) = (28.0, 56.0);
    let glow = state.glow(Host::Sheet, &Target::SearchField);
    let active = state.focus == Focus::Search;
    let base = if active { 0.13 } else { 0.08 };
    p.fill(
        x,
        y,
        width,
        height,
        28.0,
        theme.on_sheet.fade(base + glow * 0.5),
    );
    let middle = y + height / 2.0;
    let color = if active {
        theme.accent
    } else {
        theme.on_sheet.fade(0.7)
    };
    p.symbol(Symbol::Search, x + 32.0, middle, 24.0, color);
    p.hit(x, y - 4.0, width, height + 8.0, Target::SearchField);
    let text = format!("{}{}", state.query.text, state.query.preedit);
    let left = x + 60.0;
    if text.is_empty() {
        let hint = style(20.0, 400, theme.on_sheet.fade(0.62));
        p.text(
            &fl!("search"),
            left + if active { 8.0 } else { 0.0 },
            middle,
            hint,
            Align::Left,
            None,
        );
        if active {
            p.fill(left, middle - 13.0, 2.0, 26.0, 1.0, theme.accent);
        }
    } else {
        typed_text(p, &text, left, middle, width - 124.0, 21.0, active);
        let right = x + width - 30.0;
        p.symbol(Symbol::Close, right, middle, 20.0, theme.on_sheet.fade(0.8));
        p.hit(
            right - 30.0,
            y - 4.0,
            60.0,
            height + 8.0,
            Target::ClearSearch,
        );
    }
}

fn cell(
    state: &State,
    p: &mut Painter<'_>,
    app: &App,
    index: usize,
    [x, y, width]: [f32; 3],
    chosen: bool,
) {
    let theme = p.res.theme.clone();
    let target = Target::Cell(index);
    let middle = y + CELL / 2.0;
    let pull = state.pull(&target).clamp(-ROW_SWIPE * 1.4, ROW_SWIPE * 1.4);
    let launching = state
        .launching
        .as_ref()
        .filter(|launching| launching.id == app.id);
    let (color, strength): (Color, f32) = if launching.is_some() || chosen {
        (theme.accent, 0.2)
    } else if pull != 0.0 {
        (theme.on_sheet, 0.1)
    } else {
        (theme.on_sheet, state.glow(Host::Sheet, &target) * 0.8)
    };
    p.shift.0 += pull;
    p.fill(x, y + 3.0, width, CELL - 6.0, 18.0, color.fade(strength));
    let zoom = launching.map_or(1.0, |launching| {
        1.0 + launching.lift.pos.clamp(-0.3, 0.6) * 0.8
    });
    let zoom = zoom * (1.0 - 0.06 * state.pressed(Host::Sheet, &target));
    p.app_icon(app, x + 32.0, middle, 40.0, zoom);
    let (text, room) = (x + 66.0, Some(width - 78.0));
    if launching.is_some() {
        p.text(
            &app.name,
            text,
            middle - 10.0,
            style(18.0, 500, theme.on_sheet),
            Align::Left,
            room,
        );
        p.text(
            &fl!("opening"),
            text,
            middle + 12.0,
            style(14.0, 400, theme.accent),
            Align::Left,
            room,
        );
    } else {
        p.text(
            &app.name,
            text,
            middle,
            style(19.0, 500, theme.on_sheet),
            Align::Left,
            room,
        );
    }
    p.shift.0 -= pull;
    if middle > GRID_TOP - 6.0 {
        p.hit(x, y, width, CELL, target);
    }
}

/// The position of the sheet as whole pixels, for the compositor.
pub fn sheet_margin(sheet: &Spring, height: f32) -> i32 {
    sheet.pos.clamp(0.0, height).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menus_stay_on_the_screen() {
        // Rows, and places of a finger.
        let finger = |x: f32, y: f32| [x - 26.0, y - 26.0, 52.0, 52.0];
        for size in [(1280.0, 760.0), (800.0, 1240.0)] {
            for anchor in [
                [size.0 - 460.0, 100.0, 380.0, 62.0],
                [60.0, 700.0, 650.0, 62.0],
                finger(size.0 - 5.0, 20.0),
                finger(10.0, size.1 - 10.0),
                finger(size.0 / 2.0, size.1 / 2.0),
                finger(size.0 - 300.0, size.1 - 100.0),
            ] {
                for left_handed in [false, true] {
                    let height = 62.0 + 8.0 * MENU_ROW + 10.0;
                    let (x, y, _) = place_menu(anchor, height, size, left_handed);
                    let place = format!("{anchor:?} {size:?}: {x}, {y}");
                    assert!(x >= 0.0 && x + MENU_WIDTH <= size.0, "{place}");
                    assert!(y >= 0.0 && y + height <= size.1, "{place}");
                    let beside = x + MENU_WIDTH <= anchor[0] || x >= anchor[0] + anchor[2];
                    let apart = y + height <= anchor[1] || y >= anchor[1] + anchor[3];
                    assert!(beside || apart, "{place}");
                }
            }
        }
    }
}
