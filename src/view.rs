// SPDX-License-Identifier: GPL-3.0-only

use crate::app::{App, Message};
use crate::calls::{Call, timer};
use crate::fl;
use crate::pill::{Colors, Pill};
use cosmic::iced::core::text::{Ellipsize, EllipsizeHeightLimit, Wrapping};
use cosmic::iced::widget::slider as iced_slider;
use cosmic::iced::{Alignment, Background, Border, Color, Length};
use cosmic::widget::{self, button, column, container, icon, row, text};
use cosmic::{Element, Theme, font, theme};
use std::rc::Rc;
use std::time::Instant;

const MIC: &[u8] = include_bytes!("../data/icons/microphone.svg");
const MIC_OFF: &[u8] = include_bytes!("../data/icons/microphone-off.svg");
const SCREEN: &[u8] = include_bytes!("../data/icons/screen.svg");

const PILL_TEXT: f32 = 13.0;
const PILL_ICON: u16 = 16;
/// Height of buttons in the popup.
const BUTTON: f32 = 56.0;
const HANDLE: u16 = 28;

fn picture(svg: &'static [u8], size: u16) -> widget::Icon {
    icon::from_svg_bytes(svg).symbolic(true).icon().size(size)
}

fn call_picture(call: &Call, size: u16) -> widget::Icon {
    let svg = if call.muted {
        MIC_OFF
    } else if call.sharing {
        SCREEN
    } else {
        MIC
    };
    picture(svg, size)
}

/// Green while others can hear, a faint green with green text while the microphone is off. The theme has its own green
/// for dark and for light surroundings.
fn pill_colors(theme: &Theme, muted: bool) -> Colors {
    let cosmic = theme.cosmic();
    let green = &cosmic.success_button;
    if muted {
        let text: Color = cosmic.success_text_color().into();
        Colors {
            base: text.scale_alpha(0.2),
            pressed: text.scale_alpha(0.4),
            on: text,
        }
    } else {
        Colors {
            base: green.base.into(),
            pressed: green.pressed.into(),
            on: green.on.into(),
        }
    }
}

/// Wide enough for any digits, so that the pill does not change its size every second.
fn timer_width(timer: &str) -> f32 {
    let digits = timer.bytes().filter(u8::is_ascii_digit).count();
    let colons = timer.len() - digits;
    (digits as f32).mul_add(0.6, colons as f32 * 0.32) * PILL_TEXT
}

impl App {
    pub fn pill(&self, call: &Call) -> Element<'_, Message> {
        let time = timer(call.since.elapsed());
        let width = timer_width(&time);
        let height = f32::from(
            self.core.applet.suggested_size(true).1
                + 2 * self.core.applet.suggested_padding(true).1,
        );
        let content = row::with_capacity(3)
            .push(call_picture(call, PILL_ICON))
            .push(
                text(self.label(&call.app))
                    .size(PILL_TEXT)
                    .font(font::semibold())
                    .wrapping(Wrapping::None),
            )
            .push(
                text(time)
                    .size(PILL_TEXT)
                    .font(font::semibold())
                    .wrapping(Wrapping::None)
                    .width(Length::Fixed(width)),
            )
            .spacing(6)
            .align_y(Alignment::Center);
        Pill {
            content: container(content)
                .padding([0, 10])
                .center_y(Length::Fixed(height))
                .width(Length::Shrink)
                .into(),
            colors: pill_colors,
            muted: call.muted,
            shown: self.shown(Instant::now()),
            on_press: Message::Press,
            on_tap: Message::Tap,
            on_long_press: Message::OpenPopup,
        }
        .into()
    }

    pub fn popup(&self) -> Element<'_, Message> {
        let mut content = column::with_capacity(4).spacing(20).padding(16);
        for call in self.tracker.on() {
            content = content.push(self.call_card(call));
        }
        if let Some(volume) = self.volume {
            let name = match volume.level {
                _ if volume.muted => "audio-volume-muted-symbolic",
                0..=33 => "audio-volume-low-symbolic",
                34..=66 => "audio-volume-medium-symbolic",
                _ => "audio-volume-high-symbolic",
            };
            let speaker = button::custom(
                container(icon::from_name(name).symbolic(true).size(24).icon()).center(48),
            )
            .padding(0)
            .class(theme::Button::Icon)
            .on_press(Message::ToggleSpeaker);
            let slider = widget::slider(0..=100, volume.level.min(100), Message::Volume)
                .height(48)
                .handle_width(HANDLE)
                .handle_height(HANDLE)
                .class(slider_class());
            content = content.push(
                row::with_capacity(2)
                    .push(speaker)
                    .push(slider)
                    .spacing(8)
                    .align_y(Alignment::Center),
            );
        }
        self.core.applet.popup_container(content).into()
    }

    fn call_card(&self, call: &Call) -> Element<'_, Message> {
        let state = if call.muted {
            fl!("microphone-off")
        } else if call.sharing {
            fl!("sharing")
        } else {
            fl!("microphone-on")
        };
        let muted = call.muted;
        let badge = container(call_picture(call, 24))
            .center(48)
            .class(theme::Container::custom(move |theme| {
                let colors = pill_colors(theme, muted);
                container::Style {
                    background: Some(Background::Color(colors.base)),
                    icon_color: Some(colors.on),
                    border: Border {
                        radius: 24.0.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                }
            }));
        let title = row::with_capacity(3)
            .push(badge)
            .push(
                column::with_capacity(2)
                    .push(
                        text::title4(self.label(&call.app))
                            .wrapping(Wrapping::None)
                            .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1))),
                    )
                    .push(text::body(state))
                    .width(Length::Fill),
            )
            .push(text::title4(timer(call.since.elapsed())))
            .spacing(12)
            .align_y(Alignment::Center);

        let mut buttons = row::with_capacity(2).spacing(12);
        if call.microphone {
            let (svg, name) = if muted {
                (MIC, fl!("unmute"))
            } else {
                (MIC_OFF, fl!("mute"))
            };
            // Muted is the state that must not be overlooked, so its way out is the strong button.
            let class = if muted {
                theme::Button::Suggested
            } else {
                theme::Button::Standard
            };
            let app = call.app.clone();
            let press = Message::Mute(app, !muted);
            buttons = buttons.push(big_button(Some(svg), name, class, Some(press)));
        }
        let go = self
            .window(&call.app)
            .is_some()
            .then(|| Message::Go(call.app.clone()));
        let class = if muted {
            theme::Button::Standard
        } else {
            theme::Button::Suggested
        };
        buttons = buttons.push(big_button(None, fl!("go-to-call"), class, go));
        column::with_capacity(2)
            .push(title)
            .push(buttons)
            .spacing(16)
            .into()
    }
}

fn big_button<'a>(
    svg: Option<&'static [u8]>,
    name: String,
    class: theme::Button,
    press: Option<Message>,
) -> Element<'a, Message> {
    let content = row::with_capacity(2)
        .push_maybe(svg.map(|svg| picture(svg, 20)))
        .push(text::heading(name))
        .spacing(8)
        .align_y(Alignment::Center);
    button::custom(container(content).center(Length::Fill))
        .width(Length::Fill)
        .height(Length::Fixed(BUTTON))
        .class(class)
        .on_press_maybe(press)
        .into()
}

/// The COSMIC slider, with a rail and a handle that a finger does not cover completely. The same as in the shade.
fn touch_slider(theme: &Theme) -> iced_slider::Style {
    const RAIL: f32 = 16.0;
    let cosmic = theme.cosmic();
    let fill = Background::Color(cosmic.accent.base.into());
    let rest: Color = cosmic
        .background(theme.transparent)
        .component
        .pressed
        .into();
    iced_slider::Style {
        rail: iced_slider::Rail {
            backgrounds: (fill, Background::Color(rest)),
            width: RAIL,
            border: Border {
                radius: (RAIL / 2.0).into(),
                ..Border::default()
            },
        },
        handle: iced_slider::Handle {
            shape: iced_slider::HandleShape::Circle {
                radius: f32::from(HANDLE) / 2.0,
            },
            background: fill,
            border_width: 0.0,
            border_color: Color::TRANSPARENT,
        },
        breakpoint: iced_slider::Breakpoint {
            color: Color::TRANSPARENT,
        },
    }
}

fn slider_class() -> theme::iced::Slider {
    let style = Rc::new(touch_slider);
    theme::iced::Slider::Custom {
        active: style.clone(),
        hovered: style.clone(),
        dragging: style,
    }
}
