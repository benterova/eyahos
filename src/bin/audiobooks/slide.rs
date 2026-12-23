// SPDX-License-Identifier: GPL-3.0-only

//! Draws something further down than it is, for pages and sheets that come up from below.

use crate::Message;
use cosmic::iced::core::layout::{Limits, Node};
use cosmic::iced::core::widget::{Operation, Tree};
use cosmic::iced::core::{Clipboard, Layout, Renderer as _, Shell, Widget, mouse, overlay, renderer};
use cosmic::iced::{Event, Length, Rectangle, Size, Vector};
use cosmic::{Element, Renderer, Theme};

pub struct Slide<'a> {
    content: Element<'a, Message>,
    /// From 1, one height below, to 0, in place
    rest: f32,
}

pub fn slide<'a>(content: impl Into<Element<'a, Message>>, rest: f32) -> Slide<'a> {
    Slide { content: content.into(), rest }
}

impl Widget<Message, Theme, Renderer> for Slide<'_> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&mut self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_mut(&mut self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &Limits) -> Node {
        let node = self.content.as_widget_mut().layout(&mut tree.children[0], renderer, limits);
        Node::with_children(node.size(), vec![node])
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        if let Some(layout) = layout.children().next() {
            self.content.as_widget_mut().operate(&mut tree.children[0], layout, renderer, operation);
        }
    }

    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, Message>, viewport: &Rectangle) {
        // A tap while it moves would hit something else than what is seen. Lifted fingers always arrive.
        let is_press = matches!(event, Event::Mouse(mouse::Event::ButtonPressed(_)) | Event::Touch(cosmic::iced::touch::Event::FingerPressed { .. }));
        if self.rest > 0.0 && is_press {
            shell.capture_event();
            return;
        }
        if let Some(layout) = layout.children().next() {
            self.content.as_widget_mut().update(&mut tree.children[0], event, layout, cursor, renderer, clipboard, shell, viewport);
        }
    }

    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &Renderer) -> mouse::Interaction {
        layout.children().next().map_or_else(mouse::Interaction::default, |layout| self.content.as_widget().mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer))
    }

    fn draw(&self, tree: &Tree, renderer: &mut Renderer, theme: &Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        let Some(inner) = layout.children().next() else { return };
        let draw = |renderer: &mut Renderer, viewport: &Rectangle| self.content.as_widget().draw(&tree.children[0], renderer, theme, style, inner, cursor, viewport);
        if self.rest > 0.0 {
            let by = Vector::new(0.0, (layout.bounds().height * self.rest).round());
            // A layer of its own: it lies above everything that was drawn before.
            renderer.with_layer(*viewport, |renderer| renderer.with_translation(by, |renderer| draw(renderer, &(*viewport - by))));
        } else {
            draw(renderer, viewport);
        }
    }

    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, renderer: &Renderer, viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(&mut tree.children[0], layout.children().next()?, renderer, viewport, translation)
    }
}

impl<'a> From<Slide<'a>> for Element<'a, Message> {
    fn from(slide: Slide<'a>) -> Self {
        Element::new(slide)
    }
}
