// SPDX-License-Identifier: GPL-3.0-only

//! The card of an application: its volume, its settings, and what can be done with it.
//!
//! It opens over everything, for an application on the home screen, on the sheet, in the row of open windows or in the
//! dock. It consists of two surfaces that only exist while it is open: one of a single stretched pixel that darkens the
//! screen and takes all touches, and one with the card, which is drawn once and then only moves.

use crate::anim::Spring;
use crate::apps::App;
use crate::canvas::Scene;
use crate::fl;
use crate::icons::Symbol;
use crate::paint::{Align, Painter, Resources, style};
use crate::sound::{Level, Stream};
use crate::ui::{Effect, Focus, Hit, Host, Menu, MenuAction, MenuItem, State, Target};
use crate::who::{self, Names, Running};
use cosmic_config::{Config, ConfigGet, ConfigSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const WIDTH: f32 = 440.0;
const PAD: f32 = 20.0;
const INNER: f32 = WIDTH - 2.0 * PAD;
const HEADER: f32 = 106.0;
const SLIDER: f32 = 60.0;
const SLIDER_X: f32 = PAD + SLIDER + 12.0;
const SLIDER_WIDTH: f32 = WIDTH - PAD - SLIDER_X;
const NOTE: f32 = 30.0;
const ROW: f32 = 54.0;
const TILE: f32 = 52.0;
const GAP: f32 = 10.0;
/// How dark the rest of the screen gets.
const SCRIM: f32 = 0.5;
/// The second tap that ends an application has to come within this time.
const ARMED: Duration = Duration::from_millis(3500);
/// How often an open card looks at the processes again.
const LOOK: Duration = Duration::from_millis(3000);
/// `WirePlumber` sets the volume of a new stream as well. For this long the last word is ours.
const SETTLE: Duration = Duration::from_millis(1500);
const DOCK_CONFIG: &str = "com.system76.CosmicAppList";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Body,
    Mute,
    Slider,
    /// Leads to the card of the browser that plays the sound.
    Browser,
    Quiet,
    Home,
    Dock,
    Tile(usize),
    Quit,
    Kill,
}

pub struct AppCard {
    pub app: Arc<App>,
    /// The application whose process this one is a part of.
    browser: Option<Arc<App>>,
    /// Other applications with the same sound.
    shared_with: Vec<String>,
    level: Level,
    plays: bool,
    running: Option<Running>,
    look_at: Instant,
    /// The first of the two taps that end the application.
    armed: Option<Instant>,
    tiles: Vec<MenuItem>,
    /// Whether it is in the dock. `None` without a dock.
    dock: Option<bool>,
    /// 0 is below the screen, 1 is in its place.
    pub open: Spring,
}

/// What this program knows about the streams that play.
#[derive(Default)]
pub struct Playing {
    streams: Vec<(Stream, Option<String>, Instant)>,
}

fn dock_handler() -> Option<Config> {
    Config::new(DOCK_CONFIG, 1).ok()
}

fn in_dock(id: &str) -> bool {
    let favorites = dock_handler().and_then(|dock| dock.get::<Vec<String>>("favorites").ok());
    favorites.is_some_and(|all| all.iter().any(|other| other == id))
}

fn keep_in_dock(id: &str, keep: bool) {
    let Some(dock) = dock_handler() else { return };
    let mut favorites = dock.get::<Vec<String>>("favorites").unwrap_or_default();
    favorites.retain(|other| other != id);
    if keep {
        favorites.push(id.to_owned());
    }
    if let Err(err) = dock.set("favorites", favorites) {
        tracing::error!("cannot change the dock: {err}");
    }
}

impl AppCard {
    fn windows(&self, state: &State) -> usize {
        state.tasks.of(&self.app).count()
    }

    fn processes(&self) -> usize {
        self.running.as_ref().map_or(0, |running| running.pids.len())
    }

    fn note(&self) -> Option<String> {
        if self.browser.is_some() {
            None
        } else if !self.shared_with.is_empty() {
            let names = self.shared_with.join(", ");
            Some(fl!("sound-also", name = self.app.name.clone(), names = names))
        } else if !self.plays {
            Some(fl!("sound-later"))
        } else {
            None
        }
    }

    /// The switches: what they do, their name, their symbol, and their state, `None` if they cannot be used.
    fn switches(&self, state: &State) -> Vec<(Part, String, Symbol, Option<bool>)> {
        let mut all = Vec::new();
        // A web application sends its notifications under the name of the browser.
        if self.browser.is_none() {
            let quiet = state.prefs.get(&self.app.id).quiet;
            let label = fl!("card-notifications");
            all.push((Part::Quiet, label, Symbol::Bell, Some(!quiet)));
        }
        let home = state.config.is_favorite(&self.app.id);
        let full = !home && state.favorites.len() >= state.max_favorites();
        all.push(if full {
            (Part::Home, fl!("home-full"), Symbol::Pin, None)
        } else {
            (Part::Home, fl!("card-home"), Symbol::Pin, Some(home))
        });
        if let Some(dock) = self.dock {
            all.push((Part::Dock, fl!("card-dock"), Symbol::Windows, Some(dock)));
        }
        all
    }

    fn has_end(&self, state: &State) -> bool {
        self.windows(state) > 0 || self.processes() > 0
    }

    pub fn height(&self, state: &State) -> f32 {
        let note = if self.note().is_some() { NOTE } else { 0.0 };
        let tiles = self.tiles.len().div_ceil(2) as f32 * (TILE + GAP);
        let end = if self.has_end(state) { TILE + GAP } else { 0.0 };
        HEADER + SLIDER + note + 14.0 + self.switches(state).len() as f32 * ROW + 12.0 + tiles + end
            - GAP
            + PAD
    }

    /// Left and upper edge of the card on the screen, and how far it moves to get there.
    fn place(&self, state: &State) -> (f32, f32, f32) {
        let (width, height) = state.screen();
        let own = self.height(state);
        // In the middle, but where a hand reaches it if the screen is high.
        let top = if height > width {
            height - own - 96.0
        } else {
            (height - own) / 2.0
        };
        let top = top.max(12.0);
        (((width - WIDTH) / 2.0).max(0.0), top, height - top + 8.0)
    }
}

impl State {
    /// The whole screen, with the bars.
    pub fn screen(&self) -> (f32, f32) {
        (self.size.0, self.size.1 + self.inset + self.below)
    }

    /// Whether anybody has to know what plays.
    pub fn wants_sound(&self) -> bool {
        self.card.is_some() || self.prefs.any_sound()
    }

    pub fn open_card(&mut self, app: Arc<App>, from_dock: bool) {
        self.close_menu(true);
        let browser = who::part_of(&app, self.all_apps()).cloned();
        let shared_with = self
            .all_apps()
            .iter()
            .filter(|other| {
                who::part_of(other, self.all_apps()).is_some_and(|main| main.id == app.id)
            })
            .map(|other| other.name.clone())
            .collect();
        let has_dock = from_dock || self.below > 0.0;
        let mut open = Spring::new(0.0, 21.0, 0.86);
        open.target = 1.0;
        // While a card is open already, the next one takes its place.
        if let Some(before) = &self.card {
            open.hold(before.open.pos);
            open.target = 1.0;
        }
        let prefs = self.prefs.get(&app.id);
        let card = AppCard {
            tiles: self.tiles(&app, from_dock),
            browser,
            shared_with,
            level: Level {
                volume: prefs.volume.unwrap_or(1.0),
                muted: prefs.muted,
            },
            plays: false,
            running: None,
            look_at: self.now + LOOK,
            armed: None,
            dock: has_dock.then(|| in_dock(&app.id)),
            open,
            app: app.clone(),
        };
        self.card = Some(card);
        self.effects.push(Effect::Look(app));
        self.show_level();
    }

    /// The application with this id, or the one that a window with this id belongs to.
    pub fn open_card_of(&mut self, id: &str) -> bool {
        let apps = self.all_apps();
        let best = apps.iter().map(|app| (app.kinship(id), app));
        let best = best.filter(|(kinship, _)| *kinship > 0);
        let best = best.max_by_key(|(kinship, _)| *kinship);
        let Some(app) = best.map(|(_, app)| app.clone()) else {
            return false;
        };
        if self.card.as_ref().is_some_and(|card| card.app.id == app.id) {
            self.close_card(false);
        } else {
            self.open_card(app, true);
        }
        true
    }

    pub fn close_card(&mut self, at_once: bool) {
        if at_once {
            self.card = None;
        } else if let Some(card) = &mut self.card {
            card.open.target = 0.0;
        }
    }

    fn tiles(&self, app: &Arc<App>, from_dock: bool) -> Vec<MenuItem> {
        let mut tiles = self.app_menu(app);
        // The home screen is behind windows then.
        let at_home = [MenuAction::Rename, MenuAction::EditHome, MenuAction::Hide];
        tiles.retain(|tile| !(from_dock && at_home.contains(&tile.action)));
        tiles
    }

    /// Advances the card. Returns whether it still moves.
    pub fn step_card(&mut self, dt: f32, now: Instant) -> bool {
        let held = self.press.as_ref().is_some_and(|press| press.pulls_card());
        let Some(card) = &mut self.card else {
            return false;
        };
        if card.armed.is_some_and(|at| now >= at + ARMED) {
            card.armed = None;
        }
        if now >= card.look_at {
            card.look_at = now + LOOK;
            self.effects.push(Effect::Look(card.app.clone()));
        }
        if held {
            return false;
        }
        card.open.step(dt, 0.0008);
        if card.open.resting() && card.open.target == 0.0 {
            self.card = None;
            return false;
        }
        !card.open.resting()
    }

    pub fn card_wake(&self) -> Option<Instant> {
        let card = self.card.as_ref()?;
        let armed = card.armed.map(|at| at + ARMED);
        [Some(card.look_at), armed].into_iter().flatten().min()
    }

    /// Left and upper edge of the card on the screen, its size, and how dark the rest is.
    pub fn card_place(&self) -> Option<([f32; 4], f32)> {
        let card = self.card.as_ref()?;
        let (x, y, way) = card.place(self);
        let y = y + way * (1.0 - card.open.pos);
        let dark = SCRIM * card.open.pos.clamp(0.0, 1.0);
        Some(([x, y, WIDTH, card.height(self).ceil()], dark))
    }

    pub fn looked(&mut self, id: &str, running: Running) {
        if let Some(card) = self.card.as_mut().filter(|card| card.app.id == id) {
            card.running = Some(running);
        }
    }

    // Sound

    /// Something plays or changed its volume.
    pub fn set_streams(&mut self, streams: Vec<Stream>) {
        let mut before = std::mem::take(&mut self.playing.streams);
        let mut learned = false;
        for stream in streams {
            let known = before.iter().position(|(old, ..)| old.id == stream.id);
            let (owner, since) = match known.map(|i| before.swap_remove(i)) {
                Some((_, owner, since)) => (owner, since),
                None => (self.owner(&stream), self.now),
            };
            let prefs = owner.as_ref().map(|id| self.prefs.get(id));
            let wanted = match (&owner, prefs) {
                (Some(id), Some(prefs)) if prefs.has_sound() => {
                    if !prefs.streams.contains(&stream.key) {
                        let key = stream.key.clone();
                        self.prefs.change(id, |prefs| prefs.streams.push(key));
                        learned = true;
                    }
                    Some(Level {
                        volume: prefs.volume.unwrap_or(1.0),
                        muted: prefs.muted,
                    })
                }
                // It got the volume that was meant for another application.
                (owner, _) if self.prefs.borrowed(&stream.key, owner.as_deref()) => {
                    Some(Level::default())
                }
                _ => None,
            };
            let young = self.now.duration_since(since) < SETTLE;
            if let Some(wanted) = wanted.filter(|wanted| young && !same(*wanted, stream.level)) {
                self.effects.push(Effect::Level(stream.id, wanted));
            }
            self.playing.streams.push((stream, owner, since));
        }
        if learned {
            self.prefs.save();
        }
        self.show_level();
    }

    fn owner(&self, stream: &Stream) -> Option<String> {
        let names = if stream.sandbox.is_empty() {
            // The number may come from the program itself, so it has to fit.
            if stream.pid == 0 || !(stream.binary.is_empty() || who::runs(stream.pid, &stream.binary))
            {
                return None;
            }
            Names::of(stream.pid)
        } else {
            Names {
                sandbox: Some(stream.sandbox.clone()),
                ..Names::default()
            }
        };
        who::owner(&names, self.all_apps()).map(|app| app.id.clone())
    }

    /// Shows the volume of what plays, unless a finger is just changing it.
    fn show_level(&mut self) {
        let held = self.press.as_ref().is_some_and(|press| press.slides());
        let Some(card) = &mut self.card else { return };
        let own = |owner: &Option<String>| owner.as_ref() == Some(&card.app.id);
        let mut levels = self.playing.streams.iter().filter(|(_, owner, _)| own(owner));
        let first = levels.next().map(|(stream, ..)| stream.level);
        card.plays = first.is_some();
        if let Some(level) = first.filter(|_| !held) {
            // A stream that was not corrected yet would make the slider jump.
            let prefs = self.prefs.get(&card.app.id);
            let fresh = self.playing.streams.iter().any(|(_, owner, since)| {
                own(owner) && self.now.duration_since(*since) < SETTLE
            });
            if !(fresh && prefs.has_sound()) {
                card.level = level;
            }
        }
    }

    fn set_level(&mut self, level: Level, save: bool) {
        let Some(card) = &mut self.card else { return };
        card.level = level;
        let id = card.app.id.clone();
        let own = self.playing.streams.iter();
        let own = own.filter(|(_, owner, _)| owner.as_ref() == Some(&id));
        let mut keys = Vec::new();
        for (stream, ..) in own {
            self.effects.push(Effect::Level(stream.id, level));
            keys.push(stream.key.clone());
        }
        if save {
            self.prefs.change(&id, |prefs| {
                let volume = (level.volume * 100.0).round() / 100.0;
                prefs.volume = Some(volume).filter(|volume| *volume < 1.0);
                prefs.muted = level.muted;
                for key in keys {
                    if !prefs.streams.contains(&key) {
                        prefs.streams.push(key);
                    }
                }
            });
            self.prefs.save();
        }
    }

    /// Moves the slider below the finger. `x` is a place on the screen.
    pub fn slide(&mut self, x: f32, save: bool) {
        let Some(card) = &self.card else { return };
        let left = card.place(self).0 + SLIDER_X;
        // The ends can be reached without aiming.
        let volume = ((x - left - 10.0) / (SLIDER_WIDTH - 20.0)).clamp(0.0, 1.0);
        let level = Level {
            volume,
            muted: false,
        };
        self.set_level(level, save);
    }

    /// The end of a movement on the slider.
    pub fn slid(&mut self) {
        if let Some(level) = self.card.as_ref().map(|card| card.level) {
            self.set_level(level, true);
        }
    }

    // Touch

    pub fn card_hit(&self, x: f32, y: f32) -> Option<Target> {
        let ([left, top, width, height], _) = self.card_place()?;
        let (x, y) = (x - left, y - top);
        if x < 0.0 || y < 0.0 || x >= width || y >= height {
            return Some(Target::Outside);
        }
        let inside = |hit: &&Hit| {
            x >= hit.x && x < hit.x + hit.w && y >= hit.y && y < hit.y + hit.h
        };
        let hit = self.hits[Host::Card as usize].iter().rev().find(inside);
        Some(hit.map_or(Target::Part(Part::Body), |hit| hit.target.clone()))
    }

    /// Follows the finger down. Upwards it hardly moves.
    pub fn pull_card(&mut self, dy: f32) {
        let Some(card) = &self.card else { return };
        let way = card.place(self).2;
        let dy = if dy < 0.0 {
            crate::anim::rubber_band(dy, 24.0)
        } else {
            dy
        };
        if let Some(card) = &mut self.card {
            card.open.hold(1.0 - dy / way);
        }
    }

    /// Lets go of the card with this speed, in pixels per second.
    pub fn drop_card(&mut self, speed: f32) {
        let Some(card) = &self.card else { return };
        let way = card.place(self).2;
        let height = card.height(self);
        if let Some(card) = &mut self.card {
            let moved = (1.0 - card.open.pos) * way;
            let close = if speed.abs() > 350.0 {
                speed > 0.0
            } else {
                moved > height * 0.3
            };
            card.open.target = if close { 0.0 } else { 1.0 };
            card.open.vel = -speed / way;
        }
    }

    pub fn card_tap(&mut self, part: Part, at: (f32, f32)) {
        let Some(card) = &mut self.card else { return };
        let app = card.app.clone();
        let id = app.id.clone();
        match part {
            Part::Body => {}
            Part::Slider => self.slide(at.0, true),
            Part::Mute => {
                let mut level = card.level;
                level.muted = !level.muted;
                self.set_level(level, true);
            }
            Part::Browser => {
                if let Some(browser) = card.browser.clone() {
                    let from_dock = card.dock.is_some();
                    self.open_card(browser, from_dock);
                }
            }
            Part::Quiet => {
                self.prefs.change(&id, |prefs| {
                    prefs.quiet = !prefs.quiet;
                    prefs.names = if prefs.quiet { app.own_names() } else { Vec::new() };
                });
                self.prefs.save();
            }
            Part::Home => {
                if self.config.is_favorite(&id) {
                    self.config.unpin(&id);
                } else if self.favorites.len() < self.max_favorites() {
                    self.pin(&id);
                }
                self.save();
                self.renew_tiles();
            }
            Part::Dock => {
                let keep = card.dock != Some(true);
                card.dock = Some(keep);
                keep_in_dock(&id, keep);
            }
            Part::Tile(i) => self.card_action(i),
            Part::Quit => {
                let close: Vec<_> = self.tasks.of(&app).map(Effect::Close).collect();
                self.effects.extend(close);
                self.close_card(false);
            }
            Part::Kill => {
                if card.armed.take().is_some() {
                    self.effects.push(Effect::Kill(app));
                    self.close_card(false);
                } else {
                    card.armed = Some(self.now);
                }
            }
        }
    }

    fn renew_tiles(&mut self) {
        let Some(card) = &self.card else { return };
        let from_dock = !card.tiles.iter().any(|tile| tile.action == MenuAction::Rename);
        let tiles = self.tiles(&card.app.clone(), from_dock);
        if let Some(card) = &mut self.card {
            card.tiles = tiles;
        }
    }

    fn card_action(&mut self, index: usize) {
        let Some(card) = &mut self.card else { return };
        if index >= card.tiles.len() {
            return;
        }
        let tile = card.tiles.remove(index);
        let app = card.app.clone();
        let renames = tile.action == MenuAction::Rename;
        self.close_card(false);
        // The menu does the work. For a new name it also has the field, which stays below the keyboard's reach.
        let host = if self.sheet_is_open() {
            Host::Sheet
        } else {
            Host::Home
        };
        let (width, _) = self.size;
        let mut open = Spring::new(0.0, 26.0, 0.9);
        open.target = f32::from(u8::from(renames));
        self.menu = Some(Menu {
            host,
            title: app.name.clone(),
            app: Some(app),
            items: vec![tile],
            rename: None,
            anchor: [width / 2.0 + 150.0, 120.0, 0.0, 0.0],
            open,
        });
        self.menu_action(0);
        if !renames {
            self.close_menu(true);
        }
        debug_assert!(!renames || self.focus == Focus::Rename);
    }
}

fn same(a: Level, b: Level) -> bool {
    a.muted == b.muted && (a.volume - b.volume).abs() < 0.005
}

// Drawing

pub fn scene(state: &mut State, res: &mut Resources) -> Scene {
    let Some(card) = &state.card else {
        return Scene::new();
    };
    let height = card.height(state).ceil();
    let mut painter = Painter::new(res, (WIDTH, height), 0.0, 0.0);
    let p = &mut painter;
    let theme = p.res.theme.clone();
    let glow = |part: Part| state.glow(Host::Card, &Target::Part(part));
    p.fill(0.0, 0.0, WIDTH, height, 30.0, theme.sheet);
    let handle = theme.on_sheet.fade(0.3);
    p.fill(WIDTH / 2.0 - 20.0, 10.0, 40.0, 4.0, 2.0, handle);

    // Who it is and how it is
    let app = &card.app;
    p.app_icon(app, PAD + 32.0, 62.0, 64.0, 1.0);
    let room = Some(WIDTH - PAD - 102.0);
    let name = style(23.0, 700, theme.on_sheet);
    p.text(&app.name, 102.0, 50.0, name, Align::Left, room);
    let quiet = style(15.0, 500, theme.on_sheet.fade(0.72));
    p.text(&status(card, state), 102.0, 77.0, quiet, Align::Left, room);

    let mut y = HEADER;
    if let Some(browser) = &card.browser {
        p.fill(PAD, y, INNER, SLIDER, 20.0, theme.card);
        let shine = theme.on_card.fade(glow(Part::Browser));
        p.fill(PAD, y, INNER, SLIDER, 20.0, shine);
        p.app_icon(browser, PAD + 32.0, y + SLIDER / 2.0, 34.0, 1.0);
        let room = Some(INNER - 100.0);
        let name = browser.name.clone();
        let title = style(17.0, 600, theme.on_card);
        let text = fl!("sound-shared", name = name.clone());
        p.text(&text, PAD + 62.0, y + 20.0, title, Align::Left, room);
        let more = style(14.0, 500, theme.on_card.fade(0.72));
        let text = fl!("sound-shared-open", name = name);
        p.text(&text, PAD + 62.0, y + 41.0, more, Align::Left, room);
        let x = WIDTH - PAD - 24.0;
        p.symbol(Symbol::Open, x, y + SLIDER / 2.0, 20.0, theme.on_card.fade(0.7));
        p.hit(PAD, y, INNER, SLIDER, Target::Part(Part::Browser));
    } else {
        slider(card, p, y, glow(Part::Mute));
    }
    y += SLIDER;
    if let Some(note) = card.note() {
        let small = style(14.0, 500, theme.on_sheet.fade(0.72));
        let room = Some(INNER - 8.0);
        p.text(&note, PAD + 4.0, y + NOTE - 9.0, small, Align::Left, room);
        y += NOTE;
    }
    y += 14.0;

    let switches = card.switches(state);
    let group = switches.len() as f32 * ROW;
    p.fill(PAD, y, INNER, group, 20.0, theme.card);
    for (i, (part, label, symbol, on)) in switches.into_iter().enumerate() {
        let middle = y + ROW / 2.0;
        if i > 0 {
            let line = theme.on_card.fade(0.1);
            p.fill(PAD + 54.0, y, INNER - 54.0, 1.0, 0.0, line);
        }
        let shine = theme.on_card.fade(glow(part));
        p.fill(PAD + 4.0, y + 3.0, INNER - 8.0, ROW - 6.0, 17.0, shine);
        let color = theme.on_card.fade(if on.is_some() { 1.0 } else { 0.45 });
        p.symbol(symbol, PAD + 28.0, middle, 21.0, color.fade(0.85));
        let text = style(17.0, 500, color);
        p.text(&label, PAD + 54.0, middle, text, Align::Left, Some(INNER - 130.0));
        if let Some(on) = on {
            crate::view::switch(p, WIDTH - PAD - 62.0, middle, on);
            p.hit(PAD, y, INNER, ROW, Target::Part(part));
        }
        y += ROW;
    }
    y += 12.0;

    let half = (INNER - GAP) / 2.0;
    let count = card.tiles.len();
    for (i, tile) in card.tiles.iter().enumerate() {
        let x = PAD + (i % 2) as f32 * (half + GAP);
        // The last one of an odd number is alone in its row.
        let width = if i + 1 == count && i % 2 == 0 { INNER } else { half };
        let part = Part::Tile(i);
        let color = theme.on_card;
        button(p, [x, y, width], tile.symbol, &tile.label, color, part, glow(part));
        if i % 2 == 1 || i + 1 == count {
            y += TILE + GAP;
        }
    }

    if card.has_end(state) {
        let windows = card.windows(state);
        let quit = windows > 0;
        // The processes of a web application are those of the whole browser.
        let kill = card.browser.is_none() && card.processes() > 0;
        let width = if quit && kill { half } else { INNER };
        if quit {
            let label = if windows > 1 { fl!("close-all") } else { fl!("quit") };
            let part = Part::Quit;
            button(p, [PAD, y, width], Symbol::Close, &label, theme.on_card, part, glow(part));
        }
        if kill {
            let part = Part::Kill;
            let x = WIDTH - PAD - width;
            if card.armed.is_some() {
                p.fill(x, y, width, TILE, 16.0, theme.danger);
                let text = style(16.0, 700, theme.sheet);
                let middle = (x + width / 2.0, y + TILE / 2.0);
                let label = fl!("force-quit-sure");
                p.text(&label, middle.0, middle.1, text, Align::Center, Some(width - 16.0));
                p.hit(x, y, width, TILE, Target::Part(part));
            } else {
                let label = fl!("force-quit");
                button(p, [x, y, width], Symbol::Power, &label, theme.danger, part, glow(part));
            }
        }
    }
    let Painter { scene, hits, .. } = painter;
    state.hits[Host::Card as usize] = hits;
    scene
}

fn status(card: &AppCard, state: &State) -> String {
    if let Some(browser) = &card.browser {
        return fl!("status-part", name = browser.name.clone());
    }
    let what = if card.plays {
        fl!("status-plays")
    } else if card.windows(state) > 0 {
        fl!("status-open")
    } else if card.processes() > 0 {
        fl!("status-background")
    } else {
        return fl!("status-off");
    };
    match card.running.as_ref().map(|running| running.memory >> 20) {
        Some(memory) if memory > 0 => {
            format!("{what} · {}", fl!("status-memory", megabytes = memory.to_string()))
        }
        _ => what,
    }
}

fn slider(card: &AppCard, p: &mut Painter<'_>, y: f32, glow: f32) {
    let theme = p.res.theme.clone();
    let Level { volume, muted } = card.level;
    let middle = y + SLIDER / 2.0;
    let (plate, ink) = if muted {
        (theme.accent, theme.on_accent)
    } else {
        (theme.card, theme.on_card)
    };
    p.fill(PAD, y, SLIDER, SLIDER, 20.0, plate);
    p.fill(PAD, y, SLIDER, SLIDER, 20.0, ink.fade(glow));
    let symbol = if muted || volume == 0.0 {
        Symbol::Muted
    } else {
        Symbol::Speaker
    };
    p.symbol(symbol, PAD + SLIDER / 2.0, middle, 26.0, ink);
    p.hit(PAD - 8.0, y - 4.0, SLIDER + 12.0, SLIDER + 8.0, Target::Part(Part::Mute));

    let percent = format!("{} %", (volume * 100.0).round());
    let label = style(17.0, 600, theme.on_card.fade(if muted { 0.5 } else { 0.9 }));
    let end = SLIDER_X + SLIDER_WIDTH - 18.0;
    p.fill(SLIDER_X, y, SLIDER_WIDTH, SLIDER, 20.0, theme.card);
    p.text(&percent, end, middle, label, Align::Right, None);
    // The filled part is cut out of a full one, so that its left end stays round.
    let filled = 10.0 + (SLIDER_WIDTH - 20.0) * volume;
    let filled = if volume <= 0.0 {
        0.0
    } else if volume >= 1.0 {
        SLIDER_WIDTH
    } else {
        filled
    };
    let color = theme.accent.fade(if muted { 0.35 } else { 1.0 });
    let on_fill = style(17.0, 600, theme.on_accent);
    p.clipped([SLIDER_X, y, filled, SLIDER], |p| {
        p.fill(SLIDER_X, y, SLIDER_WIDTH, SLIDER, 20.0, color);
        if !muted {
            p.text(&percent, end, middle, on_fill, Align::Right, None);
        }
    });
    if filled > 24.0 && volume < 1.0 {
        let grip = theme.on_accent.fade(if muted { 0.4 } else { 0.7 });
        p.fill(SLIDER_X + filled - 11.0, middle - 12.0, 4.0, 24.0, 2.0, grip);
    }
    p.hit(SLIDER_X, y - 4.0, SLIDER_WIDTH + 12.0, SLIDER + 8.0, Target::Part(Part::Slider));
}

fn button(
    p: &mut Painter<'_>,
    [x, y, width]: [f32; 3],
    symbol: Symbol,
    label: &str,
    color: crate::canvas::Color,
    part: Part,
    glow: f32,
) {
    let (plate, shine) = (p.res.theme.card, p.res.theme.on_card.fade(glow));
    p.fill(x, y, width, TILE, 16.0, plate);
    p.fill(x, y, width, TILE, 16.0, shine);
    let middle = y + TILE / 2.0;
    p.symbol(symbol, x + 27.0, middle, 20.0, color.fade(0.85));
    let text = style(16.0, 500, color);
    p.text(label, x + 48.0, middle, text, Align::Left, Some(width - 58.0));
    p.hit(x, y - 1.0, width, TILE + 2.0, Target::Part(part));
}
