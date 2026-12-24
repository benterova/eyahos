// SPDX-License-Identifier: GPL-3.0-only

//! The large player.

use crate::icons::Symbol;
use crate::style::{TOUCH, clock, large_cover, duration, faint_text, flat, labeled, line, lines, round, slider_class, strong, tinted};
use crate::{App, Message, Sheet};
use audiobooks::media::Problem;
use audiobooks::protocol::{Command, Sleep, chapter_title, now_ms};
use cosmic::iced::widget::stack;
use cosmic::iced::{Alignment, Length};
use cosmic::widget::{self, button, container};
use cosmic::{Apply, Element};

/// A skip button: an arrow around the number of seconds
fn skip<'a>(symbol: Symbol, seconds: u32, by: i64) -> Element<'a, Message> {
    let number = container(widget::text(seconds.to_string()).size(11).font(cosmic::font::bold())).center(Length::Fill).padding([3, 0, 0, 0]);
    let content = stack![container(symbol.icon(40)).center(Length::Fill), number].width(64.0).height(64.0);
    button::custom(content).padding(0).width(64.0).height(64.0).class(flat(0.0, 32.0)).on_press(Message::Player(Command::Skip(by))).into()
}

impl App {
    pub fn player_page(&self, id: &str) -> Element<'_, Message> {
        let Some(book) = self.library.book(id) else {
            return crate::style::page(crate::style::top_bar("This book is gone", Vec::new()));
        };
        let (width, height) = (self.size.width, self.size.height);
        let is_wide = width > height * 1.05 && width >= 700.0;
        let is_low = height < 620.0;
        let is_loaded = self.state.book == *id;
        let details = self.details.get(id);
        let picture = self.covers.get(id).map(|cover| cover.large.as_path());

        let top = widget::row::with_capacity(4)
            .spacing(8)
            .align_y(Alignment::Center)
            .push(round(Symbol::Down, 26, TOUCH, 0.0, Some(Message::Back)))
            .push(widget::space::horizontal())
            .push(round(Symbol::More, 26, TOUCH, 0.0, Some(Message::Show(Sheet::Book(book.id.clone())))))
            .padding([8, 16]);

        let mut controls = widget::column::with_capacity(12).align_x(Alignment::Center).width(Length::Fill).max_width(600.0);
        let mut names = vec![book.author()];
        if !book.narrator().is_empty() {
            names.push(book.narrator());
        }
        names.retain(|name| !name.is_empty());
        let mut series = book.series().to_owned();
        if !series.is_empty() && !book.number().is_empty() {
            series = format!("{series}, book {}", book.number());
        }
        controls = controls.push(lines(widget::text::title3(book.title()).align_x(Alignment::Center), 2)).push(widget::space::vertical().height(4.0));
        controls = controls.push(faint_text(lines(widget::text::body(names.join(" · ")).align_x(Alignment::Center), 1)));
        if !series.is_empty() && !is_low {
            controls = controls.push(faint_text(lines(widget::text::caption(series), 1)));
        }
        controls = controls.push(widget::space::vertical().height(if is_low { 8.0 } else { 20.0 }));

        let problem = match (book.problem, book.missing) {
            (Some(Problem::Protected), _) => Some("This book is protected against copying (DRM). Only the app of the shop can play it."),
            (Some(Problem::Damaged), _) => Some("The file is damaged or not complete. Try to download it again."),
            (None, true) => Some("The files are not available now. Your place in the book is kept until they are back."),
            _ => None,
        };
        if let Some(problem) = problem {
            controls = controls.push(widget::text::body(problem).align_x(Alignment::Center));
        } else {
            let position = self.position_of(id);
            let (index, start, end) = self.chapter_of(id);
            let length = end.saturating_sub(start);
            let shown = self.drag.map_or(position.saturating_sub(start), |drag| drag as u64).min(length);
            let speed = f64::from(if is_loaded { self.state.speed } else { self.progress.get(id).map_or(1.0, |progress| progress.speed) }.max(0.1));
            let chapters = details.map_or(&[][..], |details| &details.chapters);
            let chapter = widget::row::with_capacity(2).spacing(8).align_y(Alignment::Center).push(Symbol::List.icon(18)).push(lines(widget::text::heading(chapter_title(chapters, index)), 1));
            controls = controls.push(chapter.apply(container).center_y(Length::Fill).apply(button::custom).height(TOUCH).padding([0, 16]).class(flat(0.0, TOUCH / 2.0)).on_press(Message::Show(Sheet::Chapters)));
            let bar = widget::slider(0.0..=(length.max(1) as f32), shown as f32, Message::Drag).step(100.0_f32).height(TOUCH).class(slider_class()).on_release(Message::DragEnd);
            let times = widget::row::with_capacity(3).push(faint_text(widget::text::caption(clock(shown)))).push(widget::space::horizontal()).push(faint_text(widget::text::caption(format!("−{}", clock(length - shown)))));
            controls = controls.push(bar).push(times).push(widget::space::vertical().height(if is_low { 2.0 } else { 14.0 }));

            let plays = is_loaded && self.state.playing;
            let play = Symbol::icon(if plays { Symbol::Pause } else { Symbol::Play }, 42).apply(container).center(Length::Fill).apply(button::custom).width(88.0).height(88.0).padding(0).class(strong(44.0)).on_press(Message::PlayBook(book.id.clone()));
            let transport = widget::row::with_capacity(9)
                .align_y(Alignment::Center)
                .push(round(Symbol::Previous, 28, 56.0, 0.0, Some(Message::Player(Command::PreviousChapter))))
                .push(widget::space::horizontal())
                .push(skip(Symbol::Rewind, self.settings.back, -i64::from(self.settings.back) * 1000))
                .push(widget::space::horizontal())
                .push(play)
                .push(widget::space::horizontal())
                .push(skip(Symbol::Forward, self.settings.forward, i64::from(self.settings.forward) * 1000))
                .push(widget::space::horizontal())
                .push(round(Symbol::Next, 28, 56.0, 0.0, (index + 1 < chapters.len()).then_some(Message::Player(Command::NextChapter))));
            controls = controls.push(container(transport).max_width(470.0)).push(widget::space::vertical().height(if is_low { 4.0 } else { 18.0 }));

            let left = (book.duration.saturating_sub(start + shown) as f64 / speed) as u64;
            let done = (start + shown) as f32 / book.duration.max(1) as f32;
            let finished = if is_loaded { self.state.finished } else { self.progress.get(id).is_some_and(|progress| progress.finished) };
            let text = if finished { "Finished".to_owned() } else { format!("{:.0} % · {} left in the book", (done * 100.0).floor(), duration(left)) };
            controls = controls.push(line(if finished { 1.0 } else { done }, 3.0)).push(widget::space::vertical().height(6.0)).push(faint_text(widget::text::caption(text))).push(widget::space::vertical().height(if is_low { 6.0 } else { 18.0 }));

            let sleep = match (is_loaded, self.state.sleep) {
                (true, Some(Sleep::Chapter)) => "Chapter".to_owned(),
                (true, Some(Sleep::Minutes(_))) => format!("{} min", self.state.sleep_left_at(now_ms()).div_ceil(60_000)),
                _ => "Sleep".to_owned(),
            };
            let has_sleep = is_loaded && self.state.sleep.is_some();
            let more = |symbol: Symbol, label: String, is_on: bool, sheet: Sheet| {
                let label = if is_on { crate::style::accent_text(widget::text::caption(label)) } else { widget::text::caption(label) };
                widget::column::with_capacity(2).spacing(4).align_x(Alignment::Center).push(symbol.icon(24)).push(label).apply(container).center(Length::Fill).apply(button::custom).width(Length::Fill).height(62.0).padding(0).class(flat(0.07, 14.0)).on_press(Message::Show(sheet))
            };
            let marks = details.map_or(0, |details| details.bookmarks.len());
            let row = widget::row::with_capacity(4)
                .spacing(10)
                .push(more(Symbol::Speed, format!("{speed}×"), (speed - 1.0).abs() > 0.01, Sheet::Speed))
                .push(more(Symbol::Moon, sleep, has_sleep, Sheet::Sleep))
                .push(more(Symbol::Bookmark, if marks == 0 { "Bookmarks".into() } else { format!("{marks} saved") }, false, Sheet::Bookmarks))
                .push(more(Symbol::List, "Chapters".into(), false, Sheet::Chapters));
            controls = controls.push(row);
        }

        let body: Element<'_, Message> = if is_wide {
            let side = (height - if is_low { 90.0 } else { 170.0 }).min(width * 0.42).min(560.0);
            widget::row::with_capacity(2).align_y(Alignment::Center).height(Length::Fill).push(container(large_cover(picture, side, 14.0)).center_x(Length::FillPortion(1))).push(container(controls).center_x(Length::FillPortion(1)).padding([0, 40, 24, 8])).into()
        } else {
            // What the controls need stays free.
            let side = (height - 560.0).min(width - 72.0).clamp(0.0, 560.0);
            let mut column = widget::column::with_capacity(5).align_x(Alignment::Center).push(widget::space::vertical());
            if side > 90.0 {
                column = column.push(large_cover(picture, side, 14.0)).push(widget::space::vertical());
            }
            container(column.push(controls).push(widget::space::vertical())).center_x(Length::Fill).padding([0, 28, 16, 28]).height(Length::Fill).into()
        };
        let mut page = widget::column::with_capacity(3).push(top).push(body);
        if let Some(notice) = &self.notice {
            page = page.push(container(self.notice(notice)).center_x(Length::Fill));
        }
        container(page).width(Length::Fill).height(Length::Fill).class(tinted(details.map_or([60, 70, 70], |details| details.tint))).into()
    }

    /// The way back to the book for pages that are about it
    pub fn save_button(&self, label: &'static str, message: Option<Message>) -> Element<'_, Message> {
        labeled(None, label, strong(TOUCH / 2.0), message).into()
    }
}
