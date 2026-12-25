// SPDX-License-Identifier: GPL-3.0-only

//! The window. In landscape the connection stays on the left and the page is on the right. In portrait the connection
//! and the devices are one page, and the others replace it.

use crate::api::Edit;
use crate::app::{App, Login, Message, Page, PingState, TransferState};
use crate::look::{
    GAP, MARGIN, TOUCH, Tone, card, choice, command, entry, faded, icon_button, line, note,
    one_line, pressable, section, switch, symbol, text_button,
};
use crate::model::{self, Phase, device_icon, device_name, exit_node_name};
use crate::types::{Device, Profile};
use crate::{files, fl};
use cosmic::iced::widget::qr_code;
use cosmic::iced::{Alignment, Color, Length};
use cosmic::widget::{self, button, column, container, row, scrollable, text};
use cosmic::{Element, theme};
use jiff::Timestamp;

const SIDE: f32 = 420.0;
const CODE: f32 = 260.0;
const ON_ICON: &str = "io.github.cosmic_ext.TabletTailscale-symbolic";
const OFF_ICON: &str = "io.github.cosmic_ext.TabletTailscale-off-symbolic";

fn stack(items: Vec<Element<'_, Message>>) -> widget::Column<'_, Message, cosmic::Theme> {
    column::with_children(items)
        .spacing(GAP)
        .width(Length::Fill)
}

/// Leaves room for the scrollbar.
fn scrolling<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    scrollable(container(content).padding([0.0, MARGIN, MARGIN, 0.0]))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn device_detail(device: &Device) -> String {
    let system = model::os_name(device);
    let state = if device.expired {
        fl!("expired")
    } else if device.online {
        fl!("online")
    } else {
        model::last_seen(device, Timestamp::now()).unwrap_or_else(|| fl!("offline"))
    };
    if system.is_empty() {
        state
    } else {
        format!("{system}  ·  {state}")
    }
}

fn device_line(device: &Device, narrow: bool) -> Element<'_, Message> {
    // Without room, the name matters more. The address is on the page of the device.
    let address = (!narrow).then(|| device.addresses.first().cloned().unwrap_or_default());
    let dot = container(widget::space::horizontal().width(10).height(10)).class(
        theme::Container::custom({
            let online = device.online;
            move |theme| {
                let cosmic = theme.cosmic();
                let color = if online {
                    Color::from(cosmic.success.base)
                } else {
                    Color::from(cosmic.on_bg_color()).scale_alpha(0.3)
                };
                container::Style::default()
                    .background(color)
                    .border(cosmic::iced::Border {
                        radius: 5.0.into(),
                        ..Default::default()
                    })
            }
        }),
    );
    let end = row::with_capacity(2)
        .push_maybe(address.map(|address| faded(text::body(address))))
        .push(dot)
        .spacing(16)
        .align_y(Alignment::Center);
    entry(
        line(
            Some(device_icon(device)),
            device_name(device).to_owned(),
            Some(device_detail(device)),
            Some(end.into()),
        ),
        Tone::Plain,
        Some(Message::Open(Page::Device(device.id.clone()))),
    )
}

fn profile_name(profile: &Profile) -> (String, Option<String>) {
    let network = &profile.network_profile;
    let network = [&network.display_name, &network.domain_name]
        .into_iter()
        .find(|name| !name.is_empty() && **name != profile.name);
    (profile.name.clone(), network.cloned())
}

/// Something that has to be done or known before anything else works
fn panel<'a>(
    icon_name: &'static str,
    title: String,
    body: String,
    rest: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let content = column::with_capacity(3 + rest.len())
        .push(symbol(icon_name, 48))
        .push(text::title3(title))
        .push(text::body(body))
        .extend(rest)
        .spacing(16)
        .max_width(560);
    card(content).padding(MARGIN).into()
}

impl App {
    pub fn window(&self) -> Element<'_, Message> {
        let content: Element<_> = if self.wide {
            row::with_capacity(2)
                .push(container(scrolling(self.side())).width(SIDE))
                .push(self.page())
                .into()
        } else if self.page == Page::Devices {
            scrolling(
                column::with_capacity(2)
                    .push(self.side())
                    .push(self.devices())
                    .spacing(MARGIN),
            )
        } else {
            self.page()
        };
        let content = container(content)
            .padding([MARGIN, 0.0, 0.0, MARGIN])
            .width(Length::Fill)
            .height(Length::Fill)
            .class(theme::Container::custom(|theme| {
                let background = theme.cosmic().background(false);
                container::Style {
                    icon_color: Some(background.on.into()),
                    text_color: Some(background.on.into()),
                    background: Some(Color::from(background.base).into()),
                    ..container::Style::default()
                }
            }));
        widget::toaster(&self.toasts, content)
    }

    fn page(&self) -> Element<'_, Message> {
        // Without a connection these pages would be empty.
        let page = match (&self.page, self.phase()) {
            (Page::Settings | Page::Account | Page::Access, _) | (_, Phase::Connected) => {
                &self.page
            }
            _ => &Page::Devices,
        };
        let (title, content) = match page {
            Page::Devices => return scrolling(self.devices()),
            Page::Device(id) => match self.now.device(id) {
                Some(device) => (device_name(device).to_owned(), self.device(device)),
                None => return scrolling(self.devices()),
            },
            Page::ExitNode => (fl!("exit-node"), self.exit_nodes()),
            Page::Settings => (fl!("settings"), self.settings()),
            Page::Files => (fl!("files"), self.files()),
            Page::Account => (fl!("account"), self.account()),
            Page::Access => (fl!("access-short"), self.access()),
        };
        let title = row::with_capacity(2)
            .push(icon_button(
                "go-previous-symbolic",
                Message::Open(Page::Devices),
            ))
            .push(one_line(text::title3(title)).width(Length::Fill))
            .spacing(8)
            .align_y(Alignment::Center);
        column::with_capacity(2)
            .push(title)
            .push(scrolling(content))
            .spacing(16)
            .into()
    }

    /// The connection and the way to the pages
    fn side(&self) -> Element<'_, Message> {
        let phase = self.phase();
        let mut items = vec![self.power()];
        if !matches!(phase, Phase::Unknown | Phase::NotRunning | Phase::NoAccess)
            && !self.may_change()
        {
            let show = line(
                Some("dialog-warning-symbolic"),
                fl!("access-short"),
                Some(fl!("access-show")),
                None,
            );
            items.push(entry(show, Tone::Plain, Some(Message::Open(Page::Access))));
        }
        if phase == Phase::Connected {
            items.push(self.this_device());
        }
        items.push(self.pages(phase));
        stack(items).into()
    }

    fn power(&self) -> Element<'_, Message> {
        let phase = self.phase();
        let on = self.target.unwrap_or(phase.is_on());
        // While tailscaled works on it, say where it goes.
        let title = match self.target {
            Some(true) if phase == Phase::Off => fl!("connecting"),
            _ if phase == Phase::Connected && !self.now.tailnet().is_empty() => {
                fl!("connected-as", tailnet = self.now.tailnet())
            }
            _ => self.now.summary(),
        };
        let detail = match phase {
            Phase::Connected => self.now.warnings.first().map_or_else(
                || match self.now.exit_node() {
                    Some(node) if node.online => {
                        Some(fl!("exit-node-note", name = exit_node_name(node)))
                    }
                    Some(node) => Some(fl!("exit-node-offline-note", name = exit_node_name(node))),
                    None => self
                        .now
                        .lacks_exit_node()
                        .then(|| fl!("exit-node-gone-note")),
                },
                |warning| Some(fl!("warning", text = warning.as_str())),
            ),
            _ => None,
        };
        let usable = phase.can_toggle() || phase == Phase::NeedsLogin;
        let mut switch = widget::toggler(on).size(44.0);
        if usable {
            switch = switch.on_toggle(Message::Toggle);
        }
        let words = column::with_capacity(2)
            .push(text::title2(fl!("app")))
            .push(text::heading(title))
            .spacing(4)
            .width(Length::Fill);
        let top = row::with_capacity(2)
            .push(words)
            .push(switch)
            .spacing(16)
            .align_y(Alignment::Center);
        let face = column::with_capacity(2)
            .push(top)
            .push_maybe(detail.map(note))
            .spacing(GAP);
        let tone = if on { Tone::Selected } else { Tone::Plain };
        button::custom(face)
            .class(pressable(tone, false))
            .padding([22.0, 20.0])
            .width(Length::Fill)
            .on_press_maybe(usable.then_some(Message::Toggle(!on)))
            .into()
    }

    fn this_device(&self) -> Element<'_, Message> {
        let this = &self.now.status.this;
        let copy = |value: String| {
            let face = row::with_capacity(2)
                .push(one_line(text::body(value.clone())).width(Length::Fill))
                .push(symbol("edit-copy-symbolic", 20))
                .spacing(GAP)
                .align_y(Alignment::Center);
            button::custom(container(face).center_y(Length::Fill))
                .class(pressable(Tone::Bare, false))
                .padding([0.0, 18.0])
                .width(Length::Fill)
                .height(TOUCH)
                .on_press(Message::Copy(value))
                .into()
        };
        let title = row::with_capacity(2)
            .push(symbol("tablet-symbolic", 20))
            .push(text::heading(fl!("this-device")))
            .spacing(GAP)
            .align_y(Alignment::Center);
        let mut lines: Vec<Element<_>> =
            vec![container(title).padding([14.0, 18.0, 4.0, 18.0]).into()];
        lines.push(copy(device_name(this).to_owned()));
        lines.extend(this.addresses.iter().cloned().map(copy));
        card(column::with_children(lines))
            .padding([0.0, 0.0, 6.0, 0.0])
            .into()
    }

    fn pages(&self, phase: Phase) -> Element<'_, Message> {
        let link = |icon_name, title, detail, page: Page| {
            let tone = if self.wide && self.page == page {
                Tone::Selected
            } else {
                Tone::Plain
            };
            let next = symbol("go-next-symbolic", 20).into();
            let face = line(Some(icon_name), title, detail, Some(next));
            entry(face, tone, Some(Message::Open(page)))
        };
        let mut links = Vec::with_capacity(4);
        if phase == Phase::Connected {
            let node = self
                .now
                .exit_node()
                .map_or_else(|| fl!("exit-none"), exit_node_name);
            links.push(link(
                "network-workgroup-symbolic",
                fl!("exit-node"),
                Some(node),
                Page::ExitNode,
            ));
            let waiting = match self.files.len() {
                0 => None,
                count => Some(fl!("files-waiting", count = count)),
            };
            links.push(link(
                "folder-download-symbolic",
                fl!("files"),
                waiting,
                Page::Files,
            ));
        }
        if !matches!(
            phase,
            Phase::Unknown | Phase::NotRunning | Phase::NoAccess | Phase::InUseByOther
        ) {
            links.push(link(
                "emblem-system-symbolic",
                fl!("settings"),
                None,
                Page::Settings,
            ));
            if phase != Phase::NeedsLogin || !self.profiles.is_empty() {
                links.push(link(
                    "system-users-symbolic",
                    fl!("account"),
                    None,
                    Page::Account,
                ));
            }
        }
        if self.wide {
            return stack(links).into();
        }
        if self.narrow {
            return links
                .into_iter()
                .fold(column::with_capacity(4).spacing(GAP), column::Column::push)
                .into();
        }
        // Two beside each other in portrait, so that the devices are on the same screen.
        let mut rows = column::with_capacity(2).spacing(GAP);
        let mut links = links.into_iter();
        while let Some(first) = links.next() {
            let line = row::with_capacity(2).push(first).push_maybe(links.next());
            rows = rows.push(line.spacing(GAP));
        }
        rows.into()
    }

    /// The devices, or why there are none
    fn devices(&self) -> Element<'_, Message> {
        match self.phase() {
            Phase::Connected => self.device_list(),
            Phase::NeedsLogin => self.sign_in(),
            Phase::NeedsApproval => panel(
                "security-high-symbolic",
                fl!("approval-title"),
                fl!("approval-body"),
                vec![],
            ),
            Phase::NotRunning => panel(
                "network-error-symbolic",
                fl!("daemon-title"),
                fl!("daemon-body"),
                vec![command("sudo systemctl start tailscaled")],
            ),
            Phase::NoAccess => panel(
                "network-error-symbolic",
                fl!("no-access"),
                fl!("socket-body"),
                vec![],
            ),
            Phase::InUseByOther => panel(
                "system-users-symbolic",
                fl!("in-use"),
                fl!("in-use-body"),
                vec![],
            ),
            Phase::Off if self.target != Some(true) => panel(
                OFF_ICON,
                fl!("off-title"),
                fl!("off-note"),
                vec![text_button(
                    None,
                    fl!("connect"),
                    Tone::Accent,
                    Some(Message::Toggle(true)),
                )],
            ),
            Phase::Off | Phase::Connecting => {
                panel(ON_ICON, fl!("connecting"), fl!("connecting-note"), vec![])
            }
            Phase::Unknown => widget::space().into(),
        }
    }

    fn device_list(&self) -> Element<'_, Message> {
        let all = self.now.devices("");
        let online = all.iter().filter(|device| device.online).count();
        let total = all.len();
        let title = row::with_capacity(2)
            .push(text::title3(fl!("devices")).width(Length::Fill))
            .push_maybe(
                (total > 0).then(|| note(fl!("devices-online", online = online, total = total))),
            )
            .align_y(Alignment::Center);
        let mut items: Vec<Element<_>> = vec![title.into()];
        if total == 0 {
            items.push(note(fl!("no-devices")));
            return stack(items).into();
        }
        let mut search = widget::search_input(fl!("search"), self.search.as_str())
            .on_input(Message::Search)
            .padding([14, 16])
            .width(Length::Fill);
        if !self.search.is_empty() {
            search = search.on_clear(Message::Search(String::new()));
        }
        items.push(search.into());
        let found = if self.search.is_empty() {
            all
        } else {
            self.now.devices(&self.search)
        };
        if found.is_empty() {
            items.push(note(fl!("no-match")));
        }
        items.extend(
            found
                .into_iter()
                .map(|device| device_line(device, self.narrow)),
        );
        stack(items).into()
    }

    fn sign_in(&self) -> Element<'_, Message> {
        let Some(login) = self.login else {
            let buttons = column::with_capacity(2)
                .push(text_button(
                    Some("web-browser-symbolic"),
                    fl!("login-here"),
                    Tone::Accent,
                    Some(Message::Login(Login::Here)),
                ))
                .push(text_button(
                    Some("smartphone-symbolic"),
                    fl!("login-phone"),
                    Tone::Plain,
                    Some(Message::Login(Login::Phone)),
                ))
                .spacing(GAP);
            return panel(
                "dialog-password-symbolic",
                fl!("login-title"),
                fl!("login-body"),
                vec![buttons.into()],
            );
        };
        let cancel = text_button(None, fl!("cancel"), Tone::Plain, Some(Message::Cancel));
        let Some((url, code)) = &self.code else {
            let text = if self.login_slow {
                fl!("login-slow")
            } else {
                fl!("login-wait")
            };
            return panel(
                "dialog-password-symbolic",
                fl!("login-title"),
                text,
                vec![cancel],
            );
        };
        // Cameras need dark on light, whatever the theme is.
        let code = qr_code(code).total_size(CODE).style(|_| qr_code::Style {
            cell: Color::BLACK,
            background: Color::WHITE,
        });
        let open = if login == Login::Here {
            Tone::Plain
        } else {
            Tone::Accent
        };
        let buttons = widget::flex_row(vec![
            text_button(
                Some("web-browser-symbolic"),
                fl!("login-open"),
                open,
                Some(Message::OpenLogin),
            ),
            text_button(
                Some("edit-copy-symbolic"),
                fl!("login-copy"),
                Tone::Plain,
                Some(Message::Copy(url.clone())),
            ),
            cancel,
        ])
        .row_spacing(12)
        .column_spacing(12);
        panel(
            "dialog-password-symbolic",
            fl!("login-title"),
            fl!("login-scan"),
            vec![code.into(), buttons.into()],
        )
    }

    fn device<'a>(&'a self, device: &'a Device) -> Element<'a, Message> {
        let action = |icon_name, title, detail, message| {
            entry(
                line(Some(icon_name), title, detail, None),
                Tone::Plain,
                message,
            )
        };
        let mut about = vec![note(device_detail(device))];
        if device.user_id != self.now.status.this.user_id
            && device.tags.is_empty()
            && let Some(owner) = self.now.owner(device)
        {
            about.push(note(fl!("shared-by", name = owner)));
        }
        let mut items = vec![
            container(column::with_children(about).spacing(4))
                .padding([0.0, 4.0])
                .into(),
        ];

        for address in &device.addresses {
            let copy = Some(Message::Copy(address.clone()));
            items.push(action(
                "edit-copy-symbolic",
                fl!("copy-address"),
                Some(address.clone()),
                copy,
            ));
        }
        let name = device.dns_name.trim_end_matches('.');
        if !name.is_empty() {
            let copy = Some(Message::Copy(name.to_owned()));
            items.push(action(
                "edit-copy-symbolic",
                fl!("copy-name"),
                Some(name.to_owned()),
                copy,
            ));
        }
        if let Some(address) = device.addresses.first() {
            let result = match &self.ping {
                Some((id, state)) if *id == device.id => ping_text(state),
                _ => fl!("ping-note"),
            };
            let ping = Message::Ping(device.id.clone(), address.clone());
            items.push(action(
                "network-transmit-receive-symbolic",
                fl!("ping"),
                Some(result),
                Some(ping),
            ));
        }
        if let Some(target) = self.now.target(device) {
            items.push(self.ssh(target.clone()));
            items.push(action(
                "web-browser-symbolic",
                fl!("browse"),
                Some(fl!("browse-note")),
                Some(Message::Browse(target)),
            ));
        }
        let can_receive = model::can_receive_files(device);
        let send = if can_receive {
            fl!("send-note")
        } else {
            fl!("send-unavailable")
        };
        items.push(action(
            "document-send-symbolic",
            fl!("send"),
            Some(send),
            can_receive.then(|| Message::ChooseFiles(device.id.clone())),
        ));
        items.extend(self.transfer_list(Some(&device.id)));
        if device.exit_node_option {
            let chosen = self.now.prefs.exit_node_id == device.id;
            let id = (!chosen).then(|| device.id.clone());
            items.push(switch(
                fl!("use-exit-node"),
                fl!("exit-node-body"),
                chosen,
                move |_| Message::Edit(Edit::ExitNode(id.clone())),
            ));
        }
        stack(items).into()
    }

    fn ssh(&self, target: String) -> Element<'_, Message> {
        let user = widget::text_input(fl!("ssh-user"), self.ssh_user.as_str())
            .on_input(Message::SshUser)
            .padding([12, 14])
            .width(if self.narrow {
                Length::Fill
            } else {
                Length::Fixed(180.0)
            });
        let words = column::with_capacity(2)
            .push(one_line(text::heading(fl!("ssh"))))
            .push(faded(text::body(fl!("ssh-note"))))
            .spacing(2);
        let press = button::custom(
            container(
                row::with_capacity(2)
                    .push(symbol("utilities-terminal-symbolic", 24))
                    .push(words)
                    .spacing(16)
                    .align_y(Alignment::Center),
            )
            .center_y(Length::Fill)
            .width(Length::Fill),
        )
        .class(pressable(Tone::Bare, false))
        .padding([0.0, 18.0])
        .width(Length::Fill)
        .height(crate::look::ROW)
        .on_press(Message::Ssh(target));
        if self.narrow {
            let user = container(user).padding([0.0, 18.0, 12.0, 18.0]);
            return card(column::with_capacity(2).push(press).push(user)).into();
        }
        card(
            row::with_capacity(2)
                .push(press)
                .push(user)
                .align_y(Alignment::Center),
        )
        .padding([0.0, 18.0, 0.0, 0.0])
        .into()
    }

    fn exit_nodes(&self) -> Element<'_, Message> {
        let current = self.now.prefs.exit_node_id.as_str();
        let node = |device: &Device, name: String| {
            let chosen = current == device.id;
            let detail = (!device.online).then(|| fl!("offline"));
            // Choosing one that is offline would cut the tablet off.
            let message = device
                .online
                .then(|| Message::Edit(Edit::ExitNode(Some(device.id.clone()))));
            choice(name, detail, chosen, message)
        };
        let mut items = vec![
            note(fl!("exit-node-body")),
            choice(
                fl!("exit-none"),
                Some(fl!("exit-none-note")),
                current.is_empty(),
                Some(Message::Edit(Edit::ExitNode(None))),
            ),
        ];
        let suggested = self.suggested.as_deref().filter(|id| !id.is_empty());
        if let Some(device) = suggested.and_then(|id| self.now.device(id)) {
            items.push(section(fl!("exit-suggested")));
            items.push(node(device, exit_node_name(device)));
        }
        let own = self.now.own_exit_nodes();
        let countries = self.now.mullvad();
        if own.is_empty() && countries.is_empty() {
            items.push(note(fl!("exit-empty")));
        }
        if !own.is_empty() {
            items.push(section(fl!("exit-own")));
            items.extend(
                own.iter()
                    .map(|device| node(device, device_name(device).to_owned())),
            );
        }
        items.push(switch(
            fl!("lan-access"),
            fl!("lan-access-note"),
            self.now.prefs.lan_access,
            |on| Message::Edit(Edit::LanAccess(on)),
        ));
        if !countries.is_empty() {
            items.push(section(fl!("exit-mullvad")));
            for country in &countries {
                // One city needs no list of its own.
                if let [only] = country.cities.as_slice() {
                    items.push(node(only, exit_node_name(only)));
                    continue;
                }
                let chosen = country.cities.iter().find(|city| city.id == current);
                let open = self.country.as_deref() == Some(country.name);
                let detail = chosen.map_or_else(
                    || fl!("exit-cities", count = country.cities.len()),
                    |city| exit_node_name(city),
                );
                let icon_name = if open {
                    "go-up-symbolic"
                } else {
                    "go-down-symbolic"
                };
                let more = symbol(icon_name, 20).into();
                let face = line(None, country.name.to_owned(), Some(detail), Some(more));
                let tone = if chosen.is_some() {
                    Tone::Selected
                } else {
                    Tone::Plain
                };
                items.push(entry(
                    face,
                    tone,
                    Some(Message::Country(country.name.to_owned())),
                ));
                if open {
                    let cities = country.cities.iter().map(|city| {
                        let place = city.location.as_ref().map_or("", |place| &place.city);
                        node(city, place.to_owned())
                    });
                    let cities = stack(cities.collect());
                    items.push(container(cities).padding([0.0, 0.0, 0.0, 32.0]).into());
                }
            }
        }
        stack(items).into()
    }

    fn settings(&self) -> Element<'_, Message> {
        let prefs = &self.now.prefs;
        stack(vec![
            switch(
                fl!("magic-dns"),
                fl!("magic-dns-note"),
                prefs.magic_dns,
                |on| Message::Edit(Edit::MagicDns(on)),
            ),
            switch(fl!("routes"), fl!("routes-note"), prefs.route_all, |on| {
                Message::Edit(Edit::AcceptRoutes(on))
            }),
            switch(
                fl!("incoming"),
                fl!("incoming-note"),
                !prefs.shields_up,
                |on| Message::Edit(Edit::ShieldsUp(!on)),
            ),
        ])
        .into()
    }

    fn transfer_list(&self, device: Option<&str>) -> Vec<Element<'_, Message>> {
        self.transfers
            .iter()
            .filter(|transfer| device.is_none_or(|id| transfer.device == id))
            .map(|transfer| {
                let name = transfer.name.as_str();
                let (words, part) = match transfer.state {
                    TransferState::Running(part) => (fl!("sending", name = name), Some(part)),
                    TransferState::Done => (fl!("sent", name = name), None),
                    TransferState::Failed => (fl!("send-failed", name = name), None),
                };
                let bar = part.map(|part| {
                    widget::determinate_linear(part)
                        .width(Length::Fill)
                        .girth(Length::Fixed(6.0))
                });
                let content = column::with_capacity(2)
                    .push(one_line(text::body(words)))
                    .push_maybe(bar)
                    .spacing(10);
                card(content).padding(18).into()
            })
            .collect()
    }

    fn files(&self) -> Element<'_, Message> {
        let folder = files::folder();
        let folder = dirs::home_dir()
            .and_then(|home| Some(format!("~/{}", folder.strip_prefix(home).ok()?.display())))
            .unwrap_or_else(|| folder.display().to_string());
        let mut items = vec![
            note(fl!("files-body")),
            note(fl!("files-target", folder = folder)),
        ];
        if !self.may_change() {
            items.push(self.access());
            return stack(items).into();
        }
        if self.files.is_empty() {
            items.push(section(fl!("files-none")));
        } else {
            items.extend(self.files.iter().map(|file| {
                let face = line(
                    Some("x-office-document-symbolic"),
                    file.name.clone(),
                    Some(files::size_text(file.size)),
                    None,
                );
                card(face).padding([12.0, 18.0]).into()
            }));
            let label = if self.receiving {
                fl!("files-saving")
            } else {
                fl!("files-save")
            };
            items.push(text_button(
                Some("folder-download-symbolic"),
                label,
                Tone::Accent,
                (!self.receiving).then_some(Message::Receive),
            ));
        }
        let sending = self.transfer_list(None);
        if !sending.is_empty() {
            items.push(section(fl!("files-sending")));
            items.extend(sending);
        }
        stack(items).into()
    }

    fn account(&self) -> Element<'_, Message> {
        let mut items = Vec::new();
        if self.profiles.len() > 1 {
            items.push(note(fl!("accounts-body")));
        }
        items.extend(
            self.profiles
                .iter()
                .filter(|x| !x.name.is_empty())
                .map(|profile| {
                    let (name, network) = profile_name(profile);
                    // Without a sign-in the current account is a new one that has no name yet.
                    let chosen = profile.id == self.profile && self.phase() != Phase::NeedsLogin;
                    let message = (!chosen).then(|| Message::SwitchProfile(profile.id.clone()));
                    let detail = if chosen {
                        Some(fl!("account-active"))
                    } else {
                        network
                    };
                    // The current one stays readable, although pressing it does nothing.
                    choice(
                        name,
                        detail,
                        chosen,
                        message.or(Some(Message::Open(Page::Account))),
                    )
                }),
        );
        if self.phase() != Phase::NeedsLogin {
            items.push(text_button(
                Some("list-add-symbolic"),
                fl!("account-add"),
                Tone::Plain,
                Some(Message::AddProfile),
            ));
            items.push(note(fl!("account-operator")));
            items.push(text_button(
                Some("system-log-out-symbolic"),
                fl!("logout"),
                Tone::Destructive,
                Some(Message::AskLogout),
            ));
        }
        stack(items).into()
    }

    fn access(&self) -> Element<'_, Message> {
        panel(
            "dialog-warning-symbolic",
            fl!("access-title"),
            fl!("access-body"),
            vec![
                text_button(
                    Some("dialog-password-symbolic"),
                    fl!("access-allow"),
                    Tone::Accent,
                    (!self.granting).then_some(Message::Grant),
                ),
                note(fl!("access-command")),
                command(&self.operator_command()),
            ],
        )
    }

    pub fn view_logout(&self) -> Element<'_, Message> {
        widget::dialog()
            .title(fl!("logout-title"))
            .body(fl!("logout-body"))
            .control(text::body(fl!("logout-operator")))
            .primary_action(text_button(
                None,
                fl!("logout"),
                Tone::Destructive,
                Some(Message::Logout),
            ))
            .secondary_action(text_button(
                None,
                fl!("cancel"),
                Tone::Plain,
                Some(Message::Cancel),
            ))
            .into()
    }
}

fn ping_text(state: &PingState) -> String {
    match state {
        PingState::Waiting => fl!("ping-running"),
        PingState::None => fl!("ping-none"),
        PingState::Answer(ping) => {
            let ms = format!("{:.0}", (ping.latency_seconds * 1000.0).max(1.0));
            if !ping.endpoint.is_empty() {
                fl!("ping-direct", ms = ms)
            } else if !ping.peer_relay.is_empty() {
                fl!("ping-peer-relay", ms = ms)
            } else {
                fl!("ping-relay", ms = ms, region = ping.region.as_str())
            }
        }
    }
}
