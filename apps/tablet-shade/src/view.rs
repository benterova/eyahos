// SPDX-License-Identifier: GPL-3.0-only

use crate::app::{Message, PowerAction, Shade, Tile, TileState};
use crate::deck::Message as Deck;
use crate::dismiss::dismiss;
use crate::fl;
use crate::gesture::gesture;
use crate::media::{Liked, Media, time};
use crate::notifications::{Listed, default_action};
use crate::slide::{self, Name, slide};
use cosmic::cosmic_theme::Component;
use cosmic::iced::core::text::{Ellipsize, EllipsizeHeightLimit, Wrapping};
use cosmic::iced::widget::slider as iced_slider;
use cosmic::iced::{Alignment, Background, Border, Color, Length, Size};
use cosmic::widget::{self, button, column, container, icon, row, scrollable, text};
use cosmic::{Element, Theme, theme};
use cosmic_notifications_util::{ActionId, Notification};
use std::path::Path;
use std::rc::Rc;
use std::time::Instant;

const GAP: f32 = 12.0;
const PADDING: f32 = 24.0;
const MAX_WIDTH: f32 = 1280.0;
/// Always left free below the shade, so that there is a place to tap to close it.
const MARGIN_BOTTOM: f32 = 56.0;
const TILE_HEIGHT: f32 = 84.0;
const TILES_PER_ROW: usize = 3;
const BUTTON: f32 = 56.0;
const SLIDER_HEIGHT: f32 = 56.0;
const HANDLE: f32 = 40.0;
const RAIL: f32 = 16.0;
/// Width and height of an album cover.
const COVER: f32 = 72.0;
const PROGRESS_HEIGHT: f32 = 48.0;
const PROGRESS_HANDLE: f32 = 20.0;
const PROGRESS_RAIL: f32 = 6.0;

fn symbol<'a>(name: &str, size: u16) -> widget::Icon {
    icon::from_name(name.to_owned())
        .size(size)
        .symbolic(true)
        .icon()
}

fn one_line<'a>(
    text: widget::Text<'a, Theme, cosmic::Renderer>,
) -> widget::Text<'a, Theme, cosmic::Renderer> {
    lines(text, 1)
}

fn lines<'a>(
    text: widget::Text<'a, Theme, cosmic::Renderer>,
    count: usize,
) -> widget::Text<'a, Theme, cosmic::Renderer> {
    text.wrapping(if count == 1 {
        Wrapping::None
    } else {
        Wrapping::WordOrGlyph
    })
    .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(count)))
}

fn mix(from: Color, to: Color, amount: f32) -> Color {
    let mix = |from: f32, to: f32| from + (to - from) * amount;
    Color::from_rgb(mix(from.r, to.r), mix(from.g, to.g), mix(from.b, to.b))
}

/// A filled, rounded button in the colours of one theme component.
fn filled(pick: fn(&Theme) -> &Component, radius: fn(&Theme) -> [f32; 4]) -> theme::Button {
    let style = move |theme: &Theme, background: fn(&Component) -> Color, focused: bool| {
        let component = pick(theme);
        let on = Some(component.on.into());
        button::Style {
            background: Some(Background::Color(background(component))),
            border_radius: radius(theme).into(),
            outline_width: if focused { 2.0 } else { 0.0 },
            outline_color: theme.cosmic().accent.base.into(),
            icon_color: on,
            text_color: on,
            ..button::Style::new()
        }
    };
    theme::Button::Custom {
        active: Box::new(move |focused, theme| style(theme, |c| c.base.into(), focused)),
        // A finger leaves the pointer where it was, so a hover colour would stay after every tap.
        hovered: Box::new(move |focused, theme| style(theme, |c| c.base.into(), focused)),
        pressed: Box::new(move |focused, theme| style(theme, |c| c.pressed.into(), focused)),
        disabled: Box::new(move |theme| {
            let component = pick(theme);
            let on = Color::from(component.on).scale_alpha(0.4);
            button::Style {
                // Symbols are drawn without transparency.
                icon_color: Some(mix(component.base.into(), component.on.into(), 0.4)),
                text_color: Some(on),
                background: Some(Background::Color(
                    Color::from(pick(theme).base).scale_alpha(0.4),
                )),
                ..style(theme, |c| c.base.into(), false)
            }
        }),
    }
}

/// A button without a background, inside something that has one.
fn bare() -> theme::Button {
    let style = |theme: &Theme, background: Option<Background>| {
        let on = Some(plain(theme).on.into());
        button::Style {
            background,
            border_radius: radius_m(theme).into(),
            icon_color: on,
            text_color: on,
            ..button::Style::new()
        }
    };
    theme::Button::Custom {
        active: Box::new(move |_, theme| style(theme, None)),
        hovered: Box::new(move |_, theme| style(theme, None)),
        pressed: Box::new(move |_, theme| {
            style(theme, Some(Background::Color(plain(theme).pressed.into())))
        }),
        // A notification without an action cannot be pressed, but it is not greyed out.
        disabled: Box::new(move |theme| style(theme, None)),
    }
}

fn plain(theme: &Theme) -> &Component {
    &theme.cosmic().background(false).component
}

fn accent(theme: &Theme) -> &Component {
    &theme.cosmic().accent_button
}

fn destructive(theme: &Theme) -> &Component {
    &theme.cosmic().destructive_button
}

fn radius_m(theme: &Theme) -> [f32; 4] {
    theme.cosmic().corner_radii.radius_m
}

fn radius_round(theme: &Theme) -> [f32; 4] {
    theme.cosmic().corner_radii.radius_xl
}

fn round_button<'a>(name: &str, message: Message) -> Element<'a, Message> {
    let button = button::custom(container(symbol(name, 24)).center(Length::Fill))
        .class(filled(plain, radius_round))
        .padding(0)
        .width(BUTTON)
        .height(BUTTON)
        .on_press(message);
    gesture(button).shrinks().into()
}

/// Lays out equally wide items in rows.
fn grid<'a>(items: Vec<Element<'a, Message>>, per_row: usize) -> Element<'a, Message> {
    let mut rows = column::with_capacity(3).spacing(GAP);
    let mut items = items.into_iter().peekable();
    while items.peek().is_some() {
        let mut line = row::with_capacity(per_row).spacing(GAP);
        for _ in 0..per_row {
            line = line.push(
                items
                    .next()
                    .unwrap_or_else(|| widget::space::horizontal().width(Length::Fill).into()),
            );
        }
        rows = rows.push(line);
    }
    rows.into()
}

fn tile_face(tile: Tile, on: bool) -> (&'static str, String) {
    match tile {
        Tile::Wifi if on => ("network-wireless-signal-excellent-symbolic", fl!("wifi")),
        Tile::Wifi => ("network-wireless-disconnected-symbolic", fl!("wifi")),
        Tile::Bluetooth if on => ("bluetooth-active-symbolic", fl!("bluetooth")),
        Tile::Bluetooth => ("bluetooth-disabled-symbolic", fl!("bluetooth")),
        Tile::RotationLock => ("object-rotate-right-symbolic", fl!("rotation-lock")),
        Tile::DarkMode => ("weather-clear-night-symbolic", fl!("dark-mode")),
        Tile::DoNotDisturb if on => ("notification-disabled-symbolic", fl!("do-not-disturb")),
        Tile::DoNotDisturb => ("notification-symbolic", fl!("do-not-disturb")),
        Tile::NightLight => ("weather-few-clouds-night-symbolic", fl!("night-light")),
        Tile::AirplaneMode => ("airplane-mode-symbolic", fl!("airplane-mode")),
        Tile::Tailscale if on => (
            "io.github.cosmic_ext.TabletTailscale-symbolic",
            fl!("tailscale"),
        ),
        Tile::Tailscale => (
            "io.github.cosmic_ext.TabletTailscale-off-symbolic",
            fl!("tailscale"),
        ),
        Tile::DesktopMode => ("video-display-symbolic", fl!("desktop-mode")),
        Tile::Keyboard => ("input-keyboard-symbolic", fl!("keyboard")),
        Tile::Screenshot => ("accessories-screenshot-symbolic", fl!("screenshot")),
    }
}

fn wide_button<'a>(
    icon_name: &str,
    label: String,
    detail: Option<String>,
    class: theme::Button,
    message: Option<Message>,
) -> Element<'a, Message> {
    let mut words = column::with_capacity(2).push(one_line(text::heading(label)));
    words = words.push_maybe(detail.map(|detail| one_line(text::caption(detail))));
    let face = row::with_capacity(2)
        .push(symbol(icon_name, 24))
        .push(words.width(Length::Fill))
        .spacing(GAP)
        .align_y(Alignment::Center);
    button::custom(container(face).center_y(Length::Fill).width(Length::Fill))
        .class(class)
        .padding([0.0, 16.0])
        .width(Length::Fill)
        .height(TILE_HEIGHT)
        .on_press_maybe(message)
        .into()
}

/// The COSMIC slider, with a rail and a handle that a finger does not cover completely.
fn touch_slider(theme: &Theme, rail: f32, handle: f32) -> iced_slider::Style {
    let cosmic = theme.cosmic();
    let fill = Background::Color(cosmic.accent.base.into());
    iced_slider::Style {
        rail: iced_slider::Rail {
            backgrounds: (fill, Background::Color(plain(theme).pressed.into())),
            width: rail,
            border: Border {
                radius: (rail / 2.0).into(),
                ..Border::default()
            },
        },
        handle: iced_slider::Handle {
            shape: iced_slider::HandleShape::Circle {
                radius: handle / 2.0,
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

fn slider_class(rail: f32, handle: f32) -> theme::iced::Slider {
    let style = Rc::new(move |theme: &Theme| touch_slider(theme, rail, handle));
    theme::iced::Slider::Custom {
        active: style.clone(),
        hovered: style.clone(),
        dragging: style,
    }
}

fn slider_row<'a>(
    button: Element<'a, Message>,
    slider: Element<'a, Message>,
    percent: u32,
) -> Element<'a, Message> {
    let percent = container(text::body(format!("{percent} %")))
        .width(BUTTON)
        .align_x(Alignment::End);
    row::with_capacity(3)
        .push(button)
        .push(slider)
        .push(percent)
        .spacing(GAP)
        .align_y(Alignment::Center)
        .into()
}

fn card_class<'a>() -> theme::Container<'a> {
    theme::Container::custom(|theme| {
        let component = plain(theme);
        container::Style {
            icon_color: Some(component.on.into()),
            text_color: Some(component.on.into()),
            background: Some(Background::Color(component.base.into())),
            border: Border {
                radius: radius_m(theme).into(),
                ..Border::default()
            },
            ..container::Style::default()
        }
    })
}

fn age(notification: &Notification) -> String {
    let minutes = notification.duration_since().unwrap_or_default().as_secs() / 60;
    match minutes {
        0 => fl!("now"),
        1..60 => fl!("minutes-ago", count = minutes),
        60..1440 => fl!("hours-ago", count = (minutes / 60)),
        _ => fl!("days-ago", count = (minutes / 1440)),
    }
}

pub fn card_icon(notification: &Notification) -> Option<widget::Icon> {
    let mut icon = notification.notification_icon()?.size(32);
    if notification.app_icon.ends_with("-symbolic") {
        // Take the colour of the text. Without this a symbolic icon is black.
        icon = icon.class(theme::Svg::custom(|theme| {
            cosmic::iced::widget::svg::Style {
                color: Some(plain(theme).on.into()),
            }
        }));
    }
    Some(icon)
}

fn notification_card(notification: &Listed) -> Element<'_, Message> {
    let id = notification.id;
    let about = one_line(text::caption(format!(
        "{}  ·  {}",
        notification.app_name,
        age(notification)
    )));
    let mut words = column::with_capacity(3)
        .push(about)
        .push(one_line(text::heading(notification.summary.as_str())))
        .spacing(2)
        .width(Length::Fill);
    let body = notification.plain_body.as_str();
    if !body.trim().is_empty() {
        words = words.push(lines(text::body(body), 3));
    }

    let content = row::with_capacity(2)
        .push_maybe(notification.icon.clone())
        .push(words)
        .spacing(GAP)
        .align_y(Alignment::Center);
    let content = button::custom(content)
        .class(bare())
        .padding([GAP, 0.0, GAP, 16.0])
        .width(Length::Fill)
        .on_press_maybe(default_action(notification).map(|_| Message::Activate(id)));
    let dismiss =
        button::custom(container(symbol("window-close-symbolic", 16)).center(Length::Fill))
            .class(bare())
            .padding(0)
            .width(BUTTON)
            .height(BUTTON)
            .on_press(Message::Dismiss(id));
    let mut card = column::with_capacity(2).push(
        row::with_capacity(2)
            .push(content)
            .push(dismiss)
            .align_y(Alignment::Center),
    );

    let actions: Vec<_> = notification
        .actions
        .iter()
        .filter(|(action, _)| *action != ActionId::Default)
        .take(3)
        .map(|(action, label)| {
            button::custom(container(one_line(text::body(label.as_str()))).center(Length::Fill))
                .class(theme::Button::Text)
                .padding(0)
                .width(Length::Fill)
                .height(48)
                .on_press(Message::Action(id, action.to_string()))
                .into()
        })
        .collect();
    if !actions.is_empty() {
        card = card.push(
            row::with_children(actions)
                .spacing(GAP)
                .padding([0.0, GAP, 8.0, GAP]),
        );
    }

    let card = container(card).width(Length::Fill).class(card_class());
    gesture(card).into()
}

/// A round button of the media card. It is grey if the player cannot do this.
fn media_button<'a>(
    name: &str,
    class: fn(&Theme) -> &Component,
    message: Option<Deck>,
) -> Element<'a, Message> {
    let enabled = message.is_some();
    let button = button::custom(container(symbol(name, 24)).center(Length::Fill))
        .class(filled(class, radius_round))
        .padding(0)
        .width(BUTTON)
        .height(BUTTON)
        .on_press_maybe(message.map(Message::Media));
    let button = gesture(button);
    if enabled { button.shrinks() } else { button }.into()
}

/// The heart below the cover, far from the other buttons. Its place stays free while the player does not know yet.
fn heart<'a>(liked: Liked) -> Element<'a, Message> {
    let svg: &'static [u8] = match liked {
        Liked::Unknown => {
            return widget::space::horizontal()
                .width(COVER)
                .height(PROGRESS_HEIGHT)
                .into();
        }
        Liked::No => include_bytes!("../data/icons/heart.svg"),
        Liked::Yes => include_bytes!("../data/icons/heart-filled.svg"),
    };
    let icon = icon::icon(icon::from_svg_bytes(svg).symbolic(true)).size(24);
    let button = button::custom(container(icon).center(Length::Fill))
        .class(bare())
        .padding(0)
        .width(COVER)
        .height(PROGRESS_HEIGHT)
        .on_press(Message::Media(Deck::Like));
    gesture(button).shrinks().into()
}

impl Shade {
    pub fn view_shade(&self) -> Element<'_, Message> {
        widget::responsive(|size| self.view_sized(size)).into()
    }

    fn view_sized(&self, size: Size) -> Element<'_, Message> {
        let landscape = size.width > size.height;
        let height = size.height - MARGIN_BOTTOM;

        // The sliders stay outside the gesture: a finger on one may wander up.
        let tiles = gesture(if self.power_menu {
            self.power_tiles()
        } else {
            self.tiles()
        })
        .on_swipe_up(Message::Close);
        let controls = column::with_capacity(2)
            .push(tiles)
            .push(self.sliders())
            .spacing(PADDING);
        let body: Element<_> = if landscape {
            row::with_capacity(2)
                .push(controls.width(Length::FillPortion(6)))
                .push(container(self.messages()).width(Length::FillPortion(5)))
                .spacing(PADDING)
                .into()
        } else {
            column::with_capacity(2)
                .push(controls)
                .push(self.messages())
                .spacing(PADDING)
                .into()
        };

        // The mark at the bottom shows that the shade can be pushed up. It is also a button.
        let mark = container(widget::space::horizontal().width(64).height(5)).class(
            theme::Container::custom(|theme| {
                container::Style::default()
                    .background(Color::from(theme.cosmic().on_bg_color()).scale_alpha(0.4))
                    .border(Border {
                        radius: 2.5.into(),
                        ..Border::default()
                    })
            }),
        );
        let mark = button::custom(container(mark).center(Length::Fill))
            .class(bare())
            .padding(0)
            .width(Length::Fill)
            .height(44)
            .on_press(Message::Close);
        // Closer to the handle than to the header, so that the handle gets a full touch target.
        let body = column::with_capacity(2)
            .push(container(body).max_height(height - 150.0))
            .push(gesture(mark).on_swipe_up(Message::Close))
            .spacing(GAP);

        let sheet = column::with_capacity(2)
            .push(gesture(self.header()).on_swipe_up(Message::Close))
            .push(body)
            .spacing(PADDING);
        let sheet = container(sheet)
            .padding([16.0, PADDING, 0.0, PADDING])
            .max_width(MAX_WIDTH)
            .width(Length::Fill)
            .max_height(height)
            .class(theme::Container::custom(|theme| {
                let background = theme.cosmic().background(false);
                let radius = theme.cosmic().corner_radii.radius_l;
                container::Style {
                    icon_color: Some(background.on.into()),
                    text_color: Some(background.on.into()),
                    background: Some(Background::Color(background.base.into())),
                    border: Border {
                        radius: [0.0, 0.0, radius[2], radius[3]].into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                }
            }));

        // Taps that nothing in the sheet uses must not reach the area behind it.
        let sheet = widget::mouse_area(sheet).on_press(Message::Tick);
        let sheet = container(sheet)
            .width(Length::Fill)
            .align_x(Alignment::Center);
        let outside = widget::mouse_area(
            container(widget::space::vertical().height(Length::Fill))
                .width(Length::Fill)
                .height(Length::Fill)
                .class(theme::Container::custom(|_| {
                    container::Style::default().background(Color::BLACK.scale_alpha(0.45))
                })),
        )
        .on_press(Message::Close);
        cosmic::iced::widget::stack![outside, sheet].into()
    }

    fn header(&self) -> Element<'_, Message> {
        let now = jiff::ZonedDateTime::now();
        let time = now
            .strftime(if self.clock_24h { "%H:%M" } else { "%-I:%M %p" })
            .to_string();
        let clock = column::with_capacity(2)
            .push(text::title1(time))
            .push(text::body(now.strftime("%A, %-d %B").to_string()));

        let mut header = row::with_capacity(6)
            .push(clock)
            .push(widget::space::horizontal().width(Length::Fill))
            .spacing(GAP)
            .align_y(Alignment::Center);
        if let Some(battery) = &self.battery {
            // The steps for which the battery applet has icons.
            let level = [95, 80, 65, 35, 20, 14, 9, 5]
                .into_iter()
                .zip([100, 90, 80, 50, 35, 20, 10, 5])
                .find(|(above, _)| battery.percent > f64::from(*above))
                .map_or(0, |(_, level)| level);
            let charging = if battery.charging { "charging-" } else { "" };
            let name = format!("cosmic-applet-battery-level-{level}-{charging}symbolic");
            header = header
                .push(symbol(&name, 24))
                .push(text::heading(format!("{:.0} %", battery.percent)))
                .push(widget::space::horizontal().width(GAP));
        }
        header
            .push(round_button("system-lock-screen-symbolic", Message::Lock))
            .push(round_button(
                "system-shutdown-symbolic",
                Message::TogglePowerMenu,
            ))
            .push(round_button(
                "preferences-system-symbolic",
                Message::Settings(None),
            ))
            .into()
    }

    fn tiles(&self) -> Element<'_, Message> {
        let mut tiles = Vec::with_capacity(Tile::ALL.len());
        for tile in Tile::ALL {
            let (on, detail, enabled) = match self.tile(tile) {
                TileState::Missing => continue,
                TileState::Disabled { detail } => (false, detail, false),
                // Taking a screenshot is not something that is on or off.
                TileState::Ready { .. } if tile == Tile::Screenshot => (false, None, true),
                TileState::Ready { on, detail } => {
                    let state = if on { fl!("on") } else { fl!("off") };
                    (on, Some(detail.unwrap_or(state)), true)
                }
            };
            let (icon_name, label) = tile_face(tile, on);
            let class = filled(if on { accent } else { plain }, radius_m);
            let message = enabled.then_some(Message::Tile(tile));
            let face = wide_button(icon_name, label, detail, class, message);
            let page = match tile {
                Tile::Tailscale => Some(Message::OpenTailscale),
                _ => tile
                    .settings_page()
                    .map(|page| Message::Settings(Some(page))),
            };
            let face = gesture(face).on_long_press(page);
            tiles.push(if enabled { face.shrinks() } else { face }.into());
        }
        grid(tiles, TILES_PER_ROW)
    }

    fn power_tiles(&self) -> Element<'_, Message> {
        let tile = |icon_name, label, class, action| {
            wide_button(
                icon_name,
                label,
                None,
                filled(class, radius_m),
                Some(Message::Power(action)),
            )
        };
        let mut tiles = vec![tile(
            "system-suspend-symbolic",
            fl!("suspend"),
            plain,
            PowerAction::Suspend,
        )];
        if self.has_osd {
            tiles.extend([
                tile(
                    "system-reboot-symbolic",
                    fl!("restart"),
                    plain,
                    PowerAction::Restart,
                ),
                tile(
                    "system-shutdown-symbolic",
                    fl!("shut-down"),
                    destructive,
                    PowerAction::ShutDown,
                ),
                tile(
                    "system-log-out-symbolic",
                    fl!("log-out"),
                    plain,
                    PowerAction::LogOut,
                ),
            ]);
        }
        tiles.push(wide_button(
            "go-previous-symbolic",
            fl!("cancel"),
            None,
            filled(plain, radius_m),
            Some(Message::TogglePowerMenu),
        ));
        grid(tiles, TILES_PER_ROW)
    }

    fn sliders(&self) -> Element<'_, Message> {
        let mut sliders = column::with_capacity(2).spacing(GAP);
        if let Some(brightness) = &self.brightness {
            // Zero turns some panels off, and then nobody can find the slider again.
            let min = (brightness.max / 100).max(1).min(brightness.max);
            let slider = widget::slider(
                min..=brightness.max,
                brightness.level.max(min),
                Message::Brightness,
            )
            .on_release(Message::BrightnessReleased)
            .height(SLIDER_HEIGHT)
            .handle_width(HANDLE)
            .handle_height(HANDLE)
            .class(slider_class(RAIL, HANDLE));
            let percent = 100.0 * f64::from(brightness.level) / f64::from(brightness.max);
            let percent = percent.round().clamp(0.0, 100.0) as u32;
            let mark = container(symbol("display-brightness-high-symbolic", 24)).center(BUTTON);
            sliders = sliders.push(slider_row(mark.into(), slider.into(), percent));
        }
        if let Some(volume) = self.volume {
            let icon_name = match volume.level {
                _ if volume.muted => "audio-volume-muted-symbolic",
                0 => "audio-volume-muted-symbolic",
                1..50 => "audio-volume-low-symbolic",
                _ => "audio-volume-high-symbolic",
            };
            let level = if volume.muted {
                0
            } else {
                volume.level.min(100)
            };
            let slider = widget::slider(0..=100u32, level, Message::Volume)
                .on_release(Message::VolumeReleased)
                .height(SLIDER_HEIGHT)
                .handle_width(HANDLE)
                .handle_height(HANDLE)
                .class(slider_class(RAIL, HANDLE));
            let mute = round_button(icon_name, Message::ToggleMute);
            sliders = sliders.push(slider_row(mute, slider.into(), level));
        }
        sliders.into()
    }

    /// What plays, and the notifications below it.
    fn messages(&self) -> Element<'_, Message> {
        column::with_capacity(2)
            .push_maybe(self.media_cards())
            .push(self.notification_list())
            .spacing(PADDING)
            .into()
    }

    /// The cards of all players, of which one is shown.
    fn media_cards<'a>(&'a self) -> Option<Element<'a, Message>> {
        let players = &self.media.players;
        let shown = players.current()?;
        let current = players.shown().position(|m| m.player == shown.player)?;
        let several = players.shown().count() > 1;
        let dots = if several { slide::DOTS_HEIGHT } else { 0.0 };
        let card = |media: &'a Media, leaves: bool| {
            let is_shown = !leaves && std::ptr::eq(media, shown);
            // A finger that moves the position goes sideways, too.
            let bar = if media.can_seek() {
                PROGRESS_HEIGHT + 4.0
            } else {
                0.0
            };
            slide::Card {
                name: Name {
                    name: media.player.clone(),
                    leaves,
                },
                content: self.media_card(media, is_shown, dots),
                bar: bar + dots,
            }
        };
        let cards = players
            .shown()
            .map(|media| card(media, false))
            .chain(self.media.leaving().map(|media| card(media, true)))
            .collect();
        let slide = slide(
            cards,
            current,
            self.motion,
            |theme| plain(theme).on.into(),
            Message::Media(Deck::Grab),
            |player| Message::Media(Deck::Show(player)),
        );
        Some(slide.into())
    }

    fn media_cover(&self, media: &Media) -> Element<'_, Message> {
        if let Some(cover) = self.media.cover(media) {
            return widget::image(cover.clone())
                .width(COVER)
                .height(COVER)
                .into();
        }
        if self.media.awaits_cover(media) {
            // Not the icon for the blink of an eye.
            return widget::space::horizontal()
                .width(COVER)
                .height(COVER)
                .into();
        }
        // Without a cover: the icon of the application that plays.
        let icon: Element<_> = match self.media.app(media).map(|app| app.icon.as_str()) {
            Some(path) if path.starts_with('/') => {
                icon::icon(icon::from_path(Path::new(path).into()))
                    .size(56)
                    .into()
            }
            Some(name) => icon::from_name(name.to_owned())
                .size(56)
                .fallback(Some(icon::IconFallback::Names(vec![
                    "multimedia-player".into(),
                ])))
                .icon()
                .into(),
            None => symbol("emblem-music-symbolic", 32).into(),
        };
        container(icon).center(COVER).into()
    }

    /// The card of one player. `dots` is the height that stays free below.
    fn media_card<'a>(
        &'a self,
        media: &'a Media,
        is_shown: bool,
        dots: f32,
    ) -> Element<'a, Message> {
        let name = match self.media.app(media) {
            Some(app) => app.name.as_str(),
            None => media.names[1].as_str(),
        };
        let title = if media.title.is_empty() {
            name
        } else {
            media.title.as_str()
        };
        let mut words = column::with_capacity(3)
            .push(one_line(text::caption(name)))
            .push(one_line(text::heading(title)))
            .spacing(2)
            .width(Length::Fill);
        if !media.artist.is_empty() {
            words = words.push(one_line(text::body(media.artist.as_str())));
        }
        let about = row::with_capacity(2)
            .push(self.media_cover(media))
            .push(words)
            .spacing(GAP)
            .align_y(Alignment::Center);
        let about = button::custom(about)
            .class(bare())
            .padding(GAP)
            .width(Length::Fill)
            .on_press(Message::OpenPlayer);

        let toggle = if media.playing {
            "media-playback-pause-symbolic"
        } else {
            "media-playback-start-symbolic"
        };
        let buttons = row::with_capacity(3)
            .push(media_button(
                "media-skip-backward-symbolic",
                plain,
                media.can_previous().then_some(Deck::Previous),
            ))
            .push(media_button(
                toggle,
                accent,
                media.can_toggle().then_some(Deck::Toggle),
            ))
            .push(media_button(
                "media-skip-forward-symbolic",
                plain,
                media.can_next().then_some(Deck::Next),
            ))
            .spacing(8);
        let top = row::with_capacity(2)
            .push(about)
            .push(buttons)
            .padding([0.0, GAP, 0.0, 0.0])
            .align_y(Alignment::Center);
        let top = gesture(top).on_swipe_up(Message::Close);

        // Outside of the gesture: a finger that moves the position may wander up.
        let card = column::with_capacity(2)
            .push(top)
            .push_maybe(self.media_progress(media, is_shown));
        container(card)
            .padding([0.0, 0.0, dots, 0.0])
            .width(Length::Fill)
            // Another player may have more to show.
            .align_y(Alignment::Center)
            .class(card_class())
            .into()
    }

    fn media_progress(&self, media: &Media, is_shown: bool) -> Option<Element<'_, Message>> {
        let (position, length) = media.progress(Instant::now())?;
        let dragged = self.media.dragged.filter(|_| is_shown);
        let position = dragged.unwrap_or(position).min(length);
        let time = |seconds, align| {
            container(text::caption(time(seconds)))
                .width(if length < 3600 { 40.0 } else { 56.0 })
                .align_x(align)
        };
        let bar: Element<_> = if media.can_seek() {
            widget::slider(0..=length, position, |second| {
                Message::Media(Deck::Drag(second))
            })
            .on_release(Message::Media(Deck::Dropped))
            .height(PROGRESS_HEIGHT)
            .handle_width(PROGRESS_HANDLE)
            .handle_height(PROGRESS_HANDLE)
            .class(slider_class(PROGRESS_RAIL, PROGRESS_HANDLE))
            .into()
        } else {
            let part = |weight: u32, color: fn(&Theme) -> Color| {
                container(widget::space::horizontal().height(PROGRESS_RAIL))
                    // Zero would take no share at all.
                    .width(Length::FillPortion(weight.clamp(1, 1000) as u16))
                    .class(theme::Container::custom(move |theme| {
                        container::Style::default()
                            .background(color(theme))
                            .border(Border {
                                radius: (PROGRESS_RAIL / 2.0).into(),
                                ..Border::default()
                            })
                    }))
            };
            let done = (f64::from(position) / f64::from(length) * 1000.0) as u32;
            let bar = row::with_capacity(2)
                .push(part(done, |theme| theme.cosmic().accent.base.into()))
                .push(part(1000 - done, |theme| plain(theme).pressed.into()));
            container(bar)
                .center_y(PROGRESS_HEIGHT)
                .width(Length::Fill)
                .into()
        };
        let heart = media.liked().map(heart);
        let left = if heart.is_some() { GAP } else { 16.0 };
        Some(
            row::with_capacity(4)
                .push_maybe(heart)
                .push(time(position, Alignment::Start))
                .push(bar)
                .push(time(length, Alignment::End))
                .spacing(8)
                .padding([0.0, 16.0, 4.0, left])
                .align_y(Alignment::Center)
                .into(),
        )
    }

    fn notification_list(&self) -> Element<'_, Message> {
        if self.notifications.is_empty() {
            let note = if self.has_notification_service() {
                fl!("no-notifications")
            } else {
                fl!("notifications-unavailable")
            };
            let note = container(text::body(note))
                .center_x(Length::Fill)
                .padding(PADDING);
            return gesture(note).on_swipe_up(Message::Close).into();
        }

        let clear = button::custom(container(text::body(fl!("clear-all"))).center_y(Length::Fill))
            .class(filled(plain, radius_round))
            .padding([0.0, 20.0])
            .height(48)
            .on_press(Message::ClearNotifications);
        let title = row::with_capacity(3)
            .push(text::heading(fl!("notifications")))
            .push(widget::space::horizontal().width(Length::Fill))
            .push(clear)
            .align_y(Alignment::Center);
        let cards = self.notifications.iter().map(|notification| {
            let leaves = self.leaving.contains(&notification.id);
            (notification.id, leaves, notification_card(notification))
        });
        let cards = dismiss(cards, self.motion, Message::Dismiss, Message::Gone);
        column::with_capacity(2)
            .push(title)
            .push(
                scrollable(cards).spacing(4),
            )
            .spacing(GAP)
            .into()
    }
}
