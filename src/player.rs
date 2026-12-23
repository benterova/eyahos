// SPDX-License-Identifier: GPL-3.0-only

//! Finds the application and the window behind a media player.
//!
//! This is `player.rs` of the home screen (tablet-home), so that a tap leads to the same window in both. Keep them equal.
//!
//! A player on the bus says little about itself, and browsers only that they are a browser. The process that owns the
//! bus name says more. Which of several windows of a browser plays is told by their titles, which contain the title of
//! what plays as long as its tab is in front. Not every page does that, and tabs change, so the window is remembered.

use crate::apps::{App, browser, fold, web_browser};
use crate::media::Media;
use crate::tasks::Task;
use std::path::Path;
use std::sync::Arc;

/// Names of the application that a process belongs to, the surest first.
pub fn process_names(pid: u32) -> Vec<String> {
    let process = Path::new("/proc").join(pid.to_string());
    let read = |name: &str| std::fs::read(process.join(name)).unwrap_or_default();
    let text = |name: &str| String::from_utf8_lossy(&read(name)).into_owned();
    let cgroup = text("cgroup");
    // In a Flatpak this is the process that passes on the messages. It is in the same sandbox.
    let sandbox = flatpak_name(&text("root/.flatpak-info"));
    let program = program_name(&text("cmdline"));
    // The browser of a web application may have been started by another one, so this comes last.
    let unit = unit_name(&cgroup);
    let mut names: Vec<_> = [sandbox, program, unit].into_iter().flatten().collect();
    names.dedup();
    names
}

fn flatpak_name(info: &str) -> Option<String> {
    let name = info.lines().find_map(|line| line.strip_prefix("name="))?;
    Some(name.trim().to_owned())
}

fn program_name(command: &str) -> Option<String> {
    let mut words = command.split('\0').filter(|word| !word.is_empty());
    // Browsers write all of their arguments into the first word.
    let first = words.next()?.split(" --").next()?;
    let base = |path: &str| path.rsplit('/').next().unwrap_or(path).trim().to_owned();
    let name = base(first);
    let runs_others = [
        "python", "node", "electron", "java", "gjs", "bwrap", "sh", "bash",
    ]
    .iter()
    .any(|other| {
        let version = name.strip_prefix(other);
        version.is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit() || c == '.'))
    });
    if runs_others {
        let script = base(words.find(|word| !word.starts_with('-'))?);
        let script = script.rsplit_once('.').map_or(&*script, |(name, _)| name);
        return Some(script.to_owned()).filter(|script| !script.is_empty());
    }
    Some(name).filter(|name| !name.is_empty() && name != "xdg-dbus-proxy")
}

/// The id in a unit such as `app-cosmic-org.example.Player-1234.scope`.
fn unit_name(cgroup: &str) -> Option<String> {
    let unit = cgroup.trim_end().rsplit('/').next()?;
    let unit = unit.strip_prefix("app-")?;
    let (unit, _) = unit.rsplit_once('.')?;
    let unit = unit.split('@').next()?;
    let mut parts: Vec<_> = unit.split('-').collect();
    if parts.len() > 1 && parts.last()?.chars().all(|c| c.is_ascii_alphanumeric()) {
        let last = parts.last()?;
        if last.chars().any(|c| c.is_ascii_digit()) && !last.contains('.') {
            parts.pop();
        }
    }
    Some(parts.last()?.replace("\\x2d", "-")).filter(|id| !id.is_empty())
}

/// Remembers which window plays.
#[derive(Debug, Default)]
pub struct Memory {
    player: String,
    title: String,
    playing: bool,
    window: Option<u32>,
}

impl Memory {
    /// Something about the player changed. `active` is the window in front.
    pub fn update(
        &mut self,
        media: Option<&Media>,
        apps: &[Arc<App>],
        tasks: &[Task],
        active: Option<u32>,
    ) {
        let Some(media) = media else {
            // Between two videos a browser may have no player for a moment.
            self.playing = false;
            return;
        };
        if media.player != self.player {
            *self = Self::default();
            self.player.clone_from(&media.player);
        }
        let starts = media.playing && !self.playing;
        let other = media.title != self.title;
        let (_, windows) = windows(media, apps, tasks);
        let open = |id: Option<u32>| id.filter(|id| windows.iter().any(|task| task.id == *id));
        let known = open(self.window);
        // To go on with the same video is no hint: that also works from the home view and from the panel.
        if other || known.is_none() {
            self.window = similar(&media.title, &windows)
                .or_else(|| open(active.filter(|_| starts)))
                .or(known);
        }
        self.title.clone_from(&media.title);
        self.playing = media.playing;
    }

    /// The application of a player and its window, if it has one. `tasks` has the window used last first.
    pub fn find<'a>(
        &mut self,
        media: &Media,
        apps: &'a [Arc<App>],
        tasks: &'a [Task],
    ) -> (Option<&'a Arc<App>>, Option<u32>) {
        let (app, windows) = windows(media, apps, tasks);
        let title = fold(&media.title);
        let title = title.trim();
        let plays = |task: &&&Task| title.chars().count() > 2 && fold(&task.title).contains(title);
        let known = |task: &&&Task| Some(task.id) == self.window;
        let sure = windows
            .iter()
            .filter(plays)
            .find(known)
            .or_else(|| windows.iter().find(plays));
        let window = sure
            .or_else(|| windows.iter().find(known))
            .or_else(|| windows.first())
            .copied();
        if let Some(task) = sure {
            self.window = Some(task.id);
        }
        // The window may belong to a web application, which is the better answer then.
        let app = window.and_then(|task| task.app.as_ref()).or(app);
        (app, window.map(|task| task.id))
    }
}

/// The window that shares the most words with a title: at least two, half of them, and more than any other window.
fn similar(title: &str, windows: &[&Task]) -> Option<u32> {
    let words = |text: &str| -> Vec<String> {
        let mut words: Vec<_> = fold(text)
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        words.sort();
        words.dedup();
        words
    };
    let title = words(title);
    let mut ranked: Vec<_> = windows
        .iter()
        .map(|task| {
            let other = words(&task.title);
            (
                title.iter().filter(|word| other.contains(word)).count(),
                task.id,
            )
        })
        .collect();
    ranked.sort_by_key(|(count, _)| std::cmp::Reverse(*count));
    let (count, id) = *ranked.first()?;
    let next = ranked.get(1).map_or(0, |(count, _)| *count);
    (count >= 2 && count * 2 >= title.len() && count > next).then_some(id)
}

/// The application of a player and all windows it may play in, the likely ones first.
fn windows<'a>(
    media: &Media,
    apps: &'a [Arc<App>],
    tasks: &'a [Task],
) -> (Option<&'a Arc<App>>, Vec<&'a Task>) {
    let app = media.names().find_map(|name| {
        let best = |rank: &dyn Fn(&App) -> u8| {
            let ranked = apps.iter().map(|app| (rank(app), app));
            ranked
                .filter(|(rank, _)| *rank > 0)
                .reduce(|best, other| if other.0 > best.0 { other } else { best })
                .map(|(_, app)| app)
        };
        best(&|app| app.kinship(name)).or_else(|| best(&|app| app.is_called(name).into()))
    });

    // Browsers have several names: `brave`, `brave-browser`, `brave-browser-stable`.
    // Browsers made from Chromium may also use its name on the bus, Brave does. So any other name counts more.
    let family = (media.names().filter_map(browser))
        .reduce(|best, other| if best == "chromium" { other } else { best });
    let is_family =
        |id: &str| family.is_some() && web_browser(id).is_none() && browser(id) == family;
    let app = app.or_else(|| apps.iter().find(|app| is_family(&app.id)));

    let own = |task: &&Task| {
        let same = |app: &App| task.app.as_ref().is_some_and(|other| other.id == app.id);
        app.is_some_and(|app| same(app) || app.kinship(&task.app_id) > 0)
            || is_family(&task.app_id)
            || media
                .names()
                .any(|name| name.eq_ignore_ascii_case(&task.app_id))
    };
    // Web applications run in the process of their browser and play in its name.
    let web = |task: &&Task| family.is_some() && web_browser(&task.app_id) == family;
    // Its own pages, such as `brave://settings`, do not play.
    let internal = |task: &&Task| {
        family.is_some_and(|name| fold(&task.title).starts_with(&format!("{name}://")))
    };
    let mut windows: Vec<_> = tasks.iter().filter(|task| own(task) || web(task)).collect();
    windows.sort_by_key(internal);
    (app, windows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::tests::installed;
    use crate::tasks::{Tasks, Window};
    use std::time::Instant;

    fn media(title: &str, names: [&str; 2], process: &[&str]) -> Media {
        Media {
            names: names.map(Into::into),
            process: process.iter().map(|name| (*name).to_owned()).collect(),
            title: title.into(),
            ..Media::default()
        }
    }

    fn apps() -> Vec<Arc<App>> {
        [
            installed(
                "brave-browser",
                "/usr/bin/brave-browser-stable %U",
                Some("brave-browser"),
            ),
            installed(
                "brave-abcd-Default",
                "brave --app-id=abcd",
                Some("crx_abcd"),
            ),
            installed(
                "org.jellyfin.JellyfinDesktop",
                "flatpak run org.jellyfin.JellyfinDesktop",
                None,
            ),
            installed("mpv", "mpv --player-operation-mode=pseudo-gui -- %U", None),
        ]
        .into_iter()
        .map(Arc::new)
        .collect()
    }

    /// Windows as (application, title). The last was used last.
    fn windows(list: &[(&str, &str)]) -> Tasks {
        let mut tasks = Tasks::new();
        for (id, (app, title)) in (1..).zip(list) {
            let window = Window {
                id,
                app_id: (*app).into(),
                title: (*title).into(),
                active: false,
            };
            tasks.update(window, Instant::now());
        }
        tasks.all.reverse();
        tasks.name_all(&apps());
        tasks
    }

    fn found(media: &Media, tasks: &Tasks, source: Option<u32>) -> (String, Option<u32>) {
        let apps = apps();
        let mut memory = Memory {
            window: source,
            ..Memory::default()
        };
        let (app, window) = memory.find(media, &apps, &tasks.all);
        (app.map(|app| app.id.clone()).unwrap_or_default(), window)
    }

    #[test]
    fn the_window_of_a_browser_that_plays() {
        let brave = media("Rain Sounds", ["brave-browser", "Brave"], &["brave"]);
        let tasks = windows(&[
            ("brave-browser", "Rain sounds - Videos - Brave"),
            ("brave-browser", "News - Brave"),
            ("brave-abcd-Default", "Mail"),
        ]);
        assert_eq!(
            found(&brave, &tasks, None),
            ("brave-browser".into(), Some(1))
        );
        // The tab is in the background.
        let other = media("Something else", ["brave-browser", "Brave"], &["brave"]);
        assert_eq!(found(&other, &tasks, Some(1)).1, Some(1));
        assert_eq!(found(&other, &tasks, None).1, Some(3));
        // A window that has nothing to do with it was in front.
        assert_ne!(found(&other, &tasks, Some(9)).1, Some(9));
    }

    #[test]
    fn the_window_that_plays_is_remembered() {
        let apps = apps();
        let mut memory = Memory::default();
        let playing = |title: &str, playing| Media {
            playing,
            player: "p".into(),
            ..media(title, ["brave-browser", "Brave"], &["brave"])
        };
        let tasks = windows(&[
            ("brave-browser", "Stream - Brave"),
            ("brave-browser", "News - Brave"),
        ]);
        let mut step = |media: Option<Media>, tasks: &Tasks, active| {
            memory.update(media.as_ref(), &apps, &tasks.all, active);
            media.and_then(|media| memory.find(&media, &apps, &tasks.all).1)
        };
        // The page does not show the title. It started in window 1.
        assert_eq!(step(Some(playing("Film", true)), &tasks, Some(1)), Some(1));
        // Paused and started again from the panel, with the other window or none in front.
        for active in [Some(2), None] {
            assert_eq!(step(Some(playing("Film", false)), &tasks, active), Some(1));
            assert_eq!(step(Some(playing("Film", true)), &tasks, active), Some(1));
        }
        // The next video starts by itself.
        assert_eq!(
            step(Some(playing("Second", true)), &tasks, Some(2)),
            Some(1)
        );
        assert_eq!(step(None, &tasks, Some(2)), None);
        // Something else is started in the other window.
        assert_eq!(step(Some(playing("Third", true)), &tasks, Some(2)), Some(2));
        // The title shows it, and another tab is opened then.
        let shows = windows(&[
            ("brave-browser", "Fourth - Brave"),
            ("brave-browser", "News - Brave"),
        ]);
        assert_eq!(
            step(Some(playing("Fourth", true)), &shows, Some(2)),
            Some(1)
        );
        assert_eq!(
            step(Some(playing("Fourth", true)), &tasks, Some(2)),
            Some(1)
        );
        // Its window is closed.
        let mut closed = windows(&[
            ("brave-browser", "Stream - Brave"),
            ("brave-browser", "News - Brave"),
        ]);
        closed.all.retain(|task| task.id == 2);
        assert_eq!(step(Some(playing("Fourth", true)), &closed, None), Some(2));
    }

    #[test]
    fn similar_titles() {
        let find = |title: &str, list: &[(&str, &str)]| {
            let tasks = windows(list);
            similar(title, &tasks.all.iter().collect::<Vec<_>>())
        };
        let list = [
            ("b", "Watch Blue Sky Episode 5 - Stream - Brave"),
            ("b", "News - Brave"),
        ];
        assert_eq!(find("Episode 5 - Blue Sky", &list), Some(1));
        assert_eq!(find("Brave is playing media", &list), None);
        assert_eq!(find("", &list), None);
        let twice = [("b", "Blue Sky 1"), ("b", "Blue Sky 2")];
        assert_eq!(find("Blue Sky", &twice), None);
    }

    #[test]
    fn a_web_application_plays_in_the_name_of_its_browser() {
        let brave = media("Rain Sounds", ["", "Brave"], &["brave"]);
        let tasks = windows(&[
            ("brave-abcd-Default", "Rain Sounds | Music"),
            ("brave-browser", "News - Brave"),
        ]);
        let web = ("brave-abcd-Default".into(), Some(1));
        assert_eq!(found(&brave, &tasks, None), web);
        let hidden = media("Another", ["", "Brave"], &["brave"]);
        assert_eq!(found(&hidden, &tasks, Some(1)), web);
        // Without a title or a source it is the window used last.
        let browser = ("brave-browser".into(), Some(2));
        assert_eq!(found(&hidden, &tasks, None), browser);
        let after = windows(&[
            ("brave-browser", "News - Brave"),
            ("brave-abcd-Default", "Music"),
        ]);
        assert_eq!(
            found(&hidden, &after, None),
            ("brave-abcd-Default".into(), Some(2))
        );
        let alone = windows(&[("brave-abcd-Default", "Music")]);
        assert_eq!(found(&hidden, &alone, None), web);
        // Another browser has nothing to do with it.
        let firefox = media("Rain Sounds", ["firefox", "Firefox"], &["firefox"]);
        assert_eq!(found(&firefox, &tasks, None).1, None);
    }

    /// As seen on the tablet: Brave calls itself Chromium, and the window of the YouTube application is only called "YouTube".
    #[test]
    fn a_web_application_of_a_browser_with_the_name_of_chromium() {
        let playing = |playing| Media {
            playing,
            player: "p".into(),
            ..media(
                "The problem with cowboys",
                ["chromium-browser", "Brave"],
                &["brave"],
            )
        };
        let web = ("brave-abcd-Default".to_owned(), Some(1));
        let settings = ("brave-browser", "brave://app-settings/abcd - Brave");
        // The browser was used last. Its settings do not play.
        let tasks = windows(&[("brave-abcd-Default", "YouTube"), settings]);
        assert_eq!(found(&playing(true), &tasks, None), web);
        // It started in the application, and another page was opened in the browser then.
        let tasks = windows(&[
            ("brave-abcd-Default", "YouTube"),
            ("brave-browser", "News - Brave"),
        ]);
        let apps = apps();
        let mut memory = Memory::default();
        memory.update(Some(&playing(true)), &apps, &tasks.all, Some(1));
        memory.update(Some(&playing(false)), &apps, &tasks.all, Some(2));
        let (app, window) = memory.find(&playing(false), &apps, &tasks.all);
        assert_eq!(
            (app.map(|app| app.id.clone()).unwrap_or_default(), window),
            web
        );
    }

    #[test]
    fn players_with_and_without_a_window() {
        let jellyfin = media("Film", ["", "Player"], &["org.jellyfin.JellyfinDesktop"]);
        let tasks = windows(&[("jellyfindesktop", "Film"), ("mpv", "Film")]);
        let id = "org.jellyfin.JellyfinDesktop";
        assert_eq!(found(&jellyfin, &tasks, None), (id.into(), Some(1)));
        assert_eq!(found(&jellyfin, &windows(&[]), None), (id.into(), None));
        let mpv = media("Film", ["mpv", "mpv"], &["mpv"]);
        assert_eq!(found(&mpv, &tasks, None), ("mpv".into(), Some(2)));
        // Not in the list of applications, but with a window.
        let own = media("Film", ["", "x"], &["my-player"]);
        let tasks = windows(&[("my-player", "x")]);
        assert_eq!(found(&own, &tasks, None), (String::new(), Some(1)));
    }

    #[test]
    fn processes_have_names() {
        assert_eq!(
            program_name("/opt/brave.com/brave/brave --type=x --y").as_deref(),
            Some("brave")
        );
        assert_eq!(
            program_name("/usr/bin/mpv\0film.mkv\0").as_deref(),
            Some("mpv")
        );
        assert_eq!(
            program_name("python3\0-I\0/usr/bin/quod.py\0").as_deref(),
            Some("quod")
        );
        assert_eq!(program_name("xdg-dbus-proxy\0--args=3\0"), None);
        assert_eq!(program_name(""), None);
        let info = "[Application]\nname=org.example.Player\nruntime=x\n";
        assert_eq!(flatpak_name(info).as_deref(), Some("org.example.Player"));
        for (unit, id) in [
            (
                "app-cosmic-org.example.Player-1234.scope",
                "org.example.Player",
            ),
            (
                "app-flatpak-org.example.Player-99.scope",
                "org.example.Player",
            ),
            ("app-cosmic-brave\\x2dbrowser-12.scope", "brave-browser"),
            ("app-mpv.service", "mpv"),
        ] {
            let path = format!("0::/user.slice/app.slice/{unit}\n");
            assert_eq!(unit_name(&path).as_deref(), Some(id));
        }
        assert_eq!(unit_name("0::/user.slice/session-2.scope\n"), None);
    }
}
