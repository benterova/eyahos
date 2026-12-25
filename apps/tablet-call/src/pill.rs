// SPDX-License-Identifier: GPL-3.0-only

//! The green pill: a background that grows to its full width, and one button that also knows a long press.

use cosmic::iced::core::{
    Border, Clipboard, Event, Layout, Length, Point, Rectangle, Shell, Size, Widget, layout, mouse,
    renderer::{self, Quad, Renderer as _},
    touch,
    widget::{Tree, tree},
    window,
};
use cosmic::iced::{Background, Color};
use cosmic::{Element, Renderer, Theme};
use std::time::{Duration, Instant};

/// How long the pill takes to appear.
const APPEAR: Duration = Duration::from_millis(240);
const LONG_PRESS: Duration = Duration::from_millis(500);
/// Movement below this still counts as holding still.
const SLOP: f32 = 12.0;
/// Free space above and below the pill. It still belongs to the touch target.
const INSET: f32 = 3.0;

#[derive(Clone, Copy, Debug)]
pub struct Colors {
    pub base: Color,
    pub pressed: Color,
    pub on: Color,
}

pub struct Pill<'a, Message> {
    pub content: Element<'a, Message>,
    pub colors: fn(&Theme, muted: bool) -> Colors,
    pub muted: bool,
    /// When the pill began to appear. Nothing while there is no call.
    pub appeared: Option<Instant>,
    /// Sent when the finger comes down. Until it is lifted, the windows may already have changed.
    pub on_press: Message,
    /// Both get the place of the pill, where the popup goes.
    pub on_tap: fn(Rectangle) -> Message,
    pub on_long_press: fn(Rectangle) -> Message,
}

#[derive(Default)]
struct State {
    press: Option<Press>,
}

struct Press {
    finger: Option<touch::Finger>,
    start: Point,
    at: Instant,
}

enum Input {
    Down(Option<touch::Finger>, Point),
    Move(Option<touch::Finger>, Point),
    Up(Option<touch::Finger>),
    Lost,
    Other,
}

fn classify(event: &Event, cursor: mouse::Cursor) -> Input {
    use mouse::{Button::Left, Event as Mouse};
    use touch::Event as Touch;
    match event {
        Event::Touch(Touch::FingerPressed { id, position }) => Input::Down(Some(*id), *position),
        Event::Touch(Touch::FingerMoved { id, position }) => Input::Move(Some(*id), *position),
        Event::Touch(Touch::FingerLifted { id, .. }) => Input::Up(Some(*id)),
        Event::Touch(Touch::FingerLost { .. }) | Event::Mouse(Mouse::CursorLeft) => Input::Lost,
        Event::Mouse(Mouse::ButtonPressed(Left)) => cursor
            .position()
            .map_or(Input::Other, |position| Input::Down(None, position)),
        Event::Mouse(Mouse::CursorMoved { position }) => Input::Move(None, *position),
        Event::Mouse(Mouse::ButtonReleased(Left)) => Input::Up(None),
        _ => Input::Other,
    }
}

/// How much of the pill is visible, from 0 to 1, this long after it began to appear.
fn shown(since: Duration) -> f32 {
    let part = since.as_secs_f32() / APPEAR.as_secs_f32();
    1.0 - (1.0 - part.min(1.0)).powi(3)
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for Pill<'_, Message> {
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

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        // One step for each frame of the screen, without building the view again.
        if matches!(event, Event::Window(window::Event::RedrawRequested(_)))
            && self.appeared.is_some_and(|at| at.elapsed() < APPEAR)
        {
            shell.request_redraw();
        }
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) = event
            && cursor.is_over(bounds)
        {
            shell.publish((self.on_long_press)(bounds));
            shell.capture_event();
            return;
        }
        match classify(event, cursor) {
            Input::Down(finger, start) if bounds.contains(start) && state.press.is_none() => {
                let at = Instant::now();
                state.press = Some(Press { finger, start, at });
                shell.publish(self.on_press.clone());
                shell.request_redraw();
                shell.capture_event();
            }
            // A second finger is not a tap.
            Input::Down(..) | Input::Lost => {
                if state.press.take().is_some() {
                    shell.request_redraw();
                }
            }
            Input::Move(finger, position) => {
                let moved = state.press.as_ref().is_some_and(|press| {
                    press.finger == finger && press.start.distance(position) > SLOP
                });
                // A finger may slide along the pill, but not off it.
                if moved && !bounds.contains(position) {
                    state.press = None;
                    shell.request_redraw();
                }
            }
            Input::Up(finger) => {
                if state
                    .press
                    .take_if(|press| press.finger == finger)
                    .is_some()
                {
                    shell.publish((self.on_tap)(bounds));
                    shell.request_redraw();
                    shell.capture_event();
                }
            }
            Input::Other => {
                if let Event::Window(window::Event::RedrawRequested(now)) = event
                    && let Some(press) = &state.press
                {
                    let due = press.at + LONG_PRESS;
                    if *now >= due {
                        state.press = None;
                        shell.publish((self.on_long_press)(bounds));
                        shell.request_redraw();
                    } else {
                        shell.request_redraw_at(due);
                    }
                }
            }
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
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
        let state = tree.state.downcast_ref::<State>();
        let colors = (self.colors)(theme, self.muted);
        let shown = self.appeared.map_or(0.0, |at| shown(at.elapsed()));
        let bounds = layout.bounds();
        let height = (bounds.height - 2.0 * INSET).max(1.0);
        let width = height + (bounds.width - height).max(0.0) * shown;
        // Grows from the middle, so that it looks right on both sides of the panel.
        let pill = Rectangle {
            x: bounds.x + (bounds.width - width) / 2.0,
            y: bounds.y + INSET,
            width,
            height,
        };
        let fill = if state.press.is_some() {
            colors.pressed
        } else {
            colors.base
        };
        let quad = Quad {
            bounds: pill,
            border: Border {
                radius: (height / 2.0).into(),
                ..Border::default()
            },
            ..Quad::default()
        };
        renderer.fill_quad(quad, Background::Color(fill.scale_alpha(shown)));
        let on = colors.on.scale_alpha(shown);
        let style = renderer::Style {
            icon_color: on,
            text_color: on,
            ..*style
        };
        renderer.with_layer(pill, |renderer| {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                &style,
                layout,
                cursor,
                viewport,
            );
        });
    }
}

impl<'a, Message: Clone + 'a> From<Pill<'a, Message>> for Element<'a, Message> {
    fn from(pill: Pill<'a, Message>) -> Self {
        Element::new(pill)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pill_appears_and_then_stays() {
        assert_eq!(shown(Duration::ZERO), 0.0);
        assert!(shown(APPEAR / 2) > 0.5);
        assert_eq!(shown(APPEAR), 1.0);
        assert_eq!(shown(APPEAR * 10), 1.0);
    }
}
