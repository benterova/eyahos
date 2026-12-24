// SPDX-License-Identifier: GPL-3.0-only

//! A row of cards of which one is shown. A finger pulls the next one in from the side, and when something else changes
//! the card, it slides over by itself. Only the drawing moves: no layout and no new widgets are needed for a frame, and
//! without motion there are no frames.

use crate::gesture::{Input, SLOP, classify};
use cosmic::iced::core::{
    Background, Border, Clipboard, Color, Event, Layout, Length, Point, Rectangle, Renderer as _,
    Shell, Size, Vector, Widget, layout, mouse, renderer, touch,
    widget::{Operation, Tree, tree},
    window,
};
use cosmic::{Element, Renderer, Theme};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Space between two cards while they move.
const GAP: f32 = 12.0;
/// A finger that lets go after this distance turns to the next card, or after this part of the width.
const FAR: f32 = 120.0;
const FAR_PART: f32 = 0.25;
/// A shorter movement is enough if it is this fast, in logical pixels per second.
const FLICK: f32 = 300.0;
/// How far a single card can be pulled aside.
const RESISTANCE: f32 = 70.0;
/// A card that is this close to its place takes taps.
const CLOSE: f32 = 24.0;
/// The speed of the finger is that of its last movements.
const RECENT: Duration = Duration::from_millis(80);
const DOT: f32 = 8.0;
/// Height at the bottom of the cards that has to stay free for the dots.
pub const DOTS_HEIGHT: f32 = 20.0;
const MAX_DOTS: usize = 8;

/// The name of a card, and whether it only leaves: then no swipe leads to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    pub name: String,
    pub leaves: bool,
}

/// Where the cards are. Lengths are in cards. The shown card has the number 0, the next one 1, the one before -1.
#[derive(Debug, Default)]
struct Motion {
    names: Vec<Name>,
    current: usize,
    /// How far card 0 is from its place. Positive is to the right.
    pos: f32,
    vel: f32,
    /// Something else than the neighbour is at this place: the card from which it changed.
    other: Option<(i32, String)>,
    /// The step of the last frame, while it moves by itself.
    stepped: Option<Instant>,
    moving: bool,
}

/// Lets a value go further by less and less, up to `limit`.
fn resist(distance: f32, limit: f32) -> f32 {
    let way = distance.abs();
    (way * limit * 0.55 / (limit + 0.55 * way)).copysign(distance)
}

impl Motion {
    fn index(&self, name: &str) -> Option<usize> {
        self.names.iter().position(|card| card.name == name)
    }

    /// The cards to swipe through, in their order.
    fn circle(&self) -> Vec<usize> {
        (0..self.names.len())
            .filter(|at| !self.names[*at].leaves)
            .collect()
    }

    /// The card with this number.
    fn card(&self, number: i32) -> Option<usize> {
        if number == 0 {
            return Some(self.current).filter(|at| *at < self.names.len());
        }
        if let Some((at, name)) = &self.other
            && *at == number
        {
            return self.index(name);
        }
        let circle = self.circle();
        let at = circle.iter().position(|card| *card == self.current)?;
        let count = circle.len() as i32;
        (count > 1).then(|| circle[(at as i32 + number).rem_euclid(count) as usize])
    }

    /// The cards that are at least partly there, and how far they are from the middle.
    fn visible(&self) -> impl Iterator<Item = (usize, f32)> {
        let first = (-self.pos).floor() as i32;
        (first..=first + 1)
            .map(|number| (number, number as f32 + self.pos))
            .filter(|(_, at)| at.abs() < 0.999)
            .filter_map(|(number, at)| Some((self.card(number)?, at)))
    }

    fn resting(&self) -> bool {
        !self.moving && self.pos == 0.0
    }

    fn rest(&mut self) {
        (self.pos, self.vel) = (0.0, 0.0);
        self.moving = false;
        self.stepped = None;
        self.other = None;
    }

    /// The application says which cards there are and which one it shows. Returns by how many places everything moved,
    /// if it changed by itself.
    fn update(&mut self, names: Vec<Name>, current: usize, animate: bool) -> i32 {
        let old = self.names.get(self.current).map(|card| card.name.clone());
        let same = old.as_ref() == names.get(current).map(|card| &card.name);
        let before = std::mem::replace(&mut self.names, names);
        self.current = current;
        let Some(old) = old.filter(|_| !same) else {
            return 0;
        };
        if !animate || self.index(&old).is_none() {
            self.rest();
            return 0;
        }
        // It comes from the side on which a swipe finds it.
        let place = |name: &str| before.iter().position(|card| card.name == name);
        let new = &self.names[current].name;
        let last = before.len() - 1;
        let step = match (place(&old), place(new)) {
            (Some(from), Some(to)) if before.len() > 2 && from == 0 && to == last => -1,
            (Some(from), Some(to)) if before.len() > 2 && from == last && to == 0 => 1,
            (Some(from), Some(to)) if to < from => -1,
            _ => 1,
        };
        self.shift(step);
        self.other = Some((-step, old));
        self.go(0.0);
        step
    }

    /// Another card gets the number 0, and all stay where they are.
    fn shift(&mut self, step: i32) {
        self.pos += step as f32;
        if let Some((at, _)) = &mut self.other {
            *at -= step;
        }
    }

    /// The finger turned to the next card or the one before. Returns its name.
    fn turn(&mut self, step: i32) -> Option<String> {
        let card = self.card(step)?;
        let old = self.names.get(self.current)?.name.clone();
        self.shift(step);
        self.current = card;
        self.other = Some((-step, old));
        Some(self.names[card].name.clone())
    }

    /// Moves to the place on its own from here on.
    fn go(&mut self, speed: f32) {
        self.vel = speed.clamp(-12.0, 12.0);
        self.moving = true;
        self.stepped = None;
    }

    /// Advances to this time. The spring is solved exactly, so late frames do not change the way.
    fn step(&mut self, now: Instant, width: f32) {
        const OMEGA: f32 = 19.0;
        const ZETA: f32 = 0.92;
        if !self.moving {
            return;
        }
        let dt = self.stepped.map_or(1.0 / 60.0, |at| {
            now.saturating_duration_since(at).as_secs_f32().min(0.1)
        });
        self.stepped = Some(now);
        let damped = OMEGA * (1.0 - ZETA * ZETA).sqrt();
        let (x, v) = (self.pos, self.vel);
        let b = (v + ZETA * OMEGA * x) / damped;
        let decay = (-ZETA * OMEGA * dt).exp();
        let (sin, cos) = (damped * dt).sin_cos();
        self.pos = decay * (x * cos + b * sin);
        self.vel = -ZETA * OMEGA * self.pos + decay * damped * (b * cos - x * sin);
        // Less than half a pixel is no difference.
        let near = 0.5 / width.max(1.0);
        if self.pos.abs() < near && self.vel.abs() < near * OMEGA {
            self.rest();
        }
    }

    /// How strongly the dot of each card is lit, from 0 to 1.
    fn dots(&self) -> Vec<f32> {
        let circle = self.circle();
        let mut dots = vec![0.0; circle.len()];
        for (card, at) in self.visible() {
            if let Some(dot) = circle.iter().position(|other| *other == card) {
                dots[dot] = 1.0 - at.abs();
            }
        }
        dots
    }
}

/// What a finger wanted that moved by `dx` and let go with this speed, in pixels: 1 is the next card.
pub fn wanted(dx: f32, speed: f32, width: f32) -> i32 {
    let far = dx.abs() > FAR.min(FAR_PART * width);
    let step = if speed.abs() > FLICK {
        // Back again means that nothing was wanted.
        dx.abs() > SLOP && speed.signum() == dx.signum()
    } else {
        far
    };
    if step { -dx.signum() as i32 } else { 0 }
}

pub struct Finger {
    pub id: Option<touch::Finger>,
    pub start: Point,
    /// Where the card was when the finger took hold of it.
    pub from: f32,
    /// `None` until it is clear whether it goes sideways.
    pub sideways: Option<bool>,
    /// The card was still on its way, so this is no tap.
    caught: bool,
    recent: VecDeque<(Instant, f32)>,
}

impl Finger {
    pub fn new(id: Option<touch::Finger>, start: Point, from: f32, now: Instant) -> Self {
        Self {
            id,
            start,
            from,
            sideways: None,
            caught: false,
            recent: VecDeque::from([(now, start.x)]),
        }
    }

    /// How far it moved to the side.
    pub fn way(&self) -> f32 {
        self.recent
            .back()
            .map_or(0.0, |last| last.1 - self.start.x)
    }

    pub fn at(&mut self, now: Instant, x: f32) {
        self.recent.push_back((now, x));
        while self.recent.len() > 2 && now.duration_since(self.recent[0].0) > RECENT {
            self.recent.pop_front();
        }
    }

    /// In pixels per second. A finger that stopped before it was lifted has none.
    pub fn speed(&self, now: Instant) -> f32 {
        let (Some(first), Some(last)) = (self.recent.front(), self.recent.back()) else {
            return 0.0;
        };
        let time = last.0.duration_since(first.0).as_secs_f32();
        if time < 0.001 || now.duration_since(last.0) > RECENT {
            return 0.0;
        }
        (last.1 - first.1) / time
    }
}

#[derive(Default)]
struct State {
    motion: Motion,
    finger: Option<Finger>,
    /// Width of a card, from the last layout.
    width: f32,
}

pub struct Card<'a, Message> {
    pub name: Name,
    pub content: Element<'a, Message>,
    /// Height at the bottom that is not for swipes, because there is something else to drag.
    pub bar: f32,
}

pub struct Slide<'a, Message> {
    names: Vec<Name>,
    cards: Vec<Element<'a, Message>>,
    bars: Vec<f32>,
    current: usize,
    animate: bool,
    dot: fn(&Theme) -> Color,
    /// A finger begins to pull the card.
    on_grab: Message,
    /// Another card is to be shown.
    on_show: fn(String) -> Message,
}

pub fn slide<'a, Message>(
    cards: Vec<Card<'a, Message>>,
    current: usize,
    animate: bool,
    dot: fn(&Theme) -> Color,
    on_grab: Message,
    on_show: fn(String) -> Message,
) -> Slide<'a, Message> {
    let mut slide = Slide {
        names: Vec::with_capacity(cards.len()),
        cards: Vec::with_capacity(cards.len()),
        bars: Vec::with_capacity(cards.len()),
        current,
        animate,
        dot,
        on_grab,
        on_show,
    };
    for card in cards {
        slide.names.push(card.name);
        slide.cards.push(card.content);
        slide.bars.push(card.bar);
    }
    slide
}

impl<Message: Clone> Slide<'_, Message> {
    /// Handles a finger that pulls the cards. Returns whether the card must not see the event.
    fn pull(
        &self,
        state: &mut State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
        shell: &mut Shell<'_, Message>,
    ) -> Pull {
        let now = Instant::now();
        let stride = state.width + GAP;
        let State { motion, finger, .. } = state;
        match classify(event, cursor) {
            Input::Down(id, start) => {
                if finger.is_some() || !cursor.is_over(bounds) {
                    return Pull::No;
                }
                let bar = self.bars.get(motion.current).copied().unwrap_or_default();
                let caught = motion.pos.abs() * stride > CLOSE;
                if !caught && start.y > bounds.y + bounds.height - bar {
                    return Pull::No;
                }
                if caught {
                    motion.moving = false;
                }
                *finger = Some(Finger {
                    caught,
                    ..Finger::new(id, start, motion.pos, now)
                });
                if caught { Pull::Yes } else { Pull::No }
            }
            Input::Move(id, position) => {
                let Some(finger) = finger.as_mut().filter(|finger| finger.id == id) else {
                    return Pull::No;
                };
                let (dx, dy) = (position.x - finger.start.x, position.y - finger.start.y);
                let mut begins = false;
                if finger.sideways.is_none() && dx.abs().max(dy.abs()) > SLOP {
                    finger.sideways = Some(dx.abs() > dy.abs());
                    begins = dx.abs() > dy.abs();
                    if begins {
                        // The card follows from here, without a jump by the distance that it took to decide.
                        finger.from = motion.pos;
                        motion.moving = false;
                        if motion.circle().len() > 1 {
                            shell.publish(self.on_grab.clone());
                        }
                    }
                }
                finger.at(now, position.x);
                if finger.sideways != Some(true) {
                    return if finger.caught { Pull::Yes } else { Pull::No };
                }
                let way = dx - SLOP.copysign(dx).clamp(-dx.abs(), dx.abs());
                motion.pos = if motion.circle().len() > 1 {
                    (finger.from + way / stride).clamp(-1.9, 1.9)
                } else {
                    finger.from + resist(way, RESISTANCE) / stride
                };
                shell.request_redraw();
                if begins { Pull::Begins } else { Pull::Yes }
            }
            Input::End(id) => {
                let Some(finger) = finger.take_if(|finger| finger.id == id) else {
                    return Pull::No;
                };
                if finger.sideways != Some(true) {
                    if finger.caught {
                        // A tap on something that was still on its way: it hits what was below the finger.
                        let shift = Vector::new((motion.pos * stride).round(), 0.0);
                        motion.go(0.0);
                        shell.request_redraw();
                        let at = finger.start - shift;
                        let lifted = matches!(
                            event,
                            Event::Touch(touch::Event::FingerLifted { .. })
                                | Event::Mouse(mouse::Event::ButtonReleased(_))
                        );
                        if lifted && finger.sideways.is_none() && bounds.contains(at) {
                            return Pull::Tap(finger.id, at);
                        }
                        return Pull::Yes;
                    }
                    return Pull::No;
                }
                let lost = matches!(
                    event,
                    Event::Touch(touch::Event::FingerLost { .. })
                        | Event::Mouse(mouse::Event::CursorLeft)
                );
                let speed = if lost { 0.0 } else { finger.speed(now) };
                let step = if lost {
                    0
                } else {
                    wanted(finger.way(), speed, state.width)
                };
                if step != 0
                    && let Some(name) = motion.turn(step)
                {
                    shell.publish((self.on_show)(name));
                }
                motion.go(speed / stride);
                if !self.animate {
                    motion.rest();
                }
                shell.request_redraw();
                Pull::Yes
            }
            Input::Other => Pull::No,
        }
    }
}

enum Pull {
    No,
    /// The finger just began to pull. The card has to forget it.
    Begins,
    /// The card gets a whole tap at this place.
    Tap(Option<touch::Finger>, Point),
    Yes,
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for Slide<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        let mut state = State::default();
        state.motion.update(self.names.clone(), self.current, false);
        tree::State::new(state)
    }

    fn children(&self) -> Vec<Tree> {
        self.cards.iter().map(Tree::new).collect()
    }

    fn diff(&mut self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<State>();
        // What a button or a slider remembers stays with its card.
        if state.motion.names != self.names {
            let mut old: Vec<_> = std::mem::take(&mut tree.children)
                .into_iter()
                .map(Some)
                .collect();
            for (name, card) in self.names.iter().zip(&self.cards) {
                let known = state
                    .motion
                    .index(&name.name)
                    .and_then(|at| old.get_mut(at)?.take());
                tree.children.push(known.unwrap_or_else(|| Tree::new(card)));
            }
        }
        tree.diff_children(&mut self.cards);
        let state = tree.state.downcast_mut::<State>();
        let step = state
            .motion
            .update(self.names.clone(), self.current, self.animate);
        if let Some(finger) = &mut state.finger {
            finger.from += step as f32;
        }
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let mut place = |limits: &layout::Limits| -> Vec<layout::Node> {
            self.cards
                .iter_mut()
                .zip(&mut tree.children)
                .map(|(card, tree)| card.as_widget_mut().layout(tree, renderer, limits))
                .collect()
        };
        let mut nodes = place(limits);
        // All are as high as the highest one, so that nothing below them jumps.
        let height = nodes
            .iter()
            .zip(&self.names)
            .filter(|(_, name)| !name.leaves)
            .map(|(node, _)| node.size().height)
            .fold(0.0, f32::max);
        if nodes.iter().any(|node| node.size().height < height) {
            nodes = place(&limits.min_height(height));
        }
        let size = Size::new(limits.max().width, height);
        tree.state.downcast_mut::<State>().width = size.width;
        layout::Node::with_children(size, nodes)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let at = tree.state.downcast_ref::<State>().motion.current;
        if let (Some(card), Some(layout)) = (self.cards.get_mut(at), layout.children().nth(at)) {
            card.as_widget_mut()
                .operate(&mut tree.children[at], layout, renderer, operation);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let frame = if let Event::Window(window::Event::RedrawRequested(now)) = event {
            state.motion.step(*now, state.width);
            if state.motion.moving {
                shell.request_redraw();
            }
            true
        } else {
            false
        };
        let at = state.motion.current;
        let pull = self.pull(state, event, layout.bounds(), cursor, shell);

        let mut forward = |at: usize, event: &Event, cursor, shell: &mut Shell<'_, Message>| {
            if let (Some(card), Some(layout)) = (self.cards.get_mut(at), layout.children().nth(at))
            {
                card.as_widget_mut().update(
                    &mut tree.children[at],
                    event,
                    layout,
                    cursor,
                    renderer,
                    clipboard,
                    shell,
                    viewport,
                );
            }
        };
        match pull {
            Pull::No if frame => {
                for card in 0..self.names.len() {
                    let cursor = if card == at {
                        cursor
                    } else {
                        mouse::Cursor::Unavailable
                    };
                    forward(card, event, cursor, shell);
                }
            }
            Pull::No => forward(at, event, cursor, shell),
            Pull::Begins => {
                let id = match event {
                    Event::Touch(touch::Event::FingerMoved { id, .. }) => *id,
                    _ => touch::Finger(0),
                };
                let position = Point::ORIGIN;
                let lost = Event::Touch(touch::Event::FingerLost { id, position });
                forward(at, &lost, cursor, shell);
                if matches!(event, Event::Mouse(_)) {
                    forward(at, &Event::Mouse(mouse::Event::CursorLeft), cursor, shell);
                }
                shell.capture_event();
            }
            Pull::Tap(id, position) => {
                let cursor = mouse::Cursor::Available(position);
                let left = mouse::Button::Left;
                let events = match id {
                    Some(id) => [
                        Event::Touch(touch::Event::FingerPressed { id, position }),
                        Event::Touch(touch::Event::FingerLifted { id, position }),
                    ],
                    None => [
                        Event::Mouse(mouse::Event::ButtonPressed(left)),
                        Event::Mouse(mouse::Event::ButtonReleased(left)),
                    ],
                };
                for event in &events {
                    forward(at, event, cursor, shell);
                }
                shell.capture_event();
            }
            Pull::Yes => shell.capture_event(),
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let at = tree.state.downcast_ref::<State>().motion.current;
        match (self.cards.get(at), layout.children().nth(at)) {
            (Some(card), Some(layout)) => card.as_widget().mouse_interaction(
                &tree.children[at],
                layout,
                cursor,
                viewport,
                renderer,
            ),
            _ => mouse::Interaction::default(),
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let motion = &tree.state.downcast_ref::<State>().motion;
        let bounds = layout.bounds();
        let card = |renderer: &mut Renderer, at: usize, cursor, viewport: &Rectangle| {
            if let (Some(card), Some(layout)) = (self.cards.get(at), layout.children().nth(at)) {
                card.as_widget().draw(
                    &tree.children[at],
                    renderer,
                    theme,
                    style,
                    layout,
                    cursor,
                    viewport,
                );
            }
        };
        if motion.resting() {
            card(renderer, motion.current, cursor, viewport);
            self.draw_dots(renderer, theme, bounds, motion);
            return;
        }
        renderer.with_layer(bounds, |renderer| {
            for (at, place) in motion.visible() {
                let shift = Vector::new((place * (bounds.width + GAP)).round(), 0.0);
                renderer.with_translation(shift, |renderer| {
                    card(renderer, at, mouse::Cursor::Unavailable, &(bounds - shift));
                });
            }
            self.draw_dots(renderer, theme, bounds, motion);
        });
    }
}

impl<Message> Slide<'_, Message> {
    /// Which of several cards is shown. The dots stay where they are, the light goes from one to the other.
    fn draw_dots(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        bounds: Rectangle,
        motion: &Motion,
    ) {
        let dots = motion.dots();
        if dots.len() < 2 {
            return;
        }
        let count = dots.len().min(MAX_DOTS);
        let left = bounds.center_x() - (count as f32 * 2.0 - 1.0) * DOT / 2.0;
        for (i, light) in dots.into_iter().take(count).enumerate() {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: Rectangle {
                        x: left + i as f32 * 2.0 * DOT,
                        y: bounds.y + bounds.height - DOTS_HEIGHT,
                        width: DOT,
                        height: DOT,
                    },
                    border: Border {
                        radius: (DOT / 2.0).into(),
                        ..Border::default()
                    },
                    ..renderer::Quad::default()
                },
                Background::Color((self.dot)(theme).scale_alpha(0.3 + 0.6 * light)),
            );
        }
    }
}

impl<'a, Message: Clone + 'a> From<Slide<'a, Message>> for Element<'a, Message> {
    fn from(slide: Slide<'a, Message>) -> Self {
        Element::new(slide)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(names: &[&str]) -> Vec<Name> {
        let name = |name: &&str| Name {
            name: name.trim_start_matches('-').into(),
            leaves: name.starts_with('-'),
        };
        names.iter().map(name).collect()
    }

    fn motion(cards: &[&str], current: usize) -> Motion {
        let mut motion = Motion::default();
        motion.update(names(cards), current, false);
        motion
    }

    /// Names and places of what is on the screen, from left to right.
    fn seen(motion: &Motion) -> Vec<(String, f32)> {
        let round = |at: f32| (at * 100.0).round() / 100.0;
        let mut seen: Vec<_> = motion
            .visible()
            .map(|(card, at)| (motion.names[card].name.clone(), round(at)))
            .collect();
        seen.sort_by(|a, b| a.1.total_cmp(&b.1));
        seen
    }

    fn at(list: &[(&str, f32)]) -> Vec<(String, f32)> {
        list.iter()
            .map(|(name, at)| ((*name).into(), *at))
            .collect()
    }

    /// Runs until nothing moves and returns the time that it takes in milliseconds.
    fn finish(motion: &mut Motion) -> u64 {
        let start = Instant::now();
        for i in 1..500 {
            motion.step(start + Duration::from_millis(i * 11), 560.0);
            if motion.resting() {
                return i * 11;
            }
        }
        panic!("it never rests");
    }

    #[test]
    fn a_swipe_turns_and_nothing_jumps() {
        let mut motion = motion(&["a", "b", "c"], 0);
        motion.pos = -0.4;
        assert_eq!(seen(&motion), at(&[("a", -0.4), ("b", 0.6)]));
        assert_eq!(motion.turn(1).as_deref(), Some("b"));
        assert_eq!(seen(&motion), at(&[("a", -0.4), ("b", 0.6)]));
        // The application follows, which changes nothing.
        assert_eq!(motion.update(names(&["a", "b", "c"]), 1, true), 0);
        assert_eq!(seen(&motion), at(&[("a", -0.4), ("b", 0.6)]));
        motion.go(-2.0);
        let time = finish(&mut motion);
        assert!((150..600).contains(&time), "{time}");
        assert_eq!(seen(&motion), at(&[("b", 0.0)]));
    }

    #[test]
    fn a_second_swipe_on_the_way() {
        for cards in [&["a", "b"][..], &["a", "b", "c"]] {
            let mut motion = motion(cards, 0);
            motion.pos = -0.3;
            motion.turn(1);
            // The finger takes hold of it here.
            motion.pos = 0.5;
            assert_eq!(seen(&motion), at(&[("a", -0.5), ("b", 0.5)]));
            motion.pos = 0.4;
            let third = motion.turn(1).unwrap();
            assert_eq!(third, if cards.len() == 2 { "a" } else { "c" });
            assert_eq!(seen(&motion), at(&[("a", -0.6), ("b", 0.4)]));
            motion.go(-3.0);
            finish(&mut motion);
            assert_eq!(seen(&motion), at(&[(&third, 0.0)]));
        }
    }

    #[test]
    fn swipes_go_round() {
        let mut motion = motion(&["a", "b", "c"], 0);
        assert_eq!(motion.turn(-1).as_deref(), Some("c"));
        motion.rest();
        assert_eq!(motion.turn(1).as_deref(), Some("a"));
        let mut alone = super::tests::motion(&["a"], 0);
        assert_eq!(alone.turn(1), None);
        alone.pos = -0.1;
        assert_eq!(seen(&alone), at(&[("a", -0.1)]));
    }

    #[test]
    fn another_player_slides_in_by_itself() {
        // A new one is the last one and comes from the right.
        let mut motion = motion(&["a"], 0);
        assert_eq!(motion.update(names(&["a", "b"]), 1, true), 1);
        assert_eq!(seen(&motion), at(&[("a", 0.0)]));
        assert!(!motion.resting());
        motion.pos = 0.5;
        assert_eq!(seen(&motion), at(&[("a", -0.5), ("b", 0.5)]));
        finish(&mut motion);
        assert_eq!(motion.update(names(&["a", "b"]), 0, true), -1);
        finish(&mut motion);
        // Two places further: the ones between do not show.
        motion.update(names(&["a", "b", "c", "d"]), 0, true);
        motion.update(names(&["a", "b", "c", "d"]), 2, true);
        motion.pos = 0.5;
        assert_eq!(seen(&motion), at(&[("a", -0.5), ("c", 0.5)]));
    }

    #[test]
    fn a_player_that_is_gone_leaves_and_does_not_come_back() {
        let mut motion = motion(&["a", "b"], 0);
        motion.update(names(&["b", "-a"]), 0, true);
        motion.pos = 0.5;
        assert_eq!(seen(&motion), at(&[("a", -0.5), ("b", 0.5)]));
        assert_eq!(motion.dots(), [0.5]);
        finish(&mut motion);
        assert_eq!(motion.turn(1), None);
        // Without a card for it there is nothing to show.
        motion.update(names(&["c"]), 0, true);
        assert!(motion.resting());
    }

    #[test]
    fn without_animation_it_changes_at_once() {
        let mut motion = motion(&["a", "b"], 0);
        motion.update(names(&["a", "b"]), 1, false);
        assert!(motion.resting());
        assert_eq!(seen(&motion), at(&[("b", 0.0)]));
    }

    #[test]
    fn the_light_goes_from_dot_to_dot() {
        let mut motion = motion(&["a", "b", "c"], 0);
        assert_eq!(motion.dots(), [1.0, 0.0, 0.0]);
        motion.pos = -0.25;
        assert_eq!(motion.dots(), [0.75, 0.25, 0.0]);
        motion.pos = 0.25;
        assert_eq!(motion.dots(), [0.75, 0.0, 0.25]);
    }

    #[test]
    fn what_a_finger_wants() {
        let wanted = |dx, speed| wanted(dx, speed, 560.0);
        assert_eq!(wanted(-200.0, 0.0), 1);
        assert_eq!(wanted(200.0, 100.0), -1);
        assert_eq!(wanted(-60.0, -800.0), 1);
        // Too short, or back again.
        assert_eq!(wanted(-60.0, -100.0), 0);
        assert_eq!(wanted(-200.0, 700.0), 0);
        assert_eq!(wanted(5.0, 900.0), 0);
    }

    #[test]
    fn a_single_card_resists() {
        assert!(resist(50.0, 70.0) < 25.0);
        assert!(resist(-900.0, 70.0) > -70.0 && resist(-900.0, 70.0) < -50.0);
        assert_eq!(resist(0.0, 70.0), 0.0);
    }
}
