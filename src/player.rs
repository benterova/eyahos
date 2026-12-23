// SPDX-License-Identifier: GPL-3.0-only

//! Finds the application and the window behind a media player.
//!
//! A player on the bus says little about itself, and browsers only that they are a browser. The process that owns the
//! bus name says more. Which of several windows of a browser plays is told by their titles, which contain the title of
//! what plays as long as its tab is in front.

use crate::apps::{App, browser, fold, web_browser};
use crate::services::Media;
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

/// The application of a player and its window, if it has one. `tasks` has the window used last first. `source` is the
/// window that was in front when the player started.
pub fn find<'a>(
    media: &Media,
    apps: &'a [Arc<App>],
    tasks: &'a [Task],
    source: Option<u32>,
) -> (Option<&'a Arc<App>>, Option<u32>) {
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
    let family = media.names().find_map(browser);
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
    let candidates = || tasks.iter().filter(own).chain(tasks.iter().filter(web));

    let title = fold(&media.title);
    let title = title.trim();
    let plays = |task: &&Task| title.chars().count() > 2 && fold(&task.title).contains(title);
    let window = candidates()
        .find(plays)
        .or_else(|| candidates().find(|task| Some(task.id) == source))
        .or_else(|| candidates().next());
    // The window may belong to a web application, which is the better answer then.
    let app = window.and_then(|task| task.app.as_ref()).or(app);
    (app, window.map(|task| task.id))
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

    /// Windows as (application, title). The first is the oldest.
    fn windows(list: &[(&str, &str)]) -> Tasks {
        let mut tasks = Tasks::new();
        for (id, (app, title)) in (1..).zip(list) {
            let window = Window {
                id,
                app_id: (*app).into(),
                title: (*title).into(),
                active: false,
            };
            tasks.update(window, 1.6, Instant::now());
        }
        tasks.name_all(&apps());
        tasks
    }

    fn found(media: &Media, tasks: &Tasks, source: Option<u32>) -> (String, Option<u32>) {
        let apps = apps();
        let (app, window) = find(media, &apps, &tasks.all, source);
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
        let last = tasks.all.iter().find(|task| task.app_id == "brave-browser");
        assert_eq!(found(&other, &tasks, None).1, last.map(|task| task.id));
        // A window that has nothing to do with it was in front.
        assert_ne!(found(&other, &tasks, Some(9)).1, Some(9));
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
        // Without a title or a source it is the browser itself.
        let browser = ("brave-browser".into(), Some(2));
        assert_eq!(found(&hidden, &tasks, None), browser);
        let alone = windows(&[("brave-abcd-Default", "Music")]);
        assert_eq!(found(&hidden, &alone, None), web);
        // Another browser has nothing to do with it.
        let firefox = media("Rain Sounds", ["firefox", "Firefox"], &["firefox"]);
        assert_eq!(found(&firefox, &tasks, None).1, None);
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
