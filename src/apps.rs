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
mod tests {
    use super::*;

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
    fn programs_are_recognized_by_id_or_name() {
        let app = app("Brave Browser");
        assert!(app.is_called("BRAVE BROWSER"));
        assert!(!app.is_called(""));
    }
}
