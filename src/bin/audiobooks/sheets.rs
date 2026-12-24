// SPDX-License-Identifier: GPL-3.0-only

//! What comes up from the bottom, and the pages that change a book.

use crate::icons::Symbol;
use crate::style::{RADIUS, TOUCH, accent_text, card, choice, clock, cover, duration, entry, faint_text, flat, labeled, large_cover, lines, page, raised, round, segment, slider_class, strong, top_bar};
use crate::{App, Field, Message, Page, Sheet};
use audiobooks::audio::engine::{MAX_BOOST, MAX_SPEED, MIN_SPEED};
use audiobooks::protocol::{Command, Sleep, chapter_range, chapter_title, now_ms};
use audiobooks::settings::Sort;
use cosmic::iced::widget::scrollable::{Direction, Scrollbar};
use cosmic::iced::widget::scrollable;
use cosmic::iced::{Alignment, Background, Color, Length};
use cosmic::widget::{self, button, container};
use cosmic::{Apply, Element, theme};
use std::path::Path;

/// Height of a chapter in the list
pub const ROW: f32 = 56.0;

pub fn list_id() -> widget::Id {
    widget::Id::new("chapters")
}

/// Asks before something is lost.
fn question<'a>(title: String, text: String, yes: &'a str, message: Message) -> Vec<Element<'a, Message>> {
    vec![
        widget::text::title4(title).into(),
        faint_text(widget::text::body(text)).into(),
        widget::row::with_capacity(3)
            .spacing(10)
            .push(widget::space::horizontal())
            .push(labeled(None, "Cancel", flat(0.10, TOUCH / 2.0), Some(Message::Back)))
            .push(labeled(None, yes, theme::Button::Destructive, Some(message)))
            .into(),
    ]
}

impl App {
    /// A sheet at the bottom of the window. `rest` is how much of it is still outside.
    pub fn sheet<'a>(&'a self, sheet: &'a Sheet, rest: f32) -> Element<'a, Message> {
        let mut has_list = false;
        let content: Vec<Element<'_, Message>> = match sheet {
            Sheet::Sort => {
                let mut all = vec![widget::text::title4("Sort by").into()];
                for (label, sort) in [("Last played", Sort::Recent), ("Title", Sort::Title), ("Author", Sort::Author), ("Series", Sort::Series)] {
                    all.push(entry(if self.settings.sort == sort { Symbol::Check } else { Symbol::Circle }, label, Message::Sort(sort)));
                }
                all.push(widget::divider::horizontal::default().into());
                all.push(entry(Symbol::List, "Select books", Message::SelectMode(true)));
                all
            }
            Sheet::Chapters => {
                has_list = true;
                self.chapter_list()
            }
            Sheet::Speed => self.speed_sheet(),
            Sheet::Sleep => self.sleep_sheet(),
            Sheet::Bookmarks => {
                has_list = true;
                self.bookmark_list()
            }
            Sheet::Book(id) => self.book_menu(id),
            Sheet::Trash(id) => {
                let book = self.library.book(id);
                let count = book.map_or(0, |book| book.files.len());
                let size: u64 = book.into_iter().flat_map(|book| book.paths()).filter_map(|path| self.library.files.get(&path)).map(|info| info.size).sum();
                let files = if count == 1 { "Its file".to_owned() } else { format!("Its {count} files") };
                question(
                    format!("Delete “{}”?", book.map_or("", |book| book.title())),
                    format!("{files} ({}) will be moved to the trash. They can be restored from there until it is emptied.", crate::style::size(size)),
                    "Move to trash",
                    Message::Trash(id.clone()),
                )
            }
            Sheet::Forget(id) => question(
                format!("Forget “{}”?", self.library.book(id).map_or("", |book| book.title())),
                "Your place in the book and its bookmarks are deleted. If the files come back, the book starts from the beginning.".into(),
                "Forget",
                Message::Forget(id.clone()),
            ),
        };
        let width = self.size.width.min(560.0);
        let mut column = widget::column::with_capacity(content.len()).spacing(if has_list { 8 } else { 10 }).width(Length::Fill);
        for element in content {
            column = column.push(element);
        }
        let column = container(column).padding([20, 20, 24, 20]).width(width).max_height(self.size.height * 0.82).class(raised([22.0, 22.0, 0.0, 0.0]));
        // Taps on the sheet itself do not close it.
        let panel = widget::mouse_area(column).on_press(Message::Ignore);
        let panel = crate::slide::slide(panel, rest);
        let shade = container(panel).width(Length::Fill).height(Length::Fill).align_x(Alignment::Center).align_y(Alignment::End).class(theme::Container::custom(move |_| container::Style {
            background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.5 * (1.0 - rest)))),
            ..Default::default()
        }));
        widget::mouse_area(shade).on_press(Message::Back).into()
    }

    fn chapter_list(&self) -> Vec<Element<'_, Message>> {
        let Some((book, details)) = self.open_details() else { return Vec::new() };
        let current = self.chapter_of(&book.id).0;
        let mut column = widget::column::with_capacity(details.chapters.len());
        for (index, _) in details.chapters.iter().enumerate() {
            let (start, end) = chapter_range(&details.chapters, index, book.duration);
            let title = lines(widget::text::body(chapter_title(&details.chapters, index)), 1);
            let title = if index == current { accent_text(title) } else { title };
            let row = widget::row::with_capacity(2).spacing(12).align_y(Alignment::Center).push(title.width(Length::Fill)).push(faint_text(widget::text::caption(clock(end - start))));
            column = column.push(row.apply(container).center_y(Length::Fill).apply(button::custom).width(Length::Fill).height(ROW).padding([0, 14]).class(flat(if index == current { 0.08 } else { 0.0 }, RADIUS)).on_press(Message::Go(start)));
        }
        vec![widget::text::title4(format!("{} chapters", details.chapters.len())).into(), scrollable(column).id(list_id()).direction(Direction::Vertical(Scrollbar::hidden())).width(Length::Fill).into()]
    }

    fn bookmark_list(&self) -> Vec<Element<'_, Message>> {
        let Some((book, details)) = self.open_details() else { return Vec::new() };
        let position = self.position_of(&book.id);
        let input = widget::text_input::text_input("Note, if you like", &self.note).on_input(Message::Note).on_submit(|_| Message::AddBookmark).padding([12, 16]).width(Length::Fill);
        let add = widget::row::with_capacity(2).spacing(10).align_y(Alignment::Center).push(input).push(labeled(Some(Symbol::Bookmark), format!("Save {}", clock(position)), strong(TOUCH / 2.0), Some(Message::AddBookmark)));
        let mut all = vec![widget::text::title4("Bookmarks").into(), add.into()];
        if details.bookmarks.is_empty() {
            all.push(faint_text(widget::text::body("Nothing is saved in this book yet.")).into());
            return all;
        }
        let mut column = widget::column::with_capacity(details.bookmarks.len());
        for (at, bookmark) in details.bookmarks.iter().enumerate() {
            let index = audiobooks::protocol::chapter_at(&details.chapters, bookmark.position);
            let place = format!("{} · {}", clock(bookmark.position), chapter_title(&details.chapters, index));
            let mut text = widget::column::with_capacity(2).width(Length::Fill);
            if bookmark.note.is_empty() {
                text = text.push(lines(widget::text::body(place), 1));
            } else {
                text = text.push(lines(widget::text::body(&bookmark.note), 2)).push(faint_text(lines(widget::text::caption(place), 1)));
            }
            let row = text.apply(container).center_y(Length::Fill).apply(button::custom).width(Length::Fill).height(64.0).padding([0, 14]).class(flat(0.0, RADIUS)).on_press(Message::Go(bookmark.position));
            column = column.push(widget::row::with_capacity(2).align_y(Alignment::Center).push(row).push(round(Symbol::Trash, 20, TOUCH, 0.0, Some(Message::DeleteBookmark(at)))));
        }
        all.push(scrollable(column).direction(Direction::Vertical(Scrollbar::hidden())).width(Length::Fill).into());
        all
    }

    fn speed_sheet(&self) -> Vec<Element<'_, Message>> {
        let progress = self.open_book_id().and_then(|id| if id == self.state.book { Some((self.state.speed, self.state.boost)) } else { self.progress.get(&id).map(|progress| (progress.speed, progress.boost)) });
        let (speed, boost) = progress.unwrap_or((1.0, 0.0));
        let speed = self.speed_drag.unwrap_or(speed);
        let boost = self.boost_drag.unwrap_or(boost);
        let step = |symbol: &'static str, by: f32| widget::text::title3(symbol).apply(container).center(Length::Fill).apply(button::custom).width(TOUCH).height(TOUCH).padding(0).class(flat(0.08, TOUCH / 2.0)).on_press(Message::Player(Command::Speed((speed + by).clamp(MIN_SPEED, MAX_SPEED))));
        let slider = widget::slider(MIN_SPEED..=MAX_SPEED, speed, Message::SpeedDrag).step(0.05_f32).height(TOUCH).class(slider_class()).on_release(Message::Release);
        let presets = [0.8_f32, 1.0, 1.2, 1.5, 1.75, 2.0].map(|value| segment(format!("{value}×"), (value - speed).abs() < 0.01, Message::Player(Command::Speed(value))));
        let heading = |label: &'static str, value: String| widget::row::with_capacity(3).align_y(Alignment::Center).push(widget::text::title4(label)).push(widget::space::horizontal()).push(accent_text(widget::text::title4(value)));
        vec![
            heading("Speed", format!("{speed:.2}×")).into(),
            widget::row::with_capacity(3).spacing(14).align_y(Alignment::Center).push(step("−", -0.05)).push(slider).push(step("+", 0.05)).into(),
            widget::row::with_children(presets.into_iter().collect::<Vec<_>>()).spacing(8).into(),
            widget::space::vertical().height(10.0).into(),
            heading("Louder", if boost < 0.5 { "Off".into() } else { format!("+{boost:.0} dB") }).into(),
            widget::slider(0.0..=MAX_BOOST, boost, Message::BoostDrag).step(1.0_f32).height(TOUCH).class(slider_class()).on_release(Message::Release).into(),
            faint_text(widget::text::caption("For quiet recordings. Speed and loudness are kept for each book.")).into(),
        ]
    }

    fn sleep_sheet(&self) -> Vec<Element<'_, Message>> {
        let sleep = self.state.sleep;
        let minutes = |minutes: u32| segment(format!("{minutes} min"), sleep == Some(Sleep::Minutes(minutes)), Message::Player(Command::Sleep(Some(Sleep::Minutes(minutes)))));
        let row = |values: [u32; 4]| widget::row::with_children(values.map(minutes).into_iter().collect::<Vec<_>>()).spacing(8);
        let mut all = vec![
            widget::text::title4("Sleep timer").into(),
            row([5, 10, 15, 20]).into(),
            row([30, 45, 60, 90]).into(),
            segment("End of the chapter", sleep == Some(Sleep::Chapter), Message::Player(Command::Sleep(Some(Sleep::Chapter)))),
        ];
        match sleep {
            Some(Sleep::Minutes(_)) => {
                let left = self.state.sleep_left_at(now_ms());
                all.push(faint_text(widget::text::body(format!("The sound fades out in {}. The timer waits while the book is paused.", duration(left)))).into());
            }
            Some(Sleep::Chapter) => all.push(faint_text(widget::text::body("The sound fades out at the end of this chapter.")).into()),
            None => {}
        }
        if sleep.is_some() {
            all.push(labeled(Some(Symbol::Close), "Turn off", flat(0.10, TOUCH / 2.0), Some(Message::Player(Command::Sleep(None)))).into());
        }
        all
    }

    fn book_menu(&self, id: &str) -> Vec<Element<'_, Message>> {
        let Some(book) = self.library.book(id) else { return Vec::new() };
        let id = || book.id.clone();
        let is_loaded = self.state.book == book.id;
        let finished = if is_loaded { self.state.finished } else { self.progress.get(&book.id).is_some_and(|progress| progress.finished) };
        let mut all = vec![lines(widget::text::title4(book.title()), 2).into()];
        let place = book.folder();
        let place = place.strip_prefix(&self.dirs.home).unwrap_or(&place).display().to_string();
        let files = if book.files.len() == 1 { "1 file".to_owned() } else { format!("{} files", book.files.len()) };
        all.push(faint_text(lines(widget::text::caption(format!("{} · {files} in {place}", duration(book.duration))), 2)).into());
        all.push(entry(Symbol::Edit, "Edit title, author and cover", Message::Open(Page::Edit(id()))));
        all.push(entry(Symbol::Split, if book.files.len() > 1 { "Files and splitting" } else { "File" }, Message::Open(Page::Parts(id()))));
        if finished {
            all.push(entry(Symbol::Rewind, "Mark as not finished", Message::SetFinished(id(), false)));
        } else {
            all.push(entry(Symbol::Check, "Mark as finished", Message::SetFinished(id(), true)));
        }
        all.push(entry(Symbol::Previous, "Back to the beginning", Message::Restart(id())));
        if is_loaded {
            all.push(entry(Symbol::Stop, "Stop and close the player", Message::Player(Command::Stop)));
        }
        all.push(entry(Symbol::Hide, "Hide from the library", Message::Hidden(id(), true)));
        if book.missing {
            all.push(entry(Symbol::Trash, "Forget this book", Message::Show(Sheet::Forget(id()))));
        } else {
            all.push(entry(Symbol::Trash, "Delete the files", Message::Show(Sheet::Trash(id()))));
        }
        vec![scrollable(widget::column::with_children(all).spacing(4)).direction(Direction::Vertical(Scrollbar::hidden())).width(Length::Fill).into()]
    }

    fn open_details(&self) -> Option<(&audiobooks::library::Book, &crate::Details)> {
        let id = self.open_book_id()?;
        Some((self.library.book(&id)?, self.details.get(&id)?))
    }

    pub fn edit_page(&self, id: &str) -> Element<'_, Message> {
        let (Some(book), Some(edit)) = (self.library.book(id), &self.edit) else { return page(top_bar("Edit", Vec::new())) };
        let is_wide = self.size.width >= 760.0;
        let bar = top_bar("Edit", vec![self.save_button("Save", (!edit.meta.title.trim().is_empty()).then_some(Message::SaveEdit))]);
        let field = |label: &'static str, value: &'_ str, field: Field| {
            let input = widget::text_input::text_input("", value.to_owned()).on_input(move |text| Message::Field(field, text)).padding([12, 14]).width(Length::Fill);
            widget::column::with_capacity(2).spacing(6).width(Length::Fill).push(faint_text(widget::text::caption(label))).push(input)
        };
        let fields = widget::column::with_capacity(8)
            .spacing(16)
            .width(Length::Fill)
            .push(field("Title", &edit.meta.title, Field::Title))
            .push(field("Author", &edit.meta.author, Field::Author))
            .push(field("Read by", &edit.meta.narrator, Field::Narrator))
            .push(widget::row::with_capacity(2).spacing(12).push(field("Series", &edit.meta.series, Field::Series)).push(container(field("Number", &edit.meta.number, Field::Number)).width(110.0)))
            .push(faint_text(widget::text::caption("Changes stay in this library. The files themselves are not touched.")))
            .push(labeled(None, "Use what the files say", flat(0.08, TOUCH / 2.0), Some(Message::ResetEdit)));

        let side = if is_wide { 280.0 } else { 200.0 };
        let mut art = widget::column::with_capacity(4).spacing(14).align_x(Alignment::Center).push(large_cover(self.covers.get(&book.id).map(|cover| cover.large.as_path()), side, 12.0));
        if !edit.pictures.is_empty() {
            let mut row = widget::row::with_capacity(edit.pictures.len()).spacing(8);
            for path in &edit.pictures {
                row = row.push(cover(Some(path.as_path() as &Path), 64.0, 6.0, 1.0).apply(button::custom).padding(0).class(flat(0.08, 6.0)).on_press(Message::Cover(Some(path.clone()))));
            }
            art = art.push(faint_text(widget::text::caption("Pictures in the folder"))).push(container(scrollable(row).direction(Direction::Horizontal(Scrollbar::hidden()))).max_width(side + 60.0));
        }
        let buttons = widget::row::with_capacity(2).spacing(8).push(labeled(Some(Symbol::Picture), "Choose", flat(0.08, TOUCH / 2.0), Some(Message::ChooseCover))).push(labeled(None, "Reset", flat(0.08, TOUCH / 2.0), Some(Message::Cover(None))));
        art = art.push(buttons);

        let body: Element<'_, Message> = if is_wide {
            widget::row::with_capacity(2).spacing(40).push(art.width(side + 60.0)).push(fields).into()
        } else {
            widget::column::with_capacity(2).spacing(24).push(container(art).center_x(Length::Fill)).push(fields).into()
        };
        self.form(bar, body)
    }

    /// A page that scrolls below its bar
    pub fn form<'a>(&'a self, bar: Element<'a, Message>, body: Element<'a, Message>) -> Element<'a, Message> {
        let body = container(container(body).max_width(900.0).width(Length::Fill)).center_x(Length::Fill).padding([12, 24, 40, 24]);
        let mut column = widget::column::with_capacity(3).push(bar).push(scrollable(body).direction(Direction::Vertical(Scrollbar::hidden())).width(Length::Fill).height(Length::Fill));
        if let Some(notice) = &self.notice {
            column = column.push(container(self.notice(notice)).center_x(Length::Fill));
        }
        page(column)
    }

    pub fn parts_page(&self, id: &str) -> Element<'_, Message> {
        let Some(book) = self.library.book(id) else { return page(top_bar("Files", Vec::new())) };
        let count = self.cuts.len() + 1;
        let end = if count > 1 { vec![labeled(Some(Symbol::Split), format!("Split into {count} books"), strong(TOUCH / 2.0), Some(Message::Split)).into()] } else { Vec::new() };
        let bar = top_bar("Files", end);
        let mut column = widget::column::with_capacity(book.files.len() + 3).spacing(6);
        if book.files.len() > 1 {
            column = column.push(faint_text(widget::text::body("They are played in this order. To make several books of this one, choose the files that begin a new book.")));
        }
        if book.manual {
            column = column.push(labeled(None, "Sort the files automatically again", flat(0.08, TOUCH / 2.0), Some(Message::Automatic)));
        }
        let mut part = 1;
        for (at, file) in book.files.iter().enumerate() {
            let is_cut = self.cuts.contains(&at);
            if is_cut {
                part += 1;
                column = column.push(container(accent_text(widget::text::heading(format!("Book {part}")))).padding([12, 0, 0, 4]));
            }
            let info = self.library.files.get(&book.root.join(file));
            let second = match info.and_then(|info| info.problem) {
                Some(audiobooks::media::Problem::Damaged) => "Damaged, will be left out".to_owned(),
                Some(audiobooks::media::Problem::Protected) => "Protected, cannot be played".to_owned(),
                None => clock(info.map_or(0, |info| info.duration)),
            };
            let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let mut row = widget::row::with_capacity(3)
                .spacing(12)
                .align_y(Alignment::Center)
                .push(faint_text(widget::text::body(format!("{}", at + 1))).width(36.0))
                .push(widget::column::with_capacity(2).width(Length::Fill).push(lines(widget::text::body(name), 1)).push(faint_text(widget::text::caption(second))));
            if at > 0 {
                row = row.push(widget::text::body("New book").apply(container).center_y(Length::Fill).apply(button::custom).height(TOUCH).padding([0, 16]).class(choice(is_cut, TOUCH / 2.0)).on_press(Message::Cut(at)));
            }
            column = column.push(container(row).padding([8, 8, 8, 16]).width(Length::Fill).class(card(RADIUS)));
        }
        self.form(bar, column.into())
    }
}
