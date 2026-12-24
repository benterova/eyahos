// SPDX-License-Identifier: GPL-3.0-only

//! Colours, sizes and small pieces that all pages share.

use crate::Message;
use crate::icons::Symbol;
use cosmic::iced::core::text::{Ellipsize, EllipsizeHeightLimit};
use cosmic::iced::gradient::Linear;
use cosmic::iced::widget::slider;
use cosmic::iced::{Alignment, Background, Border, Color, ContentFit, Degrees, Length};
use cosmic::widget::{self, button, container};
use cosmic::{Apply, Element, Theme, theme};
use std::path::Path;
use std::rc::Rc;

/// The smallest side of everything that can be touched
pub const TOUCH: f32 = 48.0;
pub const RADIUS: f32 = 12.0;

pub type Text<'a> = widget::Text<'a, Theme, cosmic::Renderer>;

/// Cuts a text at its end after some lines.
pub fn lines(text: Text<'_>, count: usize) -> Text<'_> {
    text.ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(count)))
}

pub fn accent(theme: &Theme) -> Color {
    theme.cosmic().accent_color().into()
}

/// Text that is less important
pub fn faint(theme: &Theme) -> Color {
    let mut color: Color = theme.cosmic().background(false).on.into();
    color.a = 0.68;
    color
}

pub fn faint_text<'a>(text: Text<'a>) -> Text<'a> {
    text.class(theme::Text::Custom(|theme| cosmic::iced::widget::text::Style { color: Some(faint(theme)), ..Default::default() }))
}

pub fn accent_text<'a>(text: Text<'a>) -> Text<'a> {
    text.class(theme::Text::Accent)
}

/// A plane above the background
fn plane(theme: &Theme, strength: f32) -> Color {
    let mut color: Color = theme.cosmic().background(false).on.into();
    color.a = strength;
    color
}

/// A button without a frame. `strength` is how much its plane stands out at rest.
pub fn flat(strength: f32, radius: f32) -> theme::Button {
    let style = move |plus: f32, alpha: f32| {
        move |theme: &Theme| {
            let mut style = button::Style::new();
            let on: Color = theme.cosmic().background(false).on.into();
            style.background = Some(Background::Color(plane(theme, strength + plus)));
            style.border_radius = radius.into();
            style.text_color = Some(on.scale_alpha(alpha));
            style.icon_color = Some(on.scale_alpha(alpha));
            style
        }
    };
    theme::Button::Custom {
        active: Box::new(move |_, theme| style(0.0, 1.0)(theme)),
        disabled: Box::new(move |theme| style(0.0, 0.35)(theme)),
        hovered: Box::new(move |_, theme| style(0.0, 1.0)(theme)),
        pressed: Box::new(move |_, theme| style(0.10, 1.0)(theme)),
    }
}

/// The accent colour as a plane
pub fn strong(radius: f32) -> theme::Button {
    let style = move |dark: f32, alpha: f32| {
        move |theme: &Theme| {
            let mut style = button::Style::new();
            let accent = accent(theme);
            let on: Color = theme.cosmic().on_accent_color().into();
            style.background = Some(Background::Color(Color { r: accent.r * dark, g: accent.g * dark, b: accent.b * dark, a: alpha }));
            style.border_radius = radius.into();
            style.text_color = Some(on);
            style.icon_color = Some(on);
            style
        }
    };
    theme::Button::Custom {
        active: Box::new(move |_, theme| style(1.0, 1.0)(theme)),
        disabled: Box::new(move |theme| style(1.0, 0.35)(theme)),
        hovered: Box::new(move |_, theme| style(1.0, 1.0)(theme)),
        pressed: Box::new(move |_, theme| style(0.8, 1.0)(theme)),
    }
}

pub fn choice(is_on: bool, radius: f32) -> theme::Button {
    if is_on { strong(radius) } else { flat(0.08, radius) }
}

/// A round button with a symbol
pub fn round<'a>(symbol: Symbol, size: u16, side: f32, strength: f32, message: Option<Message>) -> Element<'a, Message> {
    symbol.icon(size).apply(container).center(Length::Fill).apply(button::custom).width(side).height(side).padding(0).class(flat(strength, side / 2.0)).on_press_maybe(message).into()
}

/// A button with a label, high enough for a finger
pub fn labeled<'a>(symbol: Option<Symbol>, label: impl Into<std::borrow::Cow<'a, str>> + 'a, class: theme::Button, message: Option<Message>) -> widget::Button<'a, Message> {
    let mut row = widget::row::with_capacity(2).spacing(8).align_y(Alignment::Center);
    if let Some(symbol) = symbol {
        row = row.push(symbol.icon(20));
    }
    row.push(widget::text::heading(label)).apply(container).center_y(Length::Fill).apply(button::custom).height(TOUCH).padding([0, 18]).class(class).on_press_maybe(message)
}

/// One of a few values side by side
pub fn segment<'a>(label: impl Into<std::borrow::Cow<'a, str>> + 'a, is_on: bool, message: Message) -> Element<'a, Message> {
    widget::text::heading(label).apply(container).center(Length::Fill).apply(button::custom).width(Length::Fill).height(TOUCH).padding(0).class(choice(is_on, RADIUS)).on_press(message).into()
}

/// A line in a list or menu
pub fn entry<'a>(symbol: Symbol, label: impl Into<std::borrow::Cow<'a, str>> + 'a, message: Message) -> Element<'a, Message> {
    widget::row::with_capacity(2)
        .spacing(16)
        .align_y(Alignment::Center)
        .push(symbol.icon(22))
        .push(lines(widget::text::body(label), 1).width(Length::Fill))
        .apply(container)
        .center_y(Length::Fill)
        .apply(button::custom)
        .width(Length::Fill)
        .height(54.0)
        .padding([0, 16])
        .class(flat(0.0, RADIUS))
        .on_press(message)
        .into()
}

pub fn card(radius: f32) -> theme::Container<'static> {
    theme::Container::custom(move |theme| container::Style {
        background: Some(Background::Color(plane(theme, 0.06))),
        border: Border { radius: radius.into(), ..Default::default() },
        ..Default::default()
    })
}

/// The ground of a page. Pages can lie above each other, so it covers what is below.
pub fn ground() -> theme::Container<'static> {
    theme::Container::custom(|theme| {
        let background = theme.cosmic().background(false);
        container::Style {
            background: Some(Background::Color(Color { a: 1.0, ..background.base.into() })),
            text_color: Some(background.on.into()),
            icon_color: Some(background.on.into()),
            ..Default::default()
        }
    })
}

/// The ground of the player page, with the colour of the cover
pub fn tinted(tint: [u8; 3]) -> theme::Container<'static> {
    theme::Container::custom(move |theme| {
        let background = theme.cosmic().background(false);
        let base: Color = Color { a: 1.0, ..background.base.into() };
        let color = Color::from_rgb8(tint[0], tint[1], tint[2]);
        let mix = |share: f32| Color::from_rgb(base.r + (color.r - base.r) * share, base.g + (color.g - base.g) * share, base.b + (color.b - base.b) * share);
        let top = if theme.cosmic().is_dark { 0.42 } else { 0.30 };
        container::Style {
            background: Some(Background::Gradient(Linear::new(Degrees(180.0)).add_stop(0.0, mix(top)).add_stop(0.75, mix(0.06)).add_stop(1.0, mix(0.03)).into())),
            text_color: Some(background.on.into()),
            icon_color: Some(background.on.into()),
            ..Default::default()
        }
    })
}

/// Something that lies above the page: sheets and the small player
pub fn raised(radius: [f32; 4]) -> theme::Container<'static> {
    theme::Container::custom(move |theme| {
        let background = theme.cosmic().background(false);
        let (base, on): (Color, Color) = (background.base.into(), background.on.into());
        let share = if theme.cosmic().is_dark { 0.09 } else { 0.03 };
        let color = Color::from_rgb(base.r + (on.r - base.r) * share, base.g + (on.g - base.g) * share, base.b + (on.b - base.b) * share);
        container::Style { background: Some(Background::Color(color)), text_color: Some(on), icon_color: Some(on), border: Border { radius: radius.into(), ..Default::default() }, ..Default::default() }
    })
}

fn picture<'a>(path: Option<&Path>, side: f32, radius: f32, fade: f32) -> container::Container<'a, Message, Theme, cosmic::Renderer> {
    let inner: Element<'a, Message> = match path {
        Some(path) => widget::image(widget::image::Handle::from_path(path)).content_fit(ContentFit::Contain).border_radius([radius; 4]).opacity(fade).width(Length::Shrink).height(Length::Shrink).into(),
        None => Symbol::Headphones.icon((side * 0.35) as u16).into(),
    };
    container(inner).center(side)
}

/// A cover with round corners on a quiet plane, so that all covers in a row have the same shape
pub fn cover<'a>(path: Option<&Path>, side: f32, radius: f32, fade: f32) -> Element<'a, Message> {
    picture(path, side, radius, fade).class(card(radius)).into()
}

/// A cover that stands alone. The plane is only there until the picture is.
pub fn large_cover<'a>(path: Option<&Path>, side: f32, radius: f32) -> Element<'a, Message> {
    let frame = picture(path, side, radius, 1.0);
    if path.is_some() { frame.into() } else { frame.class(card(radius)).into() }
}

/// A slider with a round handle that is easy to grab. Its rail is thick, because nothing else shows the position.
pub fn slider_class() -> theme::iced::Slider {
    let style = |radius: f32| {
        move |theme: &Theme| slider::Style {
            rail: slider::Rail {
                backgrounds: (Background::Color(accent(theme)), Background::Color(plane(theme, 0.18))),
                width: 6.0,
                border: Border { radius: 3.0.into(), ..Default::default() },
            },
            handle: slider::Handle { shape: slider::HandleShape::Circle { radius }, border_width: 0.0, border_color: Color::TRANSPARENT, background: Background::Color(theme.cosmic().background(false).on.into()) },
            breakpoint: slider::Breakpoint { color: Color::TRANSPARENT },
        }
    };
    theme::iced::Slider::Custom { active: Rc::new(style(9.0)), hovered: Rc::new(style(9.0)), dragging: Rc::new(style(13.0)) }
}

/// A thin line for progress, from 0 to 1. It is not a widget with animations.
pub fn line<'a>(fraction: f32, height: f32) -> Element<'a, Message> {
    let part = (fraction.clamp(0.0, 1.0) * 1000.0) as u16;
    let bar = move |is_done: bool| {
        container(widget::space::horizontal().height(height)).class(theme::Container::custom(move |theme| container::Style {
            background: Some(Background::Color(if is_done { accent(theme) } else { plane(theme, 0.16) })),
            border: Border { radius: (height / 2.0).into(), ..Default::default() },
            ..Default::default()
        }))
    };
    let mut row = widget::row::with_capacity(2).height(height);
    if part > 0 {
        row = row.push(bar(true).width(Length::FillPortion(part)));
    }
    if part < 1000 {
        row = row.push(bar(false).width(Length::FillPortion(1000 - part)));
    }
    row.into()
}

/// `1:02:03`, or `2:03` below an hour
pub fn clock(milliseconds: u64) -> String {
    let time = milliseconds / 1000;
    let (hours, minutes, seconds) = (time / 3600, time / 60 % 60, time % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

/// `5 h 12 min`
pub fn duration(milliseconds: u64) -> String {
    let minutes = milliseconds.div_ceil(60_000);
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

pub fn size(bytes: u64) -> String {
    match bytes as f64 {
        size if size >= 1e9 => format!("{:.1} GB", size / 1e9),
        size if size >= 1e6 => format!("{:.0} MB", size / 1e6),
        size => format!("{:.0} kB", (size / 1e3).ceil()),
    }
}

/// The bar at the top of a page
pub fn top_bar<'a>(title: &'a str, end: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    widget::row::with_capacity(2 + end.len())
        .spacing(8)
        .align_y(Alignment::Center)
        .push(round(Symbol::Back, 24, TOUCH, 0.0, Some(Message::Back)))
        .push(lines(widget::text::title3(title), 1).width(Length::Fill))
        .extend(end)
        .padding([8, 16])
        .into()
}

pub fn page<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(content).width(Length::Fill).height(Length::Fill).class(ground()).into()
}
