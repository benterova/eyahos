// SPDX-License-Identifier: GPL-3.0-only

//! The installed applications, to find the one behind a media player.
//!
//! The rules are those of the home screen (`apps.rs` of tablet-home), so that both lead to the same window.

use freedesktop_desktop_entry as fde;
use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;

/// An application, as its desktop file describes it.
#[derive(Debug, Clone)]
pub struct App {
    pub id: String,
    pub name: String,
    pub icon: String,
    wm_class: Option<String>,
    entry: fde::DesktopEntry,
}

impl App {
    fn new(entry: fde::DesktopEntry, locales: &[String]) -> Self {
        Self {
            id: entry.appid.clone(),
            name: entry
                .name(locales)
                .unwrap_or(Cow::Borrowed(&entry.appid))
                .into_owned(),
            icon: entry.icon().unwrap_or(&entry.appid).to_owned(),
            wm_class: entry.startup_wm_class().map(ToOwned::to_owned),
            entry,
        }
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

    fn is_web(&self) -> bool {
        let exec = self.entry.exec().unwrap_or_default();
        is_web_id(&self.id) || exec.contains("--app-id=") || exec.contains("--app=")
    }

    /// The program that the desktop file starts, without what only leads to it.
    fn program(&self) -> String {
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

impl App {
    pub async fn start(&self, bus: &zbus::Connection, token: Option<String>) {
        let environment = token.into_iter().flat_map(|token| {
            [
                ("XDG_ACTIVATION_TOKEN".to_owned(), token.clone()),
                ("DESKTOP_STARTUP_ID".to_owned(), token),
            ]
        });
        let no_files: &[&str] = &[];
        let result = cosmic_launch::Launcher::new(self)
            .env_vars(environment)
            .working_directory(self.entry.path())
            .spawn(bus, no_files)
            .await;
        if let Err(err) = result {
            tracing::error!("cannot start {}: {err:?}", self.id);
        }
    }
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

/// All applications that belong in a menu on COSMIC, by name.
pub fn load() -> Vec<Arc<App>> {
    let locales = fde::get_languages_from_env();
    let mut seen = HashSet::new();
    let mut apps: Vec<_> = fde::Iter::new(fde::default_paths())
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
        })
        .map(|entry| Arc::new(App::new(entry, &locales)))
        .collect();
    // Of several that fit equally well the first one counts, so the order must not depend on the disk.
    apps.sort_by_cached_key(|app| (fold(&app.name), app.id.clone()));
    apps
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
}
