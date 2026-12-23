// SPDX-License-Identifier: GPL-3.0-only

//! Touch gestures around a normal widget: long press, swipe up and swipe sideways.
//!
//! The content handles taps itself. Once a gesture is recognized, the content is told that the finger was lost, so a
//! button under the finger does not fire as well. A mouse can do the same: a drag, or a right click for a long press.

use cosmic::iced::core::{
    Clipboard, Event, Layout, Length, Point, Rectangle, Renderer as _, Shell, Size, Transformation,
    Vector, Widget, layout, mouse, overlay, renderer, touch,
    widget::{Operation, Tree, tree},
    window,
};
use cosmic::{Element, Renderer, Theme};
use std::time::{Duration, Instant};

const LONG_PRESS: Duration = Duration::from_millis(500);
/// Movement below this still counts as holding still.
const SLOP: f32 = 12.0;
const SWIPE: f32 = 56.0;
/// How much smaller the content gets under a finger, in logical pixels on each side.
const SHRINK: f32 = 3.0;
const SHRINK_TIME: Duration = Duration::from_millis(90);

pub fn gesture<'a, Message: Clone + 'a>(
    content: impl Into<Element<'a, Message>>,
) -> Gesture<'a, Message> {
    Gesture {
        content: content.into(),
        on_long_press: None,
        on_swipe_up: None,
        on_swipe_sideways: None,
        shrinks: false,
    }
}

pub struct Gesture<'a, Message> {
    content: Element<'a, Message>,
    on_long_press: Option<Message>,
    on_swipe_up: Option<Message>,
    /// For a swipe to the left and to the right.
    on_swipe_sideways: Option<(Message, Message)>,
    shrinks: bool,
}

impl<Message> Gesture<'_, Message> {
    pub fn on_long_press(mut self, message: Option<Message>) -> Self {
        self.on_long_press = message;
        self
    }

    pub fn on_swipe_up(mut self, message: Message) -> Self {
        self.on_swipe_up = Some(message);
        self
    }

    pub fn on_swipe_sideways(self, message: Message) -> Self
    where
        Message: Clone,
    {
        self.on_swipe_left_or_right(message.clone(), message)
    }

    pub fn on_swipe_left_or_right(mut self, left: Message, right: Message) -> Self {
        self.on_swipe_sideways = Some((left, right));
        self
    }

    /// Shrink the content a little while it is pressed.
    pub fn shrinks(mut self) -> Self {
        self.shrinks = true;
        self
    }
}

#[derive(Default)]
struct State {
    press: Option<Press>,
    /// Whether the content is drawn as pressed, and since when.
    down: bool,
    changed: Option<Instant>,
}

impl State {
    /// 0 is the normal size, 1 is pressed.
    fn depth(&self, now: Instant) -> f32 {
        let moved = self.changed.map_or(1.0, |at| {
            (now.saturating_duration_since(at).as_secs_f32() / SHRINK_TIME.as_secs_f32()).min(1.0)
        });
        if self.down { moved } else { 1.0 - moved }
    }
}

struct Press {
    finger: Option<touch::Finger>,
    start: Point,
    at: Instant,
    /// The finger moved, so this can no longer become a long press.
    moved: bool,
}

enum Input {
    Down(Option<touch::Finger>, Point),
    Move(Option<touch::Finger>, Point),
    End(Option<touch::Finger>),
    Other,
}

fn classify(event: &Event, cursor: mouse::Cursor) -> Input {
    use mouse::{Button::Left, Event as Mouse};
    use touch::Event as Touch;
    match event {
        Event::Touch(Touch::FingerPressed { id, position }) => Input::Down(Some(*id), *position),
        Event::Touch(Touch::FingerMoved { id, position }) => Input::Move(Some(*id), *position),
        Event::Touch(Touch::FingerLifted { id, .. } | Touch::FingerLost { id, .. }) => {
            Input::End(Some(*id))
        }
        Event::Mouse(Mouse::ButtonPressed(Left)) => cursor
            .position()
            .map_or(Input::Other, |position| Input::Down(None, position)),
        Event::Mouse(Mouse::CursorMoved { position }) => Input::Move(None, *position),
        Event::Mouse(Mouse::ButtonReleased(Left) | Mouse::CursorLeft) => Input::End(None),
        _ => Input::Other,
    }
}

impl<Message: Clone> Gesture<'_, Message> {
    /// Returns the message of a gesture that this event completes.
    fn recognize(
        &self,
        state: &mut State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
        shell: &mut Shell<'_, Message>,
    ) -> Option<Message> {
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) = event
            && cursor.is_over(bounds)
        {
            return self.on_long_press.clone();
        }

        match classify(event, cursor) {
            Input::Down(finger, start) => {
                // A second finger ends the gesture.
                state.press = (state.press.is_none() && cursor.is_over(bounds)).then(|| Press {
                    finger,
                    start,
                    at: Instant::now(),
                    moved: false,
                });
                if state.press.is_some() && self.on_long_press.is_some() {
                    shell.request_redraw_at(Instant::now() + LONG_PRESS);
                }
            }
            Input::Move(finger, position) => {
                let press = state
                    .press
                    .as_mut()
                    .filter(|press| press.finger == finger)?;
                let (dx, dy) = (position.x - press.start.x, position.y - press.start.y);
                press.moved |= dx.abs().max(dy.abs()) > SLOP;
                if dy < -SWIPE && -dy > 1.5 * dx.abs() {
                    return self.on_swipe_up.clone();
                }
                if dx.abs() > 1.5 * SWIPE && dx.abs() > 2.0 * dy.abs() {
                    let (left, right) = self.on_swipe_sideways.as_ref()?;
                    return Some(if dx < 0.0 { left } else { right }.clone());
                }
            }
            Input::End(finger) => {
                if state
                    .press
                    .as_ref()
                    .is_some_and(|press| press.finger == finger)
                {
                    state.press = None;
                }
            }
            Input::Other => {
                if let Event::Window(window::Event::RedrawRequested(now)) = event
                    && self.on_long_press.is_some()
                    && let Some(press) = state.press.as_ref().filter(|press| !press.moved)
                {
                    let due = press.at + LONG_PRESS;
                    if *now >= due {
                        return self.on_long_press.clone();
                    }
                    shell.request_redraw_at(due);
                }
            }
        }
        None
    }
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for Gesture<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&mut self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_mut(&mut self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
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
        let recognized = self.recognize(state, event, layout.bounds(), cursor, shell);
        if recognized.is_some() {
            state.press = None;
        }
        if self.shrinks {
            let now = Instant::now();
            let down = state.press.as_ref().is_some_and(|press| !press.moved);
            if down != state.down {
                // A quick tap turns around on the way, so continue from there.
                let depth = state.depth(now);
                let done = if down { depth } else { 1.0 - depth };
                state.down = down;
                state.changed = now.checked_sub(SHRINK_TIME.mul_f32(done));
                shell.request_redraw();
            } else if matches!(event, Event::Window(window::Event::RedrawRequested(_)))
                && state
                    .changed
                    .is_some_and(|at| now.duration_since(at) < SHRINK_TIME)
            {
                shell.request_redraw();
            }
        }

        let mut forward = |event: &Event, shell: &mut Shell<'_, Message>| {
            self.content.as_widget_mut().update(
                &mut tree.children[0],
                event,
                layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        };
        let lost = Event::Touch(touch::Event::FingerLost {
            id: touch::Finger(0),
            position: Point::ORIGIN,
        });

        if let Some(message) = recognized {
            forward(&lost, shell);
            shell.publish(message);
            shell.capture_event();
            return;
        }
        forward(event, shell);
        // Buttons keep their hover colour after a finger is lifted.
        if matches!(event, Event::Touch(touch::Event::FingerLifted { .. })) {
            forward(&lost, shell);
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
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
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
        let bounds = layout.bounds();
        let depth = if self.shrinks {
            tree.state.downcast_ref::<State>().depth(Instant::now())
        } else {
            0.0
        };
        let draw = |renderer: &mut Renderer| {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                layout,
                cursor,
                viewport,
            );
        };
        if depth == 0.0 || bounds.width <= 0.0 {
            return draw(renderer);
        }
        // The same number of pixels for a small button and a wide tile.
        let scale = 1.0 - 2.0 * SHRINK * depth / bounds.width.min(4.0 * bounds.height);
        let center = bounds.center();
        renderer.with_transformation(
            Transformation::translate(center.x * (1.0 - scale), center.y * (1.0 - scale))
                * Transformation::scale(scale),
            draw,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message: Clone + 'a> From<Gesture<'a, Message>> for Element<'a, Message> {
    fn from(gesture: Gesture<'a, Message>) -> Self {
        Element::new(gesture)
    }
}
