// SPDX-License-Identifier: GPL-3.0-only

//! A list of cards that a finger throws out to either side. The card follows the finger, leaves with its speed, and the
//! cards below close the gap. A card that goes for another reason leaves in the same way. Without motion there are no
//! frames.

use crate::gesture::{Input, SLOP, classify};
use crate::slide::{Finger, wanted};
use cosmic::iced::core::{
    Clipboard, Event, Layout, Length, Point, Rectangle, Renderer as _, Shell, Size, Vector, Widget,
    layout, mouse, renderer, touch,
    widget::{Operation, Tree, tree},
    window,
};
use cosmic::{Element, Renderer, Theme};
use std::time::{Duration, Instant};

/// Space between two cards.
const GAP: f32 = 12.0;
/// The speed at which a card leaves, in logical pixels per second. A faster finger makes it faster.
const LEAVE: f32 = 2400.0;
const FASTEST: f32 = 6000.0;
/// How quickly a card gets to that speed, in seconds.
const PICK_UP: f32 = 0.05;
/// The cards below follow once this part of the card is out.
const FOLLOW: f32 = 0.35;
/// How long they take to close the gap.
const CLOSE_GAP: f32 = 0.22;
/// If several leave together, they start one after the other. Those further down are not on the screen.
const STAGGER: f32 = 0.035;
const STAGGERED: usize = 8;

/// Where one card is.
#[derive(Debug, Clone, PartialEq)]
struct Card {
    id: u32,
    /// How far it is from its place, in pixels. Positive is to the right.
    pos: f32,
    vel: f32,
    /// The side to which it leaves, 1 or -1.
    leaves: Option<f32>,
    /// Seconds until it starts to leave.
    wait: f32,
    /// How far the gap is closed, from 0 to 1, as time and not as distance.
    closed: f32,
    /// The application knows that it is out.
    told: bool,
}

impl Card {
    fn new(id: u32) -> Self {
        Self {
            id,
            pos: 0.0,
            vel: 0.0,
            leaves: None,
            wait: 0.0,
            closed: 0.0,
            told: false,
        }
    }

    /// The part of its height that it still takes up.
    fn room(&self) -> f32 {
        (1.0 - self.closed).powi(3)
    }

    fn resting(&self) -> bool {
        self.pos == 0.0 && self.leaves.is_none()
    }

    fn is_out(&self, width: f32) -> bool {
        self.leaves.is_some() && self.pos.abs() >= width + GAP
    }

    fn leave(&mut self, side: f32, speed: f32) {
        self.leaves = Some(side);
        self.vel = speed;
    }

    /// Advances by `dt` seconds.
    fn step(&mut self, dt: f32, width: f32, close_gap: bool) {
        let Some(side) = self.leaves else {
            return self.spring(dt);
        };
        if self.wait > 0.0 {
            self.wait -= dt;
            return;
        }
        if !self.is_out(width) {
            let speed = (side * self.vel).clamp(LEAVE, FASTEST);
            self.vel += (side * speed - self.vel) * (1.0 - (-dt / PICK_UP).exp());
            self.pos += self.vel * dt;
        }
        if close_gap && self.pos.abs() > FOLLOW * width {
            self.closed = (self.closed + dt / CLOSE_GAP).min(1.0);
        }
    }

    /// Back to its place. The spring does not swing over, and it is solved exactly, so late frames do not matter.
    fn spring(&mut self, dt: f32) {
        const OMEGA: f32 = 22.0;
        let b = self.vel + OMEGA * self.pos;
        let decay = (-OMEGA * dt).exp();
        self.pos = (self.pos + b * dt) * decay;
        self.vel = b * decay - OMEGA * self.pos;
        if self.pos.abs() < 0.5 && self.vel.abs() < 0.5 * OMEGA {
            (self.pos, self.vel) = (0.0, 0.0);
        }
    }
}

#[derive(Default)]
struct Motion {
    cards: Vec<Card>,
    /// The time of the last frame, while something moves.
    stepped: Option<Instant>,
}

impl Motion {
    /// The application says which cards there are, and which of them leave.
    fn update(&mut self, now: &[(u32, bool)]) {
        let mut old = std::mem::take(&mut self.cards);
        let mut started = 0;
        self.cards = now
            .iter()
            .map(|&(id, leaves)| {
                let mut card = old
                    .iter()
                    .position(|card| card.id == id)
                    .map_or_else(|| Card::new(id), |at| old.swap_remove(at));
                if leaves && card.leaves.is_none() {
                    card.leave(1.0, 0.0);
                    card.wait = STAGGER * started.min(STAGGERED) as f32;
                    started += 1;
                } else if !leaves && card.told {
                    // There is a new one with the same number.
                    card = Card::new(id);
                }
                card
            })
            .collect();
    }

    fn moving(&self, held: Option<u32>) -> bool {
        self.cards
            .iter()
            .any(|card| !card.resting() && !card.told && Some(card.id) != held)
    }

    /// Advances to this time, except the card that a finger holds. Returns whether the cards need new places, and
    /// which cards are out.
    fn step(&mut self, now: Instant, width: f32, held: Option<u32>) -> (bool, Vec<u32>) {
        if !self.moving(held) {
            self.stepped = None;
            return (false, Vec::new());
        }
        let dt = self.stepped.map_or(1.0 / 90.0, |at| {
            now.saturating_duration_since(at)
                .min(Duration::from_millis(100))
                .as_secs_f32()
        });
        self.stepped = Some(now);
        // There is no gap to close if nothing stays.
        let close_gap = self.cards.iter().any(|card| card.leaves.is_none());
        let mut placed = false;
        let mut out = Vec::new();
        for card in &mut self.cards {
            if Some(card.id) == held || card.told {
                continue;
            }
            let closed = card.closed;
            card.step(dt, width, close_gap);
            placed |= card.closed != closed;
            if card.is_out(width) && (card.closed == 1.0 || !close_gap) {
                card.told = true;
                out.push(card.id);
            }
        }
        (placed, out)
    }
}

#[derive(Default)]
struct State {
    motion: Motion,
    finger: Option<(u32, Finger)>,
    /// The cards as they were laid out, and for which width. Closing a gap needs only new places.
    nodes: Option<(f32, Vec<layout::Node>)>,
    width: f32,
}

pub struct Dismiss<'a, Message> {
    ids: Vec<(u32, bool)>,
    cards: Vec<Element<'a, Message>>,
    animate: bool,
    /// The user threw this card out.
    on_dismiss: fn(u32) -> Message,
    /// The card has left the screen.
    on_gone: fn(u32) -> Message,
}

/// The cards with their numbers, and whether they are to leave.
pub fn dismiss<'a, Message>(
    cards: impl IntoIterator<Item = (u32, bool, Element<'a, Message>)>,
    animate: bool,
    on_dismiss: fn(u32) -> Message,
    on_gone: fn(u32) -> Message,
) -> Dismiss<'a, Message> {
    let (ids, cards) = cards
        .into_iter()
        .map(|(id, leaves, card)| ((id, leaves), card))
        .unzip();
    Dismiss {
        ids,
        cards,
        animate,
        on_dismiss,
        on_gone,
    }
}

enum Pull {
    No,
    /// The finger just began to pull this card. The card has to forget it.
    Begins(usize),
    Yes,
}

impl<Message: Clone> Dismiss<'_, Message> {
    fn pull(
        &self,
        state: &mut State,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        shell: &mut Shell<'_, Message>,
    ) -> Pull {
        let now = Instant::now();
        let State {
            motion,
            finger,
            width,
            ..
        } = state;
        match classify(event, cursor) {
            Input::Down(id, start) => {
                if finger.take().is_some() {
                    // A second finger ends the gesture, and the card returns.
                    shell.request_redraw();
                } else if let Some(at) = layout.children().position(|card| cursor.is_over(card.bounds()))
                    && let Some(card) = motion.cards.get(at).filter(|card| card.leaves.is_none())
                {
                    *finger = Some((card.id, Finger::new(id, start, card.pos, now)));
                }
                Pull::No
            }
            Input::Move(id, position) => {
                let Some((number, finger)) = finger.as_mut().filter(|(_, finger)| finger.id == id)
                else {
                    return Pull::No;
                };
                let Some(at) = motion.cards.iter().position(|card| card.id == *number) else {
                    return Pull::No;
                };
                let card = &mut motion.cards[at];
                if card.leaves.is_some() {
                    return Pull::No;
                }
                let (dx, dy) = (position.x - finger.start.x, position.y - finger.start.y);
                let mut begins = false;
                if finger.sideways.is_none() && dx.abs().max(dy.abs()) > SLOP {
                    begins = dx.abs() > dy.abs();
                    finger.sideways = Some(begins);
                    finger.from = card.pos;
                }
                finger.at(now, position.x);
                if finger.sideways != Some(true) {
                    return Pull::No;
                }
                // It follows from here, without a jump by the distance that it took to decide.
                card.pos = finger.from + dx - SLOP.copysign(dx).clamp(-dx.abs(), dx.abs());
                card.vel = 0.0;
                shell.request_redraw();
                if begins { Pull::Begins(at) } else { Pull::Yes }
            }
            Input::End(id) => {
                let Some((number, finger)) = finger.take_if(|(_, finger)| finger.id == id) else {
                    return Pull::No;
                };
                if finger.sideways != Some(true) {
                    return Pull::No;
                }
                // A list that scrolls reports each lifted finger as lost, so only the mouse can get lost here.
                let lost = matches!(event, Event::Mouse(mouse::Event::CursorLeft));
                let speed = if lost { 0.0 } else { finger.speed(now) };
                if let Some(card) = motion.cards.iter_mut().find(|card| card.id == number)
                    && card.leaves.is_none()
                {
                    let step = if lost {
                        0
                    } else {
                        wanted(finger.way(), speed, *width)
                    };
                    if step != 0 {
                        if self.animate {
                            card.leave(-step as f32, speed);
                        }
                        shell.publish((self.on_dismiss)(number));
                    } else {
                        card.vel = speed;
                        if !self.animate {
                            (card.pos, card.vel) = (0.0, 0.0);
                        }
                    }
                }
                shell.request_redraw();
                Pull::Yes
            }
            Input::Other => Pull::No,
        }
    }
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for Dismiss<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        let mut state = State::default();
        state.motion.update(&self.ids);
        tree::State::new(state)
    }

    fn children(&self) -> Vec<Tree> {
        self.cards.iter().map(Tree::new).collect()
    }

    fn diff(&mut self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<State>();
        state.nodes = None;
        // What a button remembers stays with its card.
        if !state.motion.cards.iter().map(|card| card.id).eq(self.ids.iter().map(|id| id.0)) {
            let mut old: Vec<_> = std::mem::take(&mut tree.children)
                .into_iter()
                .map(Some)
                .collect();
            for ((id, _), card) in self.ids.iter().zip(&self.cards) {
                let known = state
                    .motion
                    .cards
                    .iter()
                    .position(|card| card.id == *id)
                    .and_then(|at| old.get_mut(at)?.take());
                tree.children.push(known.unwrap_or_else(|| Tree::new(card)));
            }
        }
        tree.diff_children(&mut self.cards);
        let state = tree.state.downcast_mut::<State>();
        state.motion.update(&self.ids);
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
        let width = limits.max().width;
        let Tree {
            state, children, ..
        } = tree;
        let state = state.downcast_mut::<State>();
        state.width = width;
        if state.nodes.as_ref().is_none_or(|(old, _)| *old != width) {
            let limits = limits.min_height(0.0);
            let nodes = self
                .cards
                .iter_mut()
                .zip(children)
                .map(|(card, tree)| card.as_widget_mut().layout(tree, renderer, &limits))
                .collect();
            state.nodes = Some((width, nodes));
        }
        let nodes = state.nodes.as_ref().map_or(&[][..], |(_, nodes)| nodes);
        let mut y = 0.0;
        let nodes = nodes
            .iter()
            .zip(&state.motion.cards)
            .map(|(node, card)| {
                let placed = node.clone().move_to(Point::new(0.0, y));
                y += (node.size().height + GAP) * card.room();
                placed
            })
            .collect();
        layout::Node::with_children(Size::new(width, (y - GAP).max(0.0)), nodes)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        for ((card, tree), layout) in self
            .cards
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            card.as_widget_mut()
                .operate(tree, layout, renderer, operation);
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
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            let held = state
                .finger
                .as_ref()
                .filter(|(_, finger)| finger.sideways == Some(true))
                .map(|(id, _)| *id);
            let (placed, out) = state.motion.step(*now, state.width, held);
            for id in out {
                shell.publish((self.on_gone)(id));
            }
            if placed {
                shell.invalidate_layout();
            }
            if state.motion.moving(held) {
                shell.request_redraw();
            }
        }
        let pull = self.pull(state, event, layout, cursor, shell);
        if matches!(pull, Pull::Yes) {
            shell.capture_event();
            return;
        }
        let frame = matches!(event, Event::Window(_));
        let lost = match event {
            Event::Touch(touch::Event::FingerMoved { id, position }) => {
                Event::Touch(touch::Event::FingerLost {
                    id: *id,
                    position: *position,
                })
            }
            _ => Event::Mouse(mouse::Event::CursorLeft),
        };
        for (at, ((card, tree), layout)) in self
            .cards
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
            .enumerate()
        {
            let event = match pull {
                Pull::Begins(pulled) if pulled == at => &lost,
                Pull::Begins(_) => continue,
                _ => event,
            };
            // A card on its way out takes no more taps.
            if state.motion.cards[at].leaves.is_some() && !frame {
                continue;
            }
            card.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
        }
        if matches!(pull, Pull::Begins(_)) {
            shell.capture_event();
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
        self.cards
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|((card, tree), layout)| {
                card.as_widget()
                    .mouse_interaction(tree, layout, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or_default()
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
        // The ones that leave are below the others.
        for below in [true, false] {
            for (((card, tree), layout), place) in self
                .cards
                .iter()
                .zip(&tree.children)
                .zip(layout.children())
                .zip(&motion.cards)
            {
                if place.leaves.is_some() != below {
                    continue;
                }
                let shift = Vector::new(place.pos.round(), 0.0);
                if !(layout.bounds() + shift).intersects(viewport) {
                    continue;
                }
                let draw = |renderer: &mut Renderer, cursor, viewport: &Rectangle| {
                    card.as_widget()
                        .draw(tree, renderer, theme, style, layout, cursor, viewport);
                };
                if place.resting() {
                    draw(renderer, cursor, viewport);
                } else {
                    // Its own layer, so that no text of it lies above the cards that close the gap.
                    renderer.with_layer(*viewport, |renderer| {
                        renderer.with_translation(shift, |renderer| {
                            draw(renderer, mouse::Cursor::Unavailable, &(*viewport - shift));
                        });
                    });
                }
            }
        }
    }
}

impl<'a, Message: Clone + 'a> From<Dismiss<'a, Message>> for Element<'a, Message> {
    fn from(list: Dismiss<'a, Message>) -> Self {
        Element::new(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: f32 = 560.0;

    fn motion(ids: &[u32]) -> Motion {
        let mut motion = Motion::default();
        motion.update(&ids.iter().map(|id| (*id, false)).collect::<Vec<_>>());
        motion
    }

    /// Runs until nothing moves. Returns the time in milliseconds and which cards went, in their order.
    fn finish(motion: &mut Motion) -> (u64, Vec<u32>) {
        let start = Instant::now();
        let mut gone = Vec::new();
        for i in 1..200 {
            let rooms: Vec<_> = motion.cards.iter().map(Card::room).collect();
            gone.extend(motion.step(start + Duration::from_millis(i * 11), WIDTH, None).1);
            assert!(motion.cards.iter().zip(rooms).all(|(card, old)| card.room() <= old));
            if !motion.moving(None) {
                return (i * 11, gone);
            }
        }
        panic!("it never rests");
    }

    #[test]
    fn a_thrown_card_leaves_and_the_gap_closes() {
        for side in [1.0, -1.0] {
            let mut motion = motion(&[3, 2, 1]);
            motion.cards[1].pos = 130.0 * side;
            motion.cards[1].leave(side, 900.0 * side);
            let (time, gone) = finish(&mut motion);
            assert_eq!(gone, [2]);
            assert!((200..500).contains(&time), "{time} ms");
            assert!(motion.cards[1].pos * side > WIDTH);
            assert_eq!(motion.cards[1].room(), 0.0);
            assert!(motion.cards[0].resting() && motion.cards[2].resting());
            motion.update(&[(3, false), (1, false)]);
            assert_eq!(motion.cards, [Card::new(3), Card::new(1)]);
        }
    }

    #[test]
    fn a_card_that_was_let_go_returns() {
        let mut motion = motion(&[1]);
        motion.cards[0].pos = -70.0;
        let (time, gone) = finish(&mut motion);
        assert!(time < 500 && gone.is_empty());
        assert_eq!(motion.cards, [Card::new(1)]);
    }

    #[test]
    fn the_application_removes_all() {
        let mut motion = motion(&[3, 2, 1]);
        motion.update(&[(3, true), (2, true), (1, true)]);
        let (time, gone) = finish(&mut motion);
        assert_eq!(gone, [3, 2, 1]);
        assert!(time < 600, "{time} ms");
        // Nothing stays that could close the gaps.
        assert!(motion.cards.iter().all(|card| card.room() == 1.0));
    }

    #[test]
    fn a_thrown_card_keeps_its_way_when_the_application_answers() {
        let mut motion = motion(&[2, 1]);
        motion.cards[0].pos = -200.0;
        motion.cards[0].leave(-1.0, -1500.0);
        let before = motion.cards.clone();
        motion.update(&[(2, true), (1, false)]);
        assert_eq!(motion.cards, before);
    }

    #[test]
    fn the_same_number_comes_again() {
        let mut motion = motion(&[2, 1]);
        motion.update(&[(2, true), (1, false)]);
        finish(&mut motion);
        motion.update(&[(2, false), (1, false)]);
        assert_eq!(motion.cards, [Card::new(2), Card::new(1)]);
    }

    #[test]
    fn a_held_card_stays_with_the_finger() {
        let mut motion = motion(&[2, 1]);
        motion.cards[0].pos = 90.0;
        assert!(!motion.moving(Some(2)));
        motion.step(Instant::now(), WIDTH, Some(2));
        assert_eq!(motion.cards[0].pos, 90.0);
    }
}
