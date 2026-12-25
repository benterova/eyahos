// SPDX-License-Identifier: GPL-3.0-only

//! Which window belongs to a call, and what the call is named.

/// What the choice depends on. `active` grows each time a window is activated.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Window {
    /// Given by the compositor. Stays the same as long as the window is open, also for other programs.
    pub id: String,
    pub app_id: String,
    pub title: String,
    pub activated: bool,
    pub active: u64,
}

/// Services by the word that their pages have in the title, with the short name for the panel.
const SERVICES: &[(&str, &str)] = &[
    ("Meet", "Meet"),
    ("Zoom", "Zoom"),
    ("Teams", "Teams"),
    ("Discord", "Discord"),
    ("WhatsApp", "WhatsApp"),
    ("Slack", "Slack"),
    ("Jitsi", "Jitsi"),
    ("Webex", "Webex"),
    ("Messenger", "Messenger"),
    ("Telegram", "Telegram"),
    ("Signal", "Signal"),
    ("Whereby", "Whereby"),
];
/// Words that also make a title look like a call, in lower case.
const CALL_WORDS: &[&str] = &["call", "meeting", "huddle"];

const BROWSERS: &[&str] = &[
    "brave",
    "chrome",
    "chromium",
    "firefox",
    "librewolf",
    "zen",
    "edge",
    "vivaldi",
    "opera",
    "epiphany",
    "helium",
    "falkon",
    "browser",
];

/// Programs whose name differs from the application id of their windows by more than an addition.
const ALIASES: &[(&str, &str)] = &[("msedge", "microsoft-edge")];

/// Longer names do not fit into the panel.
const LABEL_MAX: usize = 16;

fn normal(name: &str) -> String {
    let name = name.trim().to_lowercase().replace('_', "-");
    // `com.discordapp.Discord` and `discord` are the same application. A version such as `python3.13` is not a domain.
    match name.rsplit_once('.') {
        Some((_, last)) if last.starts_with(|c: char| c.is_alphabetic()) => last.to_owned(),
        _ => name,
    }
}

/// Whether a program or application name belongs to the application id of a window.
pub fn same_app(name: &str, app_id: &str) -> bool {
    let (name, id) = (normal(name), normal(app_id));
    if name.is_empty() || id.is_empty() {
        return false;
    }
    let name = ALIASES
        .iter()
        .find(|(program, _)| *program == name)
        .map_or(name.as_str(), |(_, app)| app);
    if name == id {
        return true;
    }
    // `brave` has the windows `brave-browser` and `brave-<web app>-Default`, `chrome` has `google-chrome`.
    let extends = |long: &str, short: &str| {
        short.len() >= 3
            && (long
                .strip_prefix(short)
                .is_some_and(|rest| rest.starts_with('-'))
                || long
                    .strip_suffix(short)
                    .is_some_and(|rest| rest.ends_with('-')))
    };
    extends(&id, name) || extends(name, &id)
}

fn words(title: &str) -> impl Iterator<Item = &str> {
    title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
}

fn service(title: &str) -> Option<&'static str> {
    // Capital letters count: "Meet" is the service, "meet" is a word.
    words(title).find_map(|word| {
        SERVICES
            .iter()
            .find(|(key, _)| *key == word)
            .map(|(_, name)| *name)
    })
}

pub fn looks_like_call(title: &str) -> bool {
    service(title).is_some()
        || words(title).any(|word| CALL_WORDS.contains(&word.to_lowercase().as_str()))
}

/// The window of a call: of the first name that has windows, the one that looks like a call, then the last active one.
pub fn choose(names: &[String], windows: &[Window]) -> Option<usize> {
    names.iter().find_map(|name| {
        windows
            .iter()
            .enumerate()
            .filter(|(_, window)| same_app(name, &window.app_id))
            .max_by_key(|(_, window)| (looks_like_call(&window.title), window.active))
            .map(|(index, _)| index)
    })
}

pub fn is_browser(app_id: &str) -> bool {
    normal(app_id)
        .split('-')
        .any(|part| BROWSERS.contains(&part))
}

/// A short name for the panel, for example "Discord" or "Meet".
pub fn label(app_name: &str, window: Option<&Window>) -> String {
    let page = window
        .filter(|window| is_browser(&window.app_id))
        .and_then(|window| {
            if let Some(service) = service(&window.title) {
                return Some(service.to_owned());
            }
            let page = page_title(&window.title);
            (looks_like_call(page) && page.chars().count() <= LABEL_MAX).then(|| page.to_owned())
        });
    page.unwrap_or_else(|| shorten(service(app_name).unwrap_or(app_name)))
}

/// The title without the browser's name at the end and without a count of messages in front.
fn page_title(title: &str) -> &str {
    let title = [" - ", " — ", " – "]
        .iter()
        .filter_map(|separator| title.rfind(separator))
        .max()
        .map_or(title, |end| &title[..end]);
    match title
        .strip_prefix('(')
        .and_then(|title| title.split_once(") "))
    {
        Some((count, rest)) if count.bytes().all(|byte| byte.is_ascii_digit()) => rest,
        _ => title,
    }
    .trim()
}

fn shorten(name: &str) -> String {
    let name = name.trim();
    if name.chars().count() <= LABEL_MAX {
        return name.to_owned();
    }
    let start: String = name.chars().take(LABEL_MAX).collect();
    // End at a word if that leaves enough.
    let start = match start.rsplit_once(' ') {
        Some((words, _)) if words.chars().count() >= 4 => words,
        _ => start.trim_end(),
    };
    format!("{start}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(app_id: &str, title: &str, active: u64) -> Window {
        Window {
            id: String::new(),
            app_id: app_id.into(),
            title: title.into(),
            activated: false,
            active,
        }
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn programs_and_application_ids() {
        assert!(same_app("brave", "brave-browser"));
        assert!(same_app(
            "brave",
            "brave-cinhimbnkkaeohfgghhklpknlkffjgod-Default"
        ));
        assert!(same_app("chrome", "google-chrome"));
        assert!(same_app("msedge", "microsoft-edge"));
        assert!(same_app("Discord", "discord"));
        assert!(same_app("com.discordapp.Discord", "discord"));
        assert!(same_app("brave_browser", "brave-browser"));
        assert!(!same_app("brave", "bravery"));
        assert!(!same_app("sh", "sh-tool"));
        assert!(!same_app("", "discord"));
        assert!(!same_app("discord", ""));
    }

    #[test]
    fn nearest_process_wins() {
        let windows = [window("foot", "shell", 9), window("discord", "Friends", 1)];
        assert_eq!(
            choose(&names(&["helper", "Discord", "foot"]), &windows),
            Some(1)
        );
        assert_eq!(choose(&names(&["helper", "foot"]), &windows), Some(0));
        assert_eq!(choose(&names(&["helper"]), &windows), None);
    }

    #[test]
    fn window_that_looks_like_a_call_wins() {
        let windows = [
            window("brave-browser", "News - Brave", 9),
            window("brave-browser", "Meet - abc-defg-hij - Brave", 2),
            window("brave-browser", "Mail - Brave", 5),
        ];
        assert_eq!(choose(&names(&["brave"]), &windows), Some(1));
    }

    #[test]
    fn otherwise_the_last_active_window_wins() {
        let windows = [
            window("firefox", "One", 3),
            window("firefox", "Two", 7),
            window("firefox", "Three", 1),
        ];
        assert_eq!(choose(&names(&["firefox"]), &windows), Some(1));
    }

    #[test]
    fn titles_of_calls() {
        assert!(looks_like_call("Zoom Meeting"));
        assert!(looks_like_call("Weekly meeting - Firefox"));
        assert!(looks_like_call("(2) Discord | #general"));
        assert!(!looks_like_call("Recall of products"));
        assert!(!looks_like_call("How to meet people - Brave"));
    }

    #[test]
    fn labels() {
        let label = |name, app_id, title| label(name, Some(&window(app_id, title, 0)));
        assert_eq!(
            label("Brave Web Browser", "brave-browser", "Meet - abc - Brave"),
            "Meet"
        );
        assert_eq!(label("Brave", "brave-browser", "News - Brave"), "Brave");
        assert_eq!(
            label("Firefox", "firefox", "(3) Team call — Mozilla Firefox"),
            "Team call"
        );
        assert_eq!(label("Discord", "discord", "#general | Friends"), "Discord");
        assert_eq!(
            label("Microsoft Teams for Linux", "teams-for-linux", "Chat"),
            "Teams"
        );
        assert_eq!(
            super::label("Sound Recorder Deluxe", None),
            "Sound Recorder…"
        );
    }
}
