// SPDX-License-Identifier: GPL-3.0-only

//! Adding books, and the settings.

use crate::icons::Symbol;
use crate::style::{RADIUS, TOUCH, accent_text, card, flat, faint_text, labeled, line, lines, round, segment, size, strong, top_bar};
use crate::{App, Message};
use audiobooks::import::{Error, Kind, RESERVE};
use cosmic::iced::{Alignment, Length};
use cosmic::widget::{self, button, container};
use cosmic::{Apply, Element};

/// What went wrong, for people
fn explain(error: &Error) -> String {
    match error {
        Error::NoSpace { needed, free } => format!("Not enough space: it needs {}, and {} are free.", size(*needed), size(*free)),
        Error::Password => "The zip file has a password. Unpack it in Files first.".into(),
        Error::NoAudio => "There are no audio files in it.".into(),
        Error::BadArchive(_) => "The zip file is damaged. Try to download it again.".into(),
        Error::NotTheSame => "The copy was not the same as the original, so the original was kept.".into(),
        Error::Cancelled => "Cancelled. The original is where it was.".into(),
        Error::Io(err) => format!("That did not work: {err}"),
    }
}

impl App {
    pub fn import_page(&self) -> Element<'_, Message> {
        let import = &self.import;
        let mut body = widget::column::with_capacity(16).spacing(14);

        if let Some(running) = &import.running {
            let name = running.items.get(running.at).map_or("", |item| item.name.as_str());
            let of = format!("{} of {} · {} of {}", running.at + 1, running.items.len(), size(running.done.min(running.total)), size(running.total));
            body = body.push(
                container(
                    widget::column::with_capacity(4)
                        .spacing(10)
                        .push(lines(widget::text::heading(format!("Adding “{name}”")), 2))
                        .push(line(running.done as f32 / running.total as f32, 6.0))
                        .push(widget::row::with_capacity(2).align_y(Alignment::Center).push(faint_text(widget::text::caption(of)).width(Length::Fill)).push(labeled(None, "Cancel", flat(0.10, TOUCH / 2.0), Some(Message::CancelImport)))),
                )
                .padding(18)
                .width(Length::Fill)
                .class(card(RADIUS)),
            );
        }
        if !import.results.is_empty() {
            let mut list = widget::column::with_capacity(import.results.len()).spacing(10);
            for (name, result) in &import.results {
                let (symbol, text) = match result {
                    Ok(()) => (Symbol::Check, "Added to the library".to_owned()),
                    Err(err) => (Symbol::Alert, explain(err)),
                };
                let text = widget::column::with_capacity(2).width(Length::Fill).push(lines(widget::text::body(name), 1)).push(faint_text(widget::text::caption(text)));
                list = list.push(widget::row::with_capacity(2).spacing(14).align_y(Alignment::Center).push(symbol.icon(22)).push(text));
            }
            body = body.push(container(list).padding(18).width(Length::Fill).class(card(RADIUS)));
        }

        if import.running.is_none() {
            let buttons = widget::row::with_capacity(2)
                .spacing(10)
                .push(labeled(Some(Symbol::File), "Choose files", flat(0.08, TOUCH / 2.0), Some(Message::ChooseFiles)))
                .push(labeled(Some(Symbol::Folder), "Choose folders", flat(0.08, TOUCH / 2.0), Some(Message::ChooseFolders)));
            body = body.push(buttons);
            let count = import.all().count();
            if count > 0 {
                let title = if import.chosen.is_empty() { "In your downloads" } else { "Found" };
                let all = if import.picked.len() == count { "Select none" } else { "Select all" };
                let heading = widget::row::with_capacity(2).align_y(Alignment::Center).push(widget::text::title4(title).width(Length::Fill)).push(labeled(None, all, flat(0.0, TOUCH / 2.0), Some(Message::PickAll)));
                body = body.push(heading);
                let mut list = widget::column::with_capacity(count).spacing(8);
                for (at, candidate) in import.all().enumerate() {
                    let is_picked = import.picked.contains(&at);
                    let kind = match (candidate.kind, candidate.count) {
                        (Kind::Zip, _) => "Zip file".to_owned(),
                        (Kind::Folder, 1) => "Folder with 1 file".to_owned(),
                        (Kind::Folder, count) => format!("Folder with {count} files"),
                        (Kind::Files, 1) => "File".to_owned(),
                        (Kind::Files, count) => format!("{count} files"),
                    };
                    let text = widget::column::with_capacity(2).spacing(2).width(Length::Fill).push(lines(widget::text::heading(&candidate.name), 1)).push(faint_text(widget::text::caption(format!("{kind} · {}", size(candidate.size)))));
                    let sign = if is_picked { Symbol::Check } else { Symbol::Circle };
                    let row = widget::row::with_capacity(2).spacing(16).align_y(Alignment::Center).push(sign.icon(24)).push(text);
                    list = list.push(row.apply(container).center_y(Length::Fill).apply(button::custom).width(Length::Fill).height(68.0).padding([0, 18]).class(flat(if is_picked { 0.14 } else { 0.05 }, RADIUS)).on_press(Message::Pick(at)));
                }
                body = body.push(list);
            } else if !import.loading {
                body = body.push(container(faint_text(widget::text::body("Nothing in your downloads looks like an audiobook. New downloads show up here when they are complete."))).padding([24, 4]));
            }
        }

        let form = self.form(top_bar("Add audiobooks", Vec::new()), body.into());
        if import.running.is_some() || import.all().next().is_none() {
            return form;
        }
        widget::column::with_capacity(2).push(container(form).height(Length::Fill)).push(self.import_bar()).into()
    }

    /// Space and the button that starts, always in sight
    fn import_bar(&self) -> Element<'_, Message> {
        let import = &self.import;
        let (free, needed) = import.space;
        let picked = import.picked.len();
        let total: u64 = import.all().enumerate().filter(|(at, _)| import.picked.contains(at)).map(|(_, candidate)| candidate.size).sum();
        let fits = needed == 0 || needed.saturating_add(RESERVE) <= free;
        let text = match (picked, fits) {
            (0, _) => format!("{} free on this device", size(free)),
            (_, false) => format!("Too large: it needs {}, and {} are free", size(needed), size(free)),
            (_, true) => format!("{} · {} stay free", size(total), size(free - needed)),
        };
        let label = match picked {
            0 | 1 => "Add".to_owned(),
            count => format!("Add {count}"),
        };
        let keep = widget::row::with_capacity(2).spacing(12).align_y(Alignment::Center).height(TOUCH).push(widget::text::body("Keep the originals")).push(widget::toggler(import.keep).on_toggle(Message::Keep));
        let add = labeled(Some(Symbol::Add), label, strong(TOUCH / 2.0), (picked > 0 && fits).then_some(Message::StartImport));
        let space = faint_text(widget::text::body(text));
        let content: Element<'_, Message> = if self.size.width >= 700.0 {
            widget::row::with_capacity(3).spacing(20).align_y(Alignment::Center).push(space.width(Length::Fill)).push(keep).push(add).into()
        } else {
            widget::column::with_capacity(2).spacing(4).push(space).push(widget::row::with_capacity(3).align_y(Alignment::Center).push(keep).push(widget::space::horizontal()).push(add)).into()
        };
        container(container(content).max_width(900.0).width(Length::Fill)).center_x(Length::Fill).padding([12, 24]).class(crate::style::raised([0.0; 4])).into()
    }

    pub fn settings_page(&self) -> Element<'_, Message> {
        fn block<'a>(title: &'static str, content: Element<'a, Message>) -> Element<'a, Message> {
            widget::column::with_capacity(2).spacing(10).push(widget::text::title4(title)).push(container(content).padding(16).width(Length::Fill).class(card(RADIUS))).into()
        }
        let mut folders = widget::column::with_capacity(6).spacing(6);
        for (at, root) in self.roots().iter().enumerate() {
            let there = root.is_dir();
            let name = root.strip_prefix(&self.dirs.home).unwrap_or(root).display().to_string();
            let second = match (at, there) {
                (0, _) => "New books are put here",
                (_, true) => "Library folder",
                (_, false) => "Not available now. Its books and your place in them are kept.",
            };
            let mut row = widget::row::with_capacity(3)
                .spacing(14)
                .align_y(Alignment::Center)
                .push(Symbol::Folder.icon(24))
                .push(widget::column::with_capacity(2).width(Length::Fill).push(lines(widget::text::body(name), 1)).push(faint_text(widget::text::caption(second))));
            let own = self.settings.folders.iter().position(|folder| folder == root);
            row = match own {
                Some(own) if at > 0 => row.push(round(Symbol::Close, 20, TOUCH, 0.0, Some(Message::RemoveFolder(own)))),
                _ => row.push(widget::space::horizontal().width(0.0).height(TOUCH)),
            };
            folders = folders.push(row);
        }
        folders = folders.push(labeled(Some(Symbol::Add), "Add a folder", flat(0.08, TOUCH / 2.0), Some(Message::AddFolder)));

        let seconds = |values: [u32; 4], current: u32, message: fn(u32) -> Message| widget::row::with_children(values.map(|value| segment(format!("{value} s"), value == current, message(value))).into_iter().collect::<Vec<_>>()).spacing(8);
        let rewind = widget::row::with_capacity(2)
            .spacing(12)
            .align_y(Alignment::Center)
            .push(widget::column::with_capacity(2).width(Length::Fill).push(widget::text::body("Go back a little after a pause")).push(faint_text(widget::text::caption("The longer the pause, the more is repeated, up to 25 seconds."))))
            .push(widget::toggler(self.settings.rewind).on_toggle(Message::Rewind));
        let playing = widget::column::with_capacity(6)
            .spacing(10)
            .push(faint_text(widget::text::caption("Skip back")))
            .push(seconds([10, 15, 30, 60], self.settings.back, Message::SkipBack))
            .push(faint_text(widget::text::caption("Skip forward")))
            .push(seconds([10, 15, 30, 60], self.settings.forward, Message::SkipForward))
            .push(widget::space::vertical().height(4.0))
            .push(rewind);

        let mut body = widget::column::with_capacity(3).spacing(28).push(block("Library folders", folders.into())).push(block("Playing", playing.into()));
        let hidden: Vec<_> = self.library.books.iter().filter(|book| book.hidden).collect();
        if !hidden.is_empty() {
            let mut list = widget::column::with_capacity(hidden.len()).spacing(4);
            for book in hidden {
                let text = widget::column::with_capacity(2).width(Length::Fill).push(lines(widget::text::body(book.title()), 1)).push(faint_text(lines(widget::text::caption(book.author()), 1)));
                list = list.push(widget::row::with_capacity(2).spacing(12).align_y(Alignment::Center).push(text).push(labeled(Some(Symbol::Eye), "Show", flat(0.08, TOUCH / 2.0), Some(Message::Hidden(book.id.clone(), false)))));
            }
            body = body.push(block("Hidden books", list.into()));
        }
        body = body.push(accent_text(widget::text::caption(format!("Audiobooks {} · no network access, nothing leaves this device", env!("CARGO_PKG_VERSION")))));
        self.form(top_bar("Settings", Vec::new()), body.into())
    }
}
