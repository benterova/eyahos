// SPDX-License-Identifier: GPL-3.0-only

//! What names of files and folders say about a book: their order, and authors, titles and series in them.

use std::cmp::Ordering;

/// Compares names the way people number things: `2.mp3` comes before `10.mp3`.
#[must_use]
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a, b);
    loop {
        match (a.chars().next(), b.chars().next()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let (x, rest_a) = split_number(a);
                let (y, rest_b) = split_number(b);
                let (x, y) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
                let order = x.len().cmp(&y.len()).then_with(|| x.cmp(y));
                if order != Ordering::Equal {
                    return order;
                }
                (a, b) = (rest_a, rest_b);
            }
            (Some(x), Some(y)) => {
                let order = x.to_lowercase().cmp(y.to_lowercase());
                if order != Ordering::Equal {
                    return order;
                }
                (a, b) = (&a[x.len_utf8()..], &b[y.len_utf8()..]);
            }
        }
    }
}

fn split_number(text: &str) -> (&str, &str) {
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    text.split_at(end)
}

/// All numbers in a name.
#[must_use]
pub fn numbers(text: &str) -> Vec<u64> {
    text.split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .map(|part| part.parse().unwrap_or(u64::MAX))
        .collect()
}

const DISC_WORDS: [&str; 10] = [
    "cd", "disc", "disk", "dvd", "side", "tape", "part", "pt", "teil", "vol",
];

/// The number of a folder that is only a part of a book, such as `CD1`, `Disc 02` or `Part 3 of 5`.
#[must_use]
pub fn disc(name: &str) -> Option<u32> {
    let name = name.trim().to_lowercase();
    if !name.is_empty() && name.len() <= 2 && name.chars().all(|c| c.is_ascii_digit()) {
        return name.parse().ok();
    }
    let word_end = name.find(|c: char| !c.is_alphabetic())?;
    let (word, rest) = name.split_at(word_end);
    // Volumes are books of their own much more often than parts of one.
    if !DISC_WORDS.contains(&word) || word == "vol" {
        return None;
    }
    let rest = rest.trim_start_matches([' ', '-', '_', '.', '#']);
    let (number, rest) = split_number(rest);
    let rest = rest.trim_start_matches([' ', '-', '_', '.', '/']);
    let of = rest.strip_prefix("of").unwrap_or(rest).trim();
    (of.is_empty() || of.chars().all(|c| c.is_ascii_digit()))
        .then(|| number.parse().ok())
        .flatten()
}

/// Splits `Some Title - CD 2` into the title and the number of the part.
#[must_use]
pub fn split_disc(name: &str) -> Option<(&str, u32)> {
    let name = name.trim().trim_end_matches([')', ']']);
    let lower = name.to_ascii_lowercase();
    // The last word with a letter in it, if it is one of the known ones.
    for word in DISC_WORDS.iter().filter(|word| **word != "vol") {
        let Some(at) = lower.rfind(word) else {
            continue;
        };
        let before = &name[..at];
        if at == 0 || before.ends_with(|c: char| c.is_alphanumeric()) {
            continue;
        }
        if let Some(number) = disc(&name[at..]) {
            let title = before.trim_end_matches([' ', '-', '_', ',', '(', '[', '.', ':']);
            return (!title.is_empty()).then_some((title, number));
        }
    }
    None
}

/// Whether a tag only fills the field.
#[must_use]
pub fn is_filler(text: &str) -> bool {
    let text = text.trim().to_lowercase();
    if text.is_empty() || !text.chars().any(char::is_alphanumeric) {
        return true;
    }
    let plain = text.trim_matches(|c: char| !c.is_alphanumeric());
    let word = plain.trim_end_matches(|c: char| c.is_ascii_digit() || c == ' ');
    matches!(
        plain,
        "unknown" | "unknown artist" | "unknown album" | "unknown title" | "unknown author" | "various" | "various artists"
            | "artist" | "album" | "title" | "audiobook" | "audiobooks" | "audio book" | "audio" | "untitled" | "none" | "n/a"
            | "no artist" | "no title" | "www" | "speech" | "default"
    ) || word == "track"
        || word == "audiotrack"
        || word == "audio track"
        || plain.starts_with("www.")
        || plain.starts_with("http")
}

/// Removes what encoders and download sites add to a title.
#[must_use]
pub fn clean(name: &str) -> String {
    let mut text = if name.contains(' ') {
        name.to_owned()
    } else {
        name.replace('_', " ")
    };
    if !text.contains(' ') && text.matches('.').count() > 1 {
        text = text.replace('.', " ");
    }
    // Notes in brackets: (Unabridged), [MP3 64kb], {2011}
    for (open, close) in [('(', ')'), ('[', ']'), ('{', '}')] {
        let mut from = 0;
        while let Some(start) = text[from..].find(open).map(|at| at + from) {
            let Some(end) = text[start..].find(close).map(|at| at + start) else {
                break;
            };
            if is_note(&text[start + open.len_utf8()..end]) {
                text.replace_range(start..end + close.len_utf8(), " ");
                from = start;
            } else {
                from = end;
            }
        }
    }
    let mut words: Vec<&str> = text.split_whitespace().collect();
    while words.len() > 1 && words.last().is_some_and(|word| is_note(word) && !is_year(word)) {
        words.pop();
    }
    let text = words.join(" ");
    let text = text.trim_matches([' ', '-', '_', ',', ':', ';']);
    // A title that consists of notes only is a title after all.
    if text.is_empty() { name.trim().to_owned() } else { text.to_owned() }
}

fn is_year(text: &str) -> bool {
    text.len() == 4 && (text.starts_with("19") || text.starts_with("20")) && text.bytes().all(|c| c.is_ascii_digit())
}

fn is_note(text: &str) -> bool {
    let text = text.trim().to_lowercase();
    is_year(&text)
        || text.split([' ', ',', '-', '_', '/']).filter(|word| !word.is_empty()).all(|word| {
            matches!(
                word,
                "unabridged" | "abridged" | "audiobook" | "audio" | "book" | "mp3" | "m4b" | "m4a" | "aac" | "opus" | "flac" | "ogg"
                    | "ungekürzt" | "gekürzt" | "hörbuch" | "retail" | "vbr" | "cbr" | "stereo" | "mono" | "chapterized" | "complete"
                    | "kbps" | "kbit" | "s" | "read" | "by" | "the" | "author" | "zip"
            ) || word.strip_suffix("kbps").or(word.strip_suffix("kb")).or(word.strip_suffix('k'))
                .is_some_and(|rate| !rate.is_empty() && rate.bytes().all(|c| c.is_ascii_digit()))
                || is_year(word)
        }) && !matches!(text.as_str(), "" | "book" | "the book" | "the" | "s" | "by" | "read" | "the author" | "complete")
}

/// Removes the number in front of a name: `03 - The Door` or `3. The Door`.
#[must_use]
pub fn strip_number(name: &str) -> &str {
    let text = name.trim_start();
    let (number, rest) = split_number(text);
    if number.is_empty() || number.len() > 4 {
        return name;
    }
    // `1-03 The Door`
    let second = rest.strip_prefix(['-', '.']).and_then(|rest| {
        let (second, after) = split_number(rest);
        (!second.is_empty() && second.len() <= 3).then_some(after)
    });
    let is_double = second.is_some();
    let rest = second.unwrap_or(rest);
    let title = rest.trim_start_matches([' ', '-', '_', '.', ')', ':']);
    if title.is_empty() || title.len() == rest.len() {
        return name;
    }
    // `20 000 leagues` and `2 brothers` are titles. A mark or a leading zero tells a number of a list.
    let mark = rest.trim_start().starts_with(['-', '_', '.', ')', ':']);
    if mark || is_double || number.starts_with('0') { title } else { name }
}

/// What a folder or file name says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Named {
    pub author: Option<String>,
    pub series: Option<String>,
    pub number: Option<String>,
    pub title: String,
}

/// Takes names such as `Author - Series 02 - Title (Unabridged)` apart. `author` is what other sources say already.
#[must_use]
pub fn parse(name: &str, author: Option<&str>) -> Named {
    let name = clean(name);
    let mut parts: Vec<&str> = name.split(" - ").map(str::trim).filter(|part| !part.is_empty()).collect();
    let mut found = Named::default();
    let same = |a: &str, b: &str| fold(a) == fold(b);
    if parts.len() > 1 {
        if let Some(author) = author {
            if let Some(at) = parts.iter().position(|part| same(part, author)) {
                parts.remove(at);
            }
        } else if looks_like_person(parts[0]) {
            found.author = Some(parts.remove(0).to_owned());
        }
    }
    if parts.len() > 1 {
        let first = parts[0];
        if first.chars().all(|c| c.is_ascii_digit() || c == '.') {
            found.number = Some(trim_zeros(first));
            parts.remove(0);
        } else if let Some((series, number)) = split_series(first) {
            found.series = (!series.is_empty()).then(|| series.to_owned());
            found.number = Some(number);
            parts.remove(0);
        }
    }
    let title = parts.join(" - ");
    let stripped = strip_number(&title);
    if stripped != title && found.number.is_none() {
        found.number = split_number(title.trim_start()).0.parse::<u32>().ok().map(|n| n.to_string());
    }
    found.title = stripped.to_owned();
    found
}

/// `Tales of Rain 03`, `Tales of Rain, Book 3` or `Book 3`: the series and the number.
#[must_use]
pub fn split_series(text: &str) -> Option<(&str, String)> {
    let text = text.trim();
    let start = text.rfind(|c: char| !c.is_ascii_digit() && c != '.').map_or(0, |at| at + text[at..].chars().next().map_or(1, char::len_utf8));
    let number = &text[start..];
    if number.is_empty() || !number.starts_with(|c: char| c.is_ascii_digit()) || number.len() > 5 || is_year(number) {
        return None;
    }
    let mut series = text[..start].trim_end_matches([' ', '#', ',', '-', '.', ':']);
    for word in ["book", "band", "volume", "vol", "buch", "folge", "no", "nr"] {
        let cut = series.len().checked_sub(word.len()).filter(|at| series.is_char_boundary(*at));
        if let Some(at) = cut
            && series[at..].eq_ignore_ascii_case(word)
            && !series[..at].ends_with(char::is_alphanumeric)
        {
            series = series[..at].trim_end_matches([' ', ',', '-', ':']);
        }
    }
    Some((series, trim_zeros(number)))
}

fn trim_zeros(number: &str) -> String {
    let number = number.trim_end_matches('.');
    let short = number.trim_start_matches('0');
    if short.is_empty() || short.starts_with('.') { format!("0{short}") } else { short.to_owned() }
}

/// Two to four words without digits, which is what names of people look like.
fn looks_like_person(text: &str) -> bool {
    let words: Vec<_> = text.split_whitespace().collect();
    let small = ["the", "a", "an", "of", "and", "in", "book", "der", "die", "das"];
    (2..=5).contains(&words.len())
        && !text.chars().any(|c| c.is_ascii_digit())
        && words.iter().all(|word| {
            let first = word.chars().next().unwrap_or(' ');
            first.is_uppercase() || ["de", "von", "van", "la", "le", "da", "di", "&", "and"].contains(word)
        })
        && !small.contains(&words[0].to_lowercase().as_str())
}

/// Letters and digits only, in lower case, to compare names.
#[must_use]
pub fn fold(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// The name without its numbers, to see which files belong together.
#[must_use]
pub fn stem(name: &str) -> String {
    let base = split_disc(name).map_or(name, |(base, _)| base);
    base.chars().filter(|c| c.is_alphabetic()).flat_map(char::to_lowercase).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_ordered_as_numbers() {
        let mut names = vec!["Chapter 10", "chapter 2", "Chapter 1", "Chapter 02b", "Ärger", "Chapter"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["Chapter", "Chapter 1", "chapter 2", "Chapter 02b", "Chapter 10", "Ärger"]);
        // More digits than any integer has.
        assert_eq!(natural("99999999999999999999999", "100000000000000000000000"), Ordering::Less);
    }

    #[test]
    fn parts_of_a_book() {
        for (name, number) in [("CD1", 1), ("cd 02", 2), ("Disc_3", 3), ("Part 4 of 9", 4), ("Teil 5", 5), ("07", 7)] {
            assert_eq!(disc(name), Some(number), "{name}");
        }
        for name in ["CD", "Discworld 3", "Vol 2", "Part of Me", "1984", "Partisan 2", "Disc 1 Extras"] {
            assert_eq!(disc(name), None, "{name}");
        }
        assert_eq!(split_disc("The Long Rain - CD 2"), Some(("The Long Rain", 2)));
        assert_eq!(split_disc("The Long Rain (Disc 11)"), Some(("The Long Rain", 11)));
        assert_eq!(split_disc("The Long Rain"), None);
        assert_eq!(split_disc("CD 2"), None);
    }

    #[test]
    fn titles_lose_their_notes() {
        for (name, title) in [
            ("The Long Rain (Unabridged)", "The Long Rain"),
            ("The_Long_Rain_64kbps", "The Long Rain"),
            ("The.Long.Rain.2011.MP3", "The Long Rain 2011"),
            ("The Long Rain [2011] {MP3 64kb}", "The Long Rain"),
            ("Rain (A Novel)", "Rain (A Novel)"),
            ("1984", "1984"),
            ("Broken (bracket", "Broken (bracket"),
            ("Book", "Book"),
        ] {
            assert_eq!(clean(name), title, "{name}");
        }
    }

    #[test]
    fn names_are_taken_apart() {
        let named = |author: &str, series: &str, number: &str, title: &str| {
            let some = |text: &str| (!text.is_empty()).then(|| text.to_owned());
            Named { author: some(author), series: some(series), number: some(number), title: title.into() }
        };
        for (name, result) in [
            ("Ada Example - The Long Rain", named("Ada Example", "", "", "The Long Rain")),
            ("Ada Example - Weather 02 - The Long Rain", named("Ada Example", "Weather", "2", "The Long Rain")),
            ("Weather, Book 3 - The Fog", named("", "Weather", "3", "The Fog")),
            ("Book 3 - The Fog", named("", "", "3", "The Fog")),
            ("03 - The Fog", named("", "", "3", "The Fog")),
            ("20 Thousand Leagues", named("", "", "", "20 Thousand Leagues")),
            ("The Fog", named("", "", "", "The Fog")),
        ] {
            assert_eq!(parse(name, None), result, "{name}");
        }
        assert_eq!(parse("The Fog - Ada Example", Some("ada example")).title, "The Fog");
    }

    #[test]
    fn fillers() {
        for text in ["", " ", "Unknown Artist", "Track 01", "[Unknown]", "AudioTrack 7", "www.example.org", "???"] {
            assert!(is_filler(text), "{text}");
        }
        for text in ["Track of the Cat", "The Artist", "It"] {
            assert!(!is_filler(text), "{text}");
        }
    }

    #[test]
    fn numbers_in_front() {
        assert_eq!(strip_number("01 - Chapter 1"), "Chapter 1");
        assert_eq!(strip_number("1-03 The Door"), "The Door");
        assert_eq!(strip_number("02_The Door"), "The Door");
        assert_eq!(strip_number("2 Brothers"), "2 Brothers");
        assert_eq!(strip_number("12"), "12");
    }
}
