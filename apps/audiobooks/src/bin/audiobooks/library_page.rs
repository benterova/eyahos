// SPDX-License-Identifier: GPL-3.0-only

//! The grid of covers, with search, filters and what the user listens to at the moment.

use crate::icons::Symbol;
use crate::style::{TOUCH, accent_text, choice, clock, cover, duration, faint_text, flat, labeled, line, lines, page, raised, round, strong};
use crate::{App, Filter, Message, Page, Sheet};
use audiobooks::library::Book;
use audiobooks::media::Problem;
use audiobooks::names;
use audiobooks::protocol::{Command, chapter_title, now_ms};
use audiobooks::settings::Sort;
use cosmic::iced::widget::scrollable::{Direction, Scrollbar};
use cosmic::iced::widget::{keyed_column, scrollable, stack};
use cosmic::iced::{Alignment, Background, Border, Color, Length};
use cosmic::widget::{self, button, container};
use cosmic::{Apply, Element, theme};

pub struct Section {
    pub title: Option<String>,
    pub books: Vec<String>,
}

const GAP: f32 = 20.0;
const TILE: f32 = 164.0;
/// Below the cover: progress, title and author
const LABELS: f32 = 66.0;
const HEADER: f32 = 56.0;
const SHELF: f32 = 176.0;
/// Rows this far outside of the window are there already when they scroll in.
const AHEAD: f32 = 500.0;

pub fn grid_id() -> widget::Id {
    widget::Id::new("grid")
}

pub fn search_id() -> widget::Id {
    widget::Id::new("search")
}

enum Row<'a> {
    Shelf,
    Header(&'a str),
    Books(&'a [String]),
}

impl App {
    fn margin(&self) -> f32 {
        if self.size.width < 600.0 { 16.0 } else { 28.0 }
    }

    /// Filters and sorts the books. The result stays until something changes.
    pub fn arrange(&mut self) {
        let words = self.search.trim().to_lowercase();
        let progress = |book: &Book| self.progress.get(&book.id);
        let fits = |book: &&Book| {
            let (started, finished) = progress(book).map_or((false, false), |progress| (progress.started(), progress.finished));
            !book.hidden
                && match self.filter {
                    Filter::All => true,
                    Filter::Started => started,
                    Filter::New => !started && !finished,
                    Filter::Finished => finished,
                }
                && (words.is_empty() || book.matches(&words))
        };
        let mut books: Vec<&Book> = self.library.books.iter().filter(fits).collect();
        let by_title = |a: &&Book, b: &&Book| names::natural(a.title(), b.title());
        let mut sections: Vec<Section> = Vec::new();
        match self.settings.sort {
            Sort::Recent => {
                let time = |book: &Book| progress(book).map_or(0, |progress| progress.updated).max(book.added);
                books.sort_by(|a, b| time(b).cmp(&time(a)).then_with(|| by_title(a, b)));
            }
            Sort::Title => books.sort_by(by_title),
            Sort::Author | Sort::Series => {
                let by_author = self.settings.sort == Sort::Author;
                let key = |book: &Book| if by_author { book.author().to_owned() } else { book.series().to_owned() };
                books.sort_by(|a, b| {
                    let (x, y) = (key(a), key(b));
                    x.is_empty().cmp(&y.is_empty()).then_with(|| names::natural(&x, &y)).then_with(|| if by_author { names::natural(a.series(), b.series()) } else { std::cmp::Ordering::Equal }).then_with(|| names::natural(a.number(), b.number())).then_with(|| by_title(a, b))
                });
                for book in &books {
                    let title = match key(book) {
                        name if !name.is_empty() => name,
                        _ if by_author => "Unknown author".into(),
                        _ => "Not in a series".into(),
                    };
                    match sections.last_mut().filter(|section| section.title.as_ref().is_some_and(|other| names::fold(other) == names::fold(&title))) {
                        Some(section) => section.books.push(book.id.clone()),
                        None => sections.push(Section { title: Some(title), books: vec![book.id.clone()] }),
                    }
                }
            }
        }
        if sections.is_empty() && !books.is_empty() {
            sections.push(Section { title: None, books: books.iter().map(|book| book.id.clone()).collect() });
        }
        self.rows = sections;
    }

    /// Books that were begun, the last one first
    fn shelf(&self) -> Vec<&Book> {
        if self.filter != Filter::All || !self.search.is_empty() || self.selecting.is_some() {
            return Vec::new();
        }
        let started = |book: &&Book| !book.hidden && !book.missing && self.progress.get(&book.id).is_some_and(|progress| progress.started());
        let mut books: Vec<&Book> = self.library.books.iter().filter(started).collect();
        books.sort_by_key(|book| std::cmp::Reverse(self.progress.get(&book.id).map_or(0, |progress| progress.updated)));
        books.truncate(8);
        books
    }

    pub fn library_page(&self) -> Element<'_, Message> {
        let mut column = widget::column::with_capacity(5).push(self.header());
        let is_empty = self.library.books.iter().all(|book| book.hidden);
        if is_empty {
            column = column.push(self.empty());
        } else {
            column = column.push(self.filters()).push(self.grid());
        }
        if let Some(notice) = &self.notice {
            column = column.push(self.notice(notice));
        }
        if self.selecting.is_some() {
            column = column.push(self.selection_bar());
        } else if !self.state.book.is_empty() {
            column = column.push(self.small_player());
        }
        page(column)
    }

    fn header(&self) -> Element<'_, Message> {
        let margin = self.margin();
        let mut row = widget::row::with_capacity(6).spacing(6).align_y(Alignment::Center);
        if let Some(selected) = &self.selecting {
            let text = match selected.len() {
                0 => "Tap the books to select".to_owned(),
                1 => "1 book selected".to_owned(),
                count => format!("{count} books selected"),
            };
            row = row.push(round(Symbol::Close, 24, TOUCH, 0.0, Some(Message::SelectMode(false)))).push(lines(widget::text::title3(text), 1).width(Length::Fill));
        } else if self.searching {
            let input = widget::text_input::search_input("Title, author, narrator or series", &self.search).id(search_id()).on_input(Message::Search).on_clear(Message::Search(String::new())).width(Length::Fill).padding([12, 16]);
            row = row.push(round(Symbol::Back, 24, TOUCH, 0.0, Some(Message::SearchOpen(false)))).push(input);
        } else {
            row = row
                .push(lines(widget::text::title2("Audiobooks"), 1).width(Length::Fill))
                .push(round(Symbol::Search, 24, TOUCH, 0.0, Some(Message::SearchOpen(true))))
                .push(round(Symbol::Sort, 24, TOUCH, 0.0, Some(Message::Show(Sheet::Sort))))
                .push(round(Symbol::Gear, 24, TOUCH, 0.0, Some(Message::Open(Page::Settings))))
                .push(round(Symbol::Add, 24, TOUCH, 0.10, Some(Message::Open(Page::Import))));
        }
        container(row).padding([12.0, margin, 4.0, margin]).into()
    }

    fn filters(&self) -> Element<'_, Message> {
        let chips = [("All", Filter::All), ("In progress", Filter::Started), ("Not started", Filter::New), ("Finished", Filter::Finished)];
        let mut row = widget::row::with_capacity(5).spacing(8).align_y(Alignment::Center);
        for (label, filter) in chips {
            row = row.push(widget::text::body(label).apply(container).center_y(Length::Fill).apply(button::custom).height(TOUCH).padding([0, 18]).class(choice(self.filter == filter, TOUCH / 2.0)).on_press(Message::Filter(filter)));
        }
        if let Some((done, all)) = self.scanning.filter(|(_, all)| *all > 20) {
            row = row.push(faint_text(widget::text::caption(format!("Reading files: {done} of {all}"))));
        }
        let margin = self.margin();
        scrollable(container(row).padding([4.0, margin])).direction(Direction::Horizontal(Scrollbar::hidden())).width(Length::Fill).into()
    }

    /// Side of a cover, and how many there are in a row
    fn columns(&self) -> (f32, usize) {
        let width = self.size.width - 2.0 * self.margin() + GAP;
        let count = ((width / (TILE + GAP)) as usize).max(2);
        ((width / count as f32 - GAP).floor(), count)
    }

    fn grid(&self) -> Element<'_, Message> {
        let margin = self.margin();
        let (side, columns) = self.columns();
        let shelf = self.shelf();
        let mut rows: Vec<(Row<'_>, f32)> = Vec::new();
        if !shelf.is_empty() {
            rows.push((Row::Shelf, SHELF));
            if self.rows.first().is_some_and(|section| section.title.is_none()) {
                rows.push((Row::Header("All books"), HEADER));
            }
        }
        for section in &self.rows {
            if let Some(title) = &section.title {
                rows.push((Row::Header(title), HEADER));
            }
            rows.extend(section.books.chunks(columns).map(|books| (Row::Books(books), side + LABELS)));
        }
        if self.rows.is_empty() {
            let text = if self.search.is_empty() { "No books here" } else { "Nothing found" };
            return container(faint_text(widget::text::title4(text))).center(Length::Fill).into();
        }

        // Only the rows near the window exist. The others are empty space of the same height.
        let (from, to) = (self.scroll - AHEAD, self.scroll + self.size.height + AHEAD);
        let (mut before, mut after, mut at) = (0.0, 0.0, 0.0);
        let mut visible: Vec<(usize, Element<'_, Message>)> = Vec::new();
        for (index, (row, height)) in rows.into_iter().enumerate() {
            if at + height < from {
                before += height;
            } else if at > to {
                after += height;
            } else {
                let content = match row {
                    Row::Shelf => self.shelf_row(&shelf),
                    Row::Header(title) => container(lines(widget::text::title4(title), 1)).padding([0.0, margin, 10.0, margin]).align_y(Alignment::End).height(height).into(),
                    Row::Books(books) => {
                        let tiles = books.iter().filter_map(|id| self.library.book(id)).map(|book| self.tile(book, side));
                        widget::row::with_children(tiles.collect::<Vec<_>>()).spacing(GAP).padding([0.0, margin]).height(height).into()
                    }
                };
                visible.push((index + 1, content));
            }
            at += height;
        }
        visible.insert(0, (0, widget::space::vertical().height(before).into()));
        visible.push((usize::MAX, widget::space::vertical().height(after + 16.0).into()));
        // The keyed column takes a row for the one before it without asking for its kind, so all are of the same kind.
        let visible = visible.into_iter().map(|(key, row)| (key, widget::column::with_capacity(1).push(row).width(Length::Fill).into()));
        scrollable(keyed_column(visible).width(Length::Fill)).id(grid_id()).direction(Direction::Vertical(Scrollbar::hidden())).on_scroll(|viewport| Message::Scrolled(viewport.absolute_offset().y)).width(Length::Fill).height(Length::Fill).into()
    }

    fn tile<'a>(&'a self, book: &'a Book, side: f32) -> Element<'a, Message> {
        let progress = self.progress.get(&book.id);
        let selected = self.selecting.as_ref().map(|selected| selected.contains(&book.id));
        let fade = if book.missing { 0.35 } else { 1.0 };
        let picture = cover(self.covers.get(&book.id).map(|cover| cover.small.as_path()), side, 10.0, fade);
        let badge = match (selected, book.problem) {
            (Some(true), _) => Some((Symbol::Check, true)),
            (Some(false), _) => Some((Symbol::Circle, false)),
            (None, Some(Problem::Protected)) => Some((Symbol::Lock, false)),
            (None, Some(Problem::Damaged)) => Some((Symbol::Alert, false)),
            (None, None) if progress.is_some_and(|progress| progress.finished) => Some((Symbol::Check, false)),
            _ => None,
        };
        let picture: Element<'_, Message> = match badge {
            Some((symbol, is_strong)) => stack![picture, container(mark(symbol, is_strong)).width(side).height(side).align_x(Alignment::End).align_y(Alignment::Start).padding(8)].into(),
            None => picture,
        };
        let second = match (book.problem, book.missing) {
            (Some(Problem::Protected), _) => "Protected, cannot be played",
            (Some(Problem::Damaged), _) => "Damaged file",
            (_, true) => "Not available now",
            _ => book.author(),
        };
        let mut labels = widget::column::with_capacity(3).spacing(1);
        let started = progress.filter(|progress| progress.started());
        labels = match started {
            Some(progress) => labels.push(container(line(progress.fraction(), 3.0)).padding([6, 0, 3, 0])),
            None => labels.push(widget::space::vertical().height(12.0)),
        };
        let title = lines(widget::text::heading(book.title()), 1);
        labels = labels.push(if self.state.book == book.id { accent_text(title) } else { title });
        labels = labels.push(faint_text(lines(widget::text::caption(second), 1)));
        let tap = if self.selecting.is_some() { Message::Select(book.id.clone()) } else { Message::Open(Page::Player(book.id.clone())) };
        let tile = widget::column::with_capacity(2).width(side).push(picture).push(labels).apply(button::custom).padding(0).width(side).class(flat(0.0, 10.0)).on_press(tap);
        // A long press arrives as a click with the right button.
        widget::mouse_area(tile).on_right_press(Message::Select(book.id.clone())).into()
    }

    fn shelf_row<'a>(&'a self, books: &[&'a Book]) -> Element<'a, Message> {
        let margin = self.margin();
        let width = (self.size.width - 2.0 * margin).min(330.0);
        let mut row = widget::row::with_capacity(books.len()).spacing(12);
        for book in books {
            let id = &book.id;
            let position = self.position_of(id);
            let speed = self.progress.get(id).map_or(1.0, |progress| f64::from(progress.speed.max(0.1)));
            let left = (book.duration.saturating_sub(position) as f64 / speed) as u64;
            let plays = self.state.playing && self.state.book == *id;
            let fraction = position as f32 / book.duration.max(1) as f32;
            let text = widget::column::with_capacity(4)
                .spacing(2)
                .width(Length::Fill)
                .push(lines(widget::text::heading(book.title()), 1))
                .push(faint_text(lines(widget::text::caption(format!("{} left", duration(left))), 1)))
                .push(widget::space::vertical().height(4.0))
                .push(line(fraction, 4.0));
            let content = widget::row::with_capacity(3)
                .spacing(12)
                .align_y(Alignment::Center)
                .push(cover(self.covers.get(id).map(|cover| cover.small.as_path()), 92.0, 8.0, 1.0))
                .push(text)
                .push(round(if plays { Symbol::Pause } else { Symbol::Play }, 24, TOUCH, 0.10, Some(Message::PlayBook(id.clone()))));
            row = row.push(content.apply(button::custom).padding(10).width(width).height(112.0).class(flat(0.06, 14.0)).on_press(Message::Open(Page::Player(id.clone()))));
        }
        let cards = scrollable(container(row).padding([0.0, margin])).direction(Direction::Horizontal(Scrollbar::hidden())).width(Length::Fill);
        widget::column::with_capacity(2).height(SHELF).push(container(widget::text::title4("Continue listening")).padding([0.0, margin, 10.0, margin]).align_y(Alignment::End).height(HEADER)).push(cards).into()
    }

    fn empty(&self) -> Element<'_, Message> {
        let folder = self.roots()[0].display().to_string();
        let folder = folder.strip_prefix(&self.dirs.home.display().to_string()).map(|rest| format!("Home{}", rest.replace('/', " / "))).unwrap_or(folder);
        let column = widget::column::with_capacity(6)
            .spacing(14)
            .align_x(Alignment::Center)
            .max_width(460.0)
            .push(container(Symbol::Headphones.icon(56)).center(120.0).class(crate::style::card(60.0)))
            .push(widget::text::title3("No audiobooks yet"))
            .push(faint_text(widget::text::body("Add files, folders or zip files here. What you have downloaded is offered right away.").align_x(Alignment::Center)))
            .push(labeled(Some(Symbol::Add), "Add audiobooks", strong(TOUCH / 2.0), Some(Message::Open(Page::Import))))
            .push(faint_text(widget::text::caption(format!("Or put them into the folder {folder}. They show up here by themselves.")).align_x(Alignment::Center)));
        container(column).center(Length::Fill).padding(24).into()
    }

    pub fn notice<'a>(&self, notice: &'a str) -> Element<'a, Message> {
        let margin = self.margin();
        let text = widget::row::with_capacity(2).spacing(12).align_y(Alignment::Center).push(widget::text::body(notice).width(Length::Fill)).push(Symbol::Close.icon(18));
        container(text.apply(button::custom).padding([12, 18]).width(Length::Fill).class(flat(0.12, 14.0)).on_press(Message::CloseNotice)).padding([6.0, margin]).max_width(760.0).into()
    }

    fn selection_bar(&self) -> Element<'_, Message> {
        let count = self.selecting.as_ref().map_or(0, Vec::len);
        let row = widget::row::with_capacity(3)
            .spacing(10)
            .push(widget::space::horizontal())
            .push(labeled(Some(Symbol::Merge), "Merge into one", flat(0.10, TOUCH / 2.0), (count > 1).then_some(Message::MergeSelected)))
            .push(labeled(Some(Symbol::Hide), "Hide", flat(0.10, TOUCH / 2.0), (count > 0).then_some(Message::HideSelected)));
        // One book alone has a menu.
        let one = self.selecting.as_deref().and_then(|ids| if let [id] = ids { Some(id.clone()) } else { None });
        let row = row.push(labeled(Some(Symbol::More), "More", flat(0.10, TOUCH / 2.0), one.map(|id| Message::Show(Sheet::Book(id)))));
        container(row).padding([10.0, self.margin()]).width(Length::Fill).class(raised([0.0; 4])).into()
    }

    /// What plays, at the bottom of the library
    fn small_player(&self) -> Element<'_, Message> {
        let id = &self.state.book;
        let book = self.library.book(id);
        let position = self.state.position_at(now_ms());
        let (index, _, end) = self.chapter_of(id);
        let chapter = self.details.get(id).map_or_else(String::new, |details| chapter_title(&details.chapters, index));
        let left = (end.saturating_sub(position) as f64 / f64::from(self.state.speed.max(0.1))) as u64;
        let is_wide = self.size.width >= 560.0;
        // The clock would run every second. It only shows while nothing moves.
        let second = if self.state.playing || end == 0 { chapter } else { format!("{chapter} · {} left", clock(left)) };
        let text = widget::column::with_capacity(2).spacing(2).width(Length::Fill).push(lines(widget::text::heading(book.map_or("", Book::title)), 1)).push(faint_text(lines(widget::text::caption(second), 1)));
        let mut row = widget::row::with_capacity(6)
            .spacing(if is_wide { 10 } else { 4 })
            .align_y(Alignment::Center)
            .push(cover(self.covers.get(id).map(|cover| cover.small.as_path()), 52.0, 8.0, 1.0))
            .push(widget::space::horizontal().width(4.0))
            .push(text);
        if is_wide {
            row = row.push(round(Symbol::Rewind, 26, 52.0, 0.0, Some(Message::Player(Command::Skip(-i64::from(self.settings.back) * 1000)))));
        }
        row = row
            .push(round(if self.state.playing { Symbol::Pause } else { Symbol::Play }, 28, 56.0, 0.10, Some(Message::Player(Command::Toggle))))
            .push(round(Symbol::Close, 22, 52.0, 0.0, Some(Message::Player(Command::Stop))));
        let fraction = position as f32 / self.state.duration.max(1) as f32;
        let content = widget::column::with_capacity(2).push(line(fraction, 3.0)).push(container(row).padding([8.0, self.margin() - 8.0]));
        container(content.apply(button::custom).padding(0).width(Length::Fill).class(flat(0.0, 0.0)).on_press(Message::Open(Page::Player(id.clone())))).class(raised([0.0; 4])).into()
    }
}

/// A small round sign on a cover
fn mark<'a>(symbol: Symbol, is_strong: bool) -> Element<'a, Message> {
    container(symbol.icon(18))
        .center(30.0)
        .class(theme::Container::custom(move |theme| {
            let cosmic = theme.cosmic();
            let (ground, sign) = if is_strong { (cosmic.accent_color().into(), cosmic.on_accent_color().into()) } else { (Color::from_rgba(0.0, 0.0, 0.0, 0.62), Color::WHITE) };
            container::Style { background: Some(Background::Color(ground)), icon_color: Some(sign), border: Border { radius: 15.0.into(), ..Default::default() }, ..Default::default() }
        }))
        .into()
}
