// SPDX-License-Identifier: GPL-3.0-only

//! The building blocks of the window, sized for fingers and coloured by the theme.

use crate::app::Message;
use cosmic::cosmic_theme::Component;
use cosmic::iced::core::text::{Ellipsize, EllipsizeHeightLimit, Wrapping};
use cosmic::iced::{Alignment, Background, Border, Color, Length};
use cosmic::widget::{self, button, column, container, icon, row, text};
use cosmic::{Element, Theme, theme};

pub const GAP: f32 = 12.0;
pub const MARGIN: f32 = 24.0;
/// The height of buttons and the smallest side of anything that can be touched
pub const TOUCH: f32 = 52.0;
pub const ROW: f32 = 68.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    /// The most important choice
    Accent,
    Destructive,
    /// No background until it is pressed
    Bare,
    /// The current page or choice
    Selected,
}

fn component(tone: Tone, theme: &Theme) -> &Component {
    let cosmic = theme.cosmic();
    match tone {
        Tone::Accent => &cosmic.accent_button,
        Tone::Destructive => &cosmic.destructive_button,
        _ => &cosmic.background(false).component,
    }
}

pub fn pressable(tone: Tone, round: bool) -> theme::Button {
    let style = move |theme: &Theme, focused: bool, pressed: bool, alpha: f32| {
        let component = component(tone, theme);
        let radii = &theme.cosmic().corner_radii;
        let accent = Color::from(theme.cosmic().accent.base);
        let background = match tone {
            _ if pressed => Some(Color::from(component.pressed)),
            Tone::Bare => None,
            Tone::Selected => Some(accent.scale_alpha(0.22)),
            // Round buttons often are on a card, which has the colour of the component.
            Tone::Plain if round => Some(Color::from(component.on).scale_alpha(0.1)),
            _ => Some(Color::from(component.base)),
        };
        let on = Some(Color::from(component.on).scale_alpha(alpha));
        button::Style {
            background: background.map(|color| Background::Color(color.scale_alpha(alpha))),
            border_radius: if round {
                radii.radius_xl
            } else {
                radii.radius_m
            }
            .into(),
            outline_width: if focused { 2.0 } else { 0.0 },
            outline_color: accent,
            icon_color: on,
            text_color: on,
            ..button::Style::new()
        }
    };
    theme::Button::Custom {
        active: Box::new(move |focused, theme| style(theme, focused, false, 1.0)),
        // A finger leaves the pointer where it was, so a hover colour would stay after every tap.
        hovered: Box::new(move |focused, theme| style(theme, focused, false, 1.0)),
        pressed: Box::new(move |focused, theme| style(theme, focused, true, 1.0)),
        disabled: Box::new(move |theme| style(theme, false, false, 0.45)),
    }
}

pub fn symbol(name: &'static str, size: u16) -> widget::Icon {
    icon::from_name(name).size(size).symbolic(true).icon()
}

pub fn one_line<'a>(text: widget::Text<'a, Theme>) -> widget::Text<'a, Theme> {
    text.wrapping(Wrapping::None)
        .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)))
}

/// Text that is less important than its neighbours
pub fn faded<'a>(text: widget::Text<'a, Theme>) -> widget::Text<'a, Theme> {
    text.class(theme::Text::Custom(|theme| {
        cosmic::iced::widget::text::Style {
            color: Some(Color::from(theme.cosmic().on_bg_color()).scale_alpha(0.7)),
            ..Default::default()
        }
    }))
}

pub fn note<'a>(content: String) -> Element<'a, Message> {
    faded(text::body(content)).into()
}

/// A rounded area for things that belong together
pub fn card<'a>(
    content: impl Into<Element<'a, Message>>,
) -> container::Container<'a, Message, Theme> {
    container(content)
        .width(Length::Fill)
        .class(theme::Container::custom(|theme| {
            let cosmic = theme.cosmic();
            let component = &cosmic.background(false).component;
            container::Style {
                icon_color: Some(component.on.into()),
                text_color: Some(component.on.into()),
                background: Some(Background::Color(component.base.into())),
                border: Border {
                    radius: cosmic.corner_radii.radius_m.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            }
        }))
}

pub fn text_button<'a>(
    icon_name: Option<&'static str>,
    label: String,
    tone: Tone,
    message: Option<Message>,
) -> Element<'a, Message> {
    let face = row::with_capacity(2)
        .push_maybe(icon_name.map(|name| symbol(name, 20)))
        .push(text::heading(label))
        .spacing(10)
        .align_y(Alignment::Center);
    button::custom(container(face).center_y(Length::Fill))
        .class(pressable(tone, true))
        .padding([0.0, 22.0])
        .height(TOUCH)
        .on_press_maybe(message)
        .into()
}

pub fn icon_button<'a>(name: &'static str, message: Message) -> Element<'a, Message> {
    button::custom(container(symbol(name, 24)).center(Length::Fill))
        .class(pressable(Tone::Bare, true))
        .padding(0)
        .width(TOUCH)
        .height(TOUCH)
        .on_press(message)
        .into()
}

/// An icon, a title and a line below it, with something at the end
pub fn line<'a>(
    icon_name: Option<&'static str>,
    title: String,
    detail: Option<String>,
    end: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let words = column::with_capacity(2)
        .push(one_line(text::heading(title)))
        .push_maybe(detail.map(|detail| one_line(faded(text::body(detail)))))
        .spacing(2)
        .width(Length::Fill);
    row::with_capacity(3)
        .push_maybe(icon_name.map(|name| symbol(name, 24)))
        .push(words)
        .push_maybe(end)
        .spacing(16)
        .align_y(Alignment::Center)
        .into()
}

/// A line that can be pressed
pub fn entry<'a>(
    content: Element<'a, Message>,
    tone: Tone,
    message: Option<Message>,
) -> Element<'a, Message> {
    button::custom(
        container(content)
            .center_y(Length::Fill)
            .width(Length::Fill),
    )
    .class(pressable(tone, false))
    .padding([0.0, 18.0])
    .width(Length::Fill)
    .height(ROW)
    .on_press_maybe(message)
    .into()
}

/// A switch with an explanation. The whole line can be pressed.
pub fn switch<'a>(
    title: String,
    explanation: String,
    on: bool,
    message: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    let words = column::with_capacity(2)
        .push(text::heading(title))
        .push(faded(text::body(explanation)))
        .spacing(4)
        .width(Length::Fill);
    let press = message(!on);
    let face = row::with_capacity(2)
        .push(words)
        .push(widget::toggler(on).on_toggle(message))
        .spacing(16)
        .align_y(Alignment::Center);
    button::custom(face)
        .class(pressable(Tone::Plain, false))
        .padding([16.0, 18.0])
        .width(Length::Fill)
        .on_press(press)
        .into()
}

/// One of several choices
pub fn choice<'a>(
    title: String,
    detail: Option<String>,
    chosen: bool,
    message: Option<Message>,
) -> Element<'a, Message> {
    let mark = chosen.then(|| symbol("object-select-symbolic", 24).into());
    let tone = if chosen { Tone::Selected } else { Tone::Plain };
    entry(line(None, title, detail, mark), tone, message)
}

pub fn section<'a>(title: String) -> Element<'a, Message> {
    container(text::heading(title))
        .padding([8.0, 4.0, 0.0, 4.0])
        .into()
}

/// A command to type in, with a button to copy it
pub fn command<'a>(command: &str) -> Element<'a, Message> {
    let words = text::monotext(command.to_owned()).width(Length::Fill);
    let copy = text_button(
        Some("edit-copy-symbolic"),
        crate::fl!("copy-command"),
        Tone::Plain,
        Some(Message::Copy(command.to_owned())),
    );
    column::with_capacity(2)
        .push(words)
        .push(copy)
        .spacing(GAP)
        .into()
}
