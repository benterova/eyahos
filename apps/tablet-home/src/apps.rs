// SPDX-License-Identifier: GPL-3.0-only

//! The installed applications: finding, sorting and searching them.

use crate::config::HomeConfig;
use freedesktop_desktop_entry as fde;
use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub id: String,
    pub name: String,
}

/// An application, as its desktop file describes it.
#[derive(Debug, Clone)]
pub struct App {
    pub id: String,
    pub name: String,
    /// Folded name, for sorting and searching.
    key: String,
    keywords: Vec<String>,
    pub icon: String,
    pub actions: Vec<Action>,
    wm_class: Option<String>,
    entry: fde::DesktopEntry,
}

impl App {
    fn new(entry: fde::DesktopEntry, locales: &[String]) -> Self {
        let name = entry
            .name(locales)
            .unwrap_or(Cow::Borrowed(&entry.appid))
            .into_owned();
        let mut keywords: Vec<_> = entry
            .keywords(locales)
            .unwrap_or_default()
            .iter()
            .map(|word| fold(word))
            .collect();
        keywords.extend(entry.generic_name(locales).map(|name| fold(&name)));
        let name = match without_prefix(&name) {
            Some(short) => {
                keywords.push(fold(&name));
                short
            }
            None => name,
        };
        let actions = entry
            .actions()
            .unwrap_or_default()
            .into_iter()
            .filter(|action| !action.is_empty())
            .filter_map(|action| {
                entry.action_exec(action)?;
                Some(Action {
                    id: action.to_owned(),
                    name: entry.action_name(action, locales)?.into_owned(),
                })
            })
            .collect();
        Self {
            id: entry.appid.clone(),
            key: fold(&name),
            name,
            keywords,
            icon: entry.icon().unwrap_or(&entry.appid).to_owned(),
            actions,
            wm_class: entry.startup_wm_class().map(ToOwned::to_owned),
            entry,
        }
    }

    pub fn rename(&mut self, name: &str) {
        name.clone_into(&mut self.name);
        self.key = fold(name);
    }

    pub fn letter(&self) -> char {
        letter(&self.key)
    }

    /// How surely a window with this application id belongs to this application, 0 if it does not.
    pub fn kinship(&self, window: &str) -> u8 {
        let window = window.strip_suffix(".desktop").unwrap_or(window);
        if window.is_empty() {
            return 0;
        }
        let same = |own: &str| own.eq_ignore_ascii_case(window);
        if same(&self.id) {
            return 6;
        }
        let class = self.wm_class.as_deref().unwrap_or_default();
        // A web application is not its browser, although both come from the same program.
        let (is_web, window_is_web) = (self.is_web(), is_web_id(window));
        if is_web || window_is_web {
            let of = |id: &str| web_key(id).map(str::to_ascii_lowercase);
            let own = of(&self.id).or_else(|| of(class));
            return match (own, of(window)) {
                (Some(own), Some(window)) if own == window => 5,
                _ if is_web && window_is_web && same(class) => 5,
                _ => 0,
            };
        }
        if same(class) {
            return 5;
        }
        if self.entry.desktop_entry("X-Flatpak").is_some_and(same) {
            return 4;
        }
        // `org.example.Player` and `player`, or `some-app` and `some_app`.
        let plain = |id: &str| {
            let last = id.rsplit('.').next().unwrap_or(id);
            let letters = last.chars().filter(|c| c.is_alphanumeric());
            letters.flat_map(char::to_lowercase).collect::<String>()
        };
        let name = plain(window);
        let short = !window.contains('.') || !self.id.contains('.');
        if short && !name.is_empty() && name == plain(&self.id) {
            return 3;
        }
        let program = self.program();
        u8::from(!program.is_empty() && !window.contains('.') && name == plain(&program)) * 2
    }

    pub fn is_web(&self) -> bool {
        let exec = self.entry.exec().unwrap_or_default();
        is_web_id(&self.id) || exec.contains("--app-id=") || exec.contains("--app=")
    }

    /// Whether it starts a browser with a profile of its own, in the same process as the others.
    pub fn has_profile(&self) -> bool {
        self.entry.exec().unwrap_or_default().contains("--profile-directory=")
    }

    /// What the application may call itself, whatever the owner calls it.
    pub fn own_names(&self) -> Vec<String> {
        let name = self.entry.name::<&str>(&[]).map(Cow::into_owned);
        let mut names: Vec<_> = [Some(self.id.clone()), name, self.wm_class.clone()]
            .into_iter()
            .flatten()
            .collect();
        names.dedup();
        names
    }

    /// The program that the desktop file starts, without what only leads to it.
    pub fn program(&self) -> String {
        let mut words = self.entry.exec().unwrap_or_default().split_whitespace();
        let first = words.next().unwrap_or_default().trim_matches('"');
        let first = first.rsplit('/').next().unwrap_or_default();
        match first {
            "flatpak" => words
                .find_map(|word| word.strip_prefix("--command="))
                .unwrap_or_default()
                .to_owned(),
            // These start many different applications.
            "env" | "sh" | "bash" | "python" | "python3" | "electron" | "java" | "snap"
            | "wine" | "gapplication" => String::new(),
            _ => first.to_owned(),
        }
    }

    /// The action of the desktop file that opens another window.
    pub fn new_window(&self) -> Option<&Action> {
        self.actions.iter().find(|action| {
            let letters = action.id.chars().filter(|c| c.is_alphanumeric());
            let id: String = letters.flat_map(char::to_lowercase).collect();
            id == "newwindow" || id == "newemptywindow"
        })
    }

    /// Whether the application cannot have a second window.
    pub fn single_window(&self) -> bool {
        self.entry.single_main_window()
    }

    /// Whether another program means this application when it names itself `name`.
    pub fn is_called(&self, name: &str) -> bool {
        !name.is_empty()
            && [Some(&self.id), Some(&self.name), self.wm_class.as_ref()]
                .into_iter()
                .flatten()
                .any(|own| own.eq_ignore_ascii_case(name))
    }
}

impl cosmic_launch::Executable for App {
    fn name(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.name)
    }

    fn appid(&self) -> Option<&str> {
        Some(&self.id)
    }

    fn exec<'a>(&'a self, action: Option<&str>) -> &'a str {
        action
            .map_or_else(
                || self.entry.exec(),
                |action| self.entry.action_exec(action),
            )
            .unwrap_or_default()
    }

    fn path(&self) -> Option<&str> {
        self.entry.path.to_str()
    }

    fn working_directory(&self) -> Option<&str> {
        self.entry.path()
    }

    fn is_terminal(&self) -> bool {
        self.entry.terminal()
    }
}

/// The name without the name of the desktop in front of it. That is the same for many applications here, and would put
/// all of them under C.
fn without_prefix(name: &str) -> Option<String> {
    let short = ["cosmic ", "cosmic-ext-"].iter().find_map(|prefix| {
        let start = name.get(..prefix.len())?;
        start
            .eq_ignore_ascii_case(prefix)
            .then(|| name[prefix.len()..].trim())
    })?;
    let mut letters = short.chars();
    let first = letters.next()?;
    Some(first.to_uppercase().chain(letters).collect())
}

/// Whether an id has the form that browsers of the Chromium family give to web applications, such as
/// `brave-abcdef-Default` or `crx_abcdef`.
fn is_web_id(id: &str) -> bool {
    web_key(id).is_some()
}

const WEB_BROWSERS: [&str; 5] = ["brave", "chrome", "chromium", "msedge", "vivaldi"];

/// The browser of the Chromium family that a program is, by its name.
pub fn browser(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    WEB_BROWSERS
        .into_iter()
        .find(|browser| lower.split(['-', '.', ' ']).any(|word| word == *browser))
}

/// The browser that a web application belongs to, by its id.
pub fn web_browser(id: &str) -> Option<&'static str> {
    let lower = id.to_ascii_lowercase();
    web_key(id)?;
    // `brave-abcd-Default`, also at the end of a longer id.
    WEB_BROWSERS
        .into_iter()
        .find(|browser| lower.contains(&format!("{browser}-")))
}

/// The part of the id of a web application that is its own.
fn web_key(id: &str) -> Option<&str> {
    // Ids are ASCII. Others are no web applications.
    if !id.is_ascii() {
        return None;
    }
    let lower = id.to_ascii_lowercase();
    if let Some(at) = lower.find("crx_") {
        return Some(&id[at + 4..]).filter(|key| !key.is_empty());
    }
    let start = lower.rfind('.').map_or(0, |dot| dot + 1);
    // Addresses in ids have dots, too.
    let start = WEB_BROWSERS
        .iter()
        .filter_map(|browser| Some(lower.find(&format!("{browser}-"))? + browser.len() + 1))
        .min()
        .unwrap_or(start);
    let end = lower
        .rfind("-default")
        .filter(|at| at + 8 == lower.len())
        .or_else(|| lower.rfind("-profile"))?;
    (start < end && start > 0).then(|| &id[start..end])
}

/// Lower case and without accents.
pub fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
            'ď' | 'đ' => 'd',
            'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
            'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
            'ł' | 'ľ' | 'ļ' | 'ĺ' => 'l',
            'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
            'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => 'o',
            'ŕ' | 'ř' => 'r',
            'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => 's',
            'ţ' | 'ť' | 'ț' => 't',
            'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
            'ý' | 'ÿ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            other => other,
        })
        // Lower case letters such as `i̇` come with a separate accent.
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .collect()
}

/// The section of a folded name. Everything that does not start with a letter is in `#`, which comes first.
fn letter(key: &str) -> char {
    key.chars()
        .find(|c| c.is_alphanumeric())
        .filter(|c| c.is_alphabetic())
        .and_then(|c| c.to_uppercase().next())
        .unwrap_or('#')
}

fn order(app: &App) -> (bool, char, &str, &str) {
    let letter = app.letter();
    (
        letter != '#',
        letter,
        app.key.trim_start_matches(|c: char| !c.is_alphanumeric()),
        &app.id,
    )
}

/// All applications that belong in a menu on COSMIC, in alphabetical order.
pub fn load(config: &HomeConfig) -> Vec<Arc<App>> {
    let locales = fde::get_languages_from_env();
    let mut seen = HashSet::new();
    let entries = fde::Iter::new(fde::default_paths())
        .filter_map(|path| fde::DesktopEntry::from_path(path, Some(&locales)).ok())
        // The first directory wins, also when it hides an application.
        .filter(|entry| seen.insert(entry.appid.clone()))
        .filter(|entry| {
            !entry.hidden()
                && !entry.no_display()
                && entry.exec().is_some()
                && entry.type_().is_none_or(|kind| kind == "Application")
                && entry.only_show_in().is_none_or(|on| on.contains(&"COSMIC"))
                && entry.not_show_in().is_none_or(|on| !on.contains(&"COSMIC"))
        });
    let mut apps: Vec<_> = entries
        .map(|entry| {
            let mut app = App::new(entry, &locales);
            if let Some(name) = config.names.get(&app.id) {
                app.rename(name);
            }
            app
        })
        .collect();
    apps.sort_by(|a, b| order(a).cmp(&order(b)));
    apps.into_iter().map(Arc::new).collect()
}

/// The sections of a sorted list: each letter and the index of its first application.
pub fn sections(apps: &[Arc<App>]) -> Vec<(char, usize)> {
    let mut sections: Vec<(char, usize)> = Vec::new();
    for (index, app) in apps.iter().enumerate() {
        let letter = app.letter();
        if sections.last().is_none_or(|(last, _)| *last != letter) {
            sections.push((letter, index));
        }
    }
    sections
}

/// How well an application fits the search. Lower is better.
fn rank(app: &App, query: &str) -> Option<u32> {
    let words = || app.key.split(|c: char| !c.is_alphanumeric());
    if app.key.starts_with(query) {
        Some(0)
    } else if words().any(|word| word.starts_with(query)) {
        Some(1)
    } else if query.chars().count() > 1
        && words()
            .filter_map(|word| word.chars().next())
            .collect::<String>()
            .starts_with(query)
    {
        // Initials.
        Some(2)
    } else if app.key.contains(query) {
        Some(3)
    } else if app.keywords.iter().any(|word| word.starts_with(query)) {
        Some(4)
    } else {
        None
    }
}

/// The applications that match, best first. Hidden applications are included.
pub fn search(apps: &[Arc<App>], query: &str) -> Vec<Arc<App>> {
    let query = fold(query.trim());
    let mut found: Vec<_> = apps
        .iter()
        .filter_map(|app| Some((rank(app, &query)?, app)))
        .collect();
    // Stable, so equal matches stay in alphabetical order.
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, app)| app.clone()).collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn installed(id: &str, exec: &str, class: Option<&str>) -> App {
        let mut entry = fde::DesktopEntry::from_appid(id.to_owned());
        entry.add_desktop_entry("Name".into(), id.into());
        entry.add_desktop_entry("Exec".into(), exec.into());
        if let Some(class) = class {
            entry.add_desktop_entry("StartupWMClass".into(), class.into());
        }
        App::new(entry, &[])
    }

    fn app(name: &str) -> Arc<App> {
        let mut entry = fde::DesktopEntry::from_appid(name.to_lowercase());
        entry.add_desktop_entry("Name".into(), name.into());
        Arc::new(App::new(entry, &[]))
    }

    fn sorted(names: &[&str]) -> Vec<Arc<App>> {
        let mut apps: Vec<_> = names.iter().map(|name| app(name)).collect();
        apps.sort_by(|a, b| order(a).cmp(&order(b)));
        apps
    }

    fn names(apps: &[Arc<App>]) -> Vec<&str> {
        apps.iter().map(|app| app.name.as_str()).collect()
    }

    #[test]
    fn sorting_ignores_case_and_accents() {
        let apps = sorted(&[
            "zed",
            "Éclair",
            "Files",
            "edit",
            "Ångström",
            "7-Zip",
            "(beta) Maps",
        ]);
        assert_eq!(
            names(&apps),
            [
                "7-Zip",
                "Ångström",
                "(beta) Maps",
                "Éclair",
                "edit",
                "Files",
                "zed"
            ]
        );
    }

    #[test]
    fn sections_start_at_their_first_application() {
        let apps = sorted(&["Files", "Firefox", "Brave", "2048", "Éclair"]);
        assert_eq!(sections(&apps), [('#', 0), ('B', 1), ('E', 2), ('F', 3)]);
    }

    #[test]
    fn other_scripts_have_their_own_letters() {
        assert_eq!(app("Карты").letter(), 'К');
        assert_eq!(app("地图").letter(), '地');
    }

    #[test]
    fn search_prefers_the_start_of_the_name() {
        let apps = sorted(&["Text Editor", "Terminal", "Contexts", "Settings"]);
        assert_eq!(
            names(&search(&apps, "te")),
            ["Terminal", "Text Editor", "Contexts"]
        );
        assert_eq!(names(&search(&apps, "  EDIT ")), ["Text Editor"]);
        assert!(search(&apps, "xyz").is_empty());
    }

    #[test]
    fn search_finds_initials() {
        let apps = sorted(&["Visual Studio Code", "Videos"]);
        assert_eq!(names(&search(&apps, "vsc")), ["Visual Studio Code"]);
    }

    #[test]
    fn the_name_of_the_desktop_does_not_count() {
        let apps = sorted(&[
            "COSMIC Reader",
            "Cosmic Tweaks",
            "cosmic-ext-calculator",
            "Cosmic",
            "Cosmicomics",
            "Zed",
        ]);
        assert_eq!(
            names(&apps),
            [
                "Calculator",
                "Cosmic",
                "Cosmicomics",
                "Reader",
                "Tweaks",
                "Zed"
            ]
        );
        assert_eq!(apps[3].letter(), 'R');
        assert_eq!(names(&search(&apps, "cosmic r")), ["Reader"]);
        assert_eq!(names(&search(&apps, "cosmic")).len(), 5);
        assert_eq!(names(&search(&apps, "twe")), ["Tweaks"]);
        assert_eq!(without_prefix("COSMIC "), None);
        assert_eq!(without_prefix("Éclair"), None);
    }

    #[test]
    fn windows_find_their_application() {
        let files = installed("com.system76.CosmicFiles", "cosmic-files %U", None);
        assert_eq!(files.kinship("com.system76.CosmicFiles"), 6);
        assert_eq!(files.kinship("COM.SYSTEM76.cosmicfiles"), 6);
        assert_eq!(files.kinship("com.system76.CosmicTerm"), 0);
        assert_eq!(files.kinship("org.gnome.Files"), 0);
        assert_eq!(files.kinship(""), 0);
        let claude = installed(
            "claude-desktop",
            "/usr/bin/claude-desktop %u",
            Some("Claude"),
        );
        assert!(claude.kinship("claude") > 0 && claude.kinship("Claude-Desktop") > 0);
        let teams =
            "flatpak run --command=teams-for-linux com.github.IsmaelMartinez.teams_for_linux";
        let teams = installed("com.github.IsmaelMartinez.teams_for_linux", teams, None);
        assert!(teams.kinship("teams-for-linux") > 0);
        let vesktop = installed(
            "dev.vencord.Vesktop",
            "flatpak run dev.vencord.Vesktop",
            None,
        );
        assert!(vesktop.kinship("vesktop") > 0 && vesktop.kinship("flatpak") == 0);
        let code = installed("editor", "/opt/bin/code --new", None);
        assert!(code.kinship("Code") > 0);
    }

    #[test]
    fn web_applications_are_not_their_browser() {
        let exec = "/usr/bin/brave --profile-directory=Default --app-id=abcd";
        let browser = installed("brave-browser", "/usr/bin/brave %U", Some("brave-browser"));
        let web = installed("brave-abcd-Default", exec, Some("crx_abcd"));
        let flatpak = "com.brave.Browser.flextop.brave-abcd-Default";
        let flatpak = installed(flatpak, exec, Some("crx_abcd"));
        let other = installed("brave-efgh-Default", exec, Some("brave-browser"));
        for window in ["brave-abcd-Default", "crx_abcd", "BRAVE-ABCD-DEFAULT"] {
            assert_eq!(browser.kinship(window), 0, "{window}");
            assert_eq!(other.kinship(window), 0, "{window}");
            assert!(web.kinship(window) > 0, "{window}");
            assert!(flatpak.kinship(window) > 0, "{window}");
        }
        for window in ["brave-browser", "Brave-browser", "brave"] {
            assert!(browser.kinship(window) > 0, "{window}");
            assert_eq!(web.kinship(window) + other.kinship(window), 0, "{window}");
        }
        let page = installed("brave-example.com__mail-Default", exec, None);
        assert!(page.kinship("brave-example.com__mail-Default") > 0);
        assert_eq!(page.kinship("brave-example.com__news-Default"), 0);
    }

    #[test]
    fn programs_are_recognized_by_id_or_name() {
        let app = app("Brave Browser");
        assert!(app.is_called("BRAVE BROWSER"));
        assert!(!app.is_called(""));
    }
}
