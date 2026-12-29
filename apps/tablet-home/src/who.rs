// SPDX-License-Identifier: GPL-3.0-only

//! Tells to which application a process belongs, and which processes an application has.
//!
//! In doubt it says nothing: the answer decides whose sound changes and what is ended.

use crate::apps::{App, browser};
use crate::player;
use std::path::PathBuf;
use std::sync::Arc;

/// What is known about a process.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Names {
    pub sandbox: Option<String>,
    pub program: Option<String>,
    /// The application that the desktop started this process for. Others that it started are in the same unit.
    pub unit: Option<String>,
}

impl Names {
    pub fn of(pid: u32) -> Self {
        let mut names = player::names_of(pid);
        // What was typed into a terminal belongs to the terminal. `claude` there is not the application Claude.
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        if has_terminal(&stat) {
            names.program = None;
        }
        names
    }
}

/// Whether a process is controlled by a terminal, from its line in `/proc`. The name in it may contain anything.
fn has_terminal(stat: &str) -> bool {
    stat.rsplit_once(')')
        .and_then(|(_, rest)| rest.split_whitespace().nth(4))
        .is_some_and(|terminal| terminal != "0")
}

/// The browser itself, not one of its web applications or other profiles.
fn is_main_browser(app: &App, name: &str) -> bool {
    !app.is_web() && !app.has_profile() && browser(&app.program()) == Some(name)
}

fn main_browser<'a>(name: &str, apps: &'a [Arc<App>]) -> Option<&'a Arc<App>> {
    apps.iter()
        .filter(|app| is_main_browser(app, name))
        .min_by_key(|app| app.id.len())
}

/// The browser that this application is only a part of. They share one process, which plays all of their sound.
pub fn part_of<'a>(app: &App, apps: &'a [Arc<App>]) -> Option<&'a Arc<App>> {
    if !app.is_web() && !app.has_profile() {
        return None;
    }
    let name = browser(&app.program()).or_else(|| crate::apps::web_browser(&app.id))?;
    main_browser(name, apps).filter(|main| main.id != app.id)
}

/// The application that a process belongs to.
pub fn owner<'a>(names: &Names, apps: &'a [Arc<App>]) -> Option<&'a Arc<App>> {
    let best = |name: &str, least: u8| {
        let mut fitting: Vec<_> = apps
            .iter()
            .map(|app| (app.kinship(name), app))
            .filter(|(kinship, _)| *kinship >= least)
            .collect();
        let most = fitting.iter().map(|(kinship, _)| *kinship).max()?;
        fitting.retain(|(kinship, _)| *kinship == most);
        // Several entries may start the same program. The one that did is in the name of the unit.
        let unit = names.unit.as_deref().unwrap_or_default();
        let started = fitting.iter().find(|(_, app)| app.id == unit);
        Some(started.or(fitting.first())?.1)
    };
    if let Some(sandbox) = &names.sandbox {
        return best(sandbox, 4);
    }
    if let Some(program) = &names.program {
        if let Some(name) = browser(program) {
            return main_browser(name, apps);
        }
        if let Some(app) = best(program, 2) {
            return Some(app);
        }
    }
    best(names.unit.as_deref()?, 3)
}

/// The processes of an application, and how much memory they fill, in bytes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Running {
    pub pids: Vec<u32>,
    pub memory: u64,
}

/// Looks through all processes of this user.
pub fn running(app: &App, apps: &[Arc<App>]) -> Running {
    use std::os::unix::fs::MetadataExt;
    let mut found = Running::default();
    let own = std::process::id();
    let Ok(user) = std::fs::metadata("/proc/self").map(|data| data.uid()) else {
        return found;
    };
    let processes = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    for entry in processes {
        let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse().ok()) else {
            continue;
        };
        if pid == own || entry.metadata().map(|data| data.uid()).ok() != Some(user) {
            continue;
        }
        if owner(&Names::of(pid), apps).is_some_and(|owner| owner.id == app.id) {
            found.pids.push(pid);
            found.memory += memory(pid);
        }
    }
    found
}

/// Memory that belongs to this process alone, without files that others use, too.
fn memory(pid: u32) -> u64 {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    status
        .lines()
        .find_map(|line| line.strip_prefix("RssAnon:"))
        .and_then(|rest| rest.trim().strip_suffix("kB")?.trim().parse::<u64>().ok())
        .unwrap_or(0)
        * 1024
}

/// Ends the processes at once. They are looked up again, because a number may have gone to another process.
pub fn kill(app: &App, apps: &[Arc<App>]) {
    for pid in running(app, apps).pids {
        if let Some(pid) = i32::try_from(pid).ok().and_then(rustix::process::Pid::from_raw) {
            _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        }
    }
}

/// The program of a process, to check that a number means the process that somebody claims.
pub fn runs(pid: u32, binary: &str) -> bool {
    let link: Option<PathBuf> = std::fs::read_link(format!("/proc/{pid}/exe")).ok();
    link.and_then(|path| Some(path.file_name()?.to_str()? == binary))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::tests::installed;

    fn apps() -> Vec<Arc<App>> {
        [
            ("brave-browser", "Brave", "/usr/bin/brave-browser-stable %U"),
            (
                "brave-browser-Mixer-Media",
                "Brave Mixer Media",
                "/usr/bin/brave-browser-stable --profile-directory=Mixer-Media",
            ),
            (
                "brave-fmpnlio-Default",
                "Claude",
                "/opt/brave.com/brave/brave-browser --profile-directory=Default --app-id=fmpnlio",
            ),
            ("super-auto-pets", "Super Auto Pets", "/usr/local/bin/super-auto-pets"),
            ("rocks.zapfast.ZapFast", "WhatsApp", "/usr/local/bin/zapfast %U"),
            ("com.anthropic.Claude", "Claude", "claude-desktop %U"),
            (
                "rocks.spotifast.Spotifast",
                "Spotify",
                "/usr/bin/flatpak run --command=spotifast rocks.spotifast.Spotifast",
            ),
        ]
        .map(|(id, _, exec)| Arc::new(installed(id, exec, None)))
        .to_vec()
    }

    fn who(sandbox: &str, program: &str, unit: &str) -> Option<String> {
        let some = |name: &str| (!name.is_empty()).then(|| name.to_owned());
        let names = Names {
            sandbox: some(sandbox),
            program: some(program),
            unit: some(unit),
        };
        owner(&names, &apps()).map(|app| app.id.clone())
    }

    #[test]
    fn processes_lead_to_their_application() {
        let is = |got: Option<String>, id: &str| assert_eq!(got.as_deref(), Some(id));
        is(who("", "box64", "super-auto-pets"), "super-auto-pets");
        is(who("", "zapfast", "rocks.zapfast.ZapFast"), "rocks.zapfast.ZapFast");
        is(who("rocks.spotifast.Spotifast", "spotifast", ""), "rocks.spotifast.Spotifast");
        is(who("", "claude-desktop", ""), "com.anthropic.Claude");
    }

    #[test]
    fn a_browser_is_not_one_of_its_web_applications() {
        // Whoever started it: all of its pages play through this process.
        for unit in ["org.chromium.Chromium", "brave-fmpnlio-Default", "rocks.zapfast.ZapFast"] {
            assert_eq!(who("", "brave", unit).as_deref(), Some("brave-browser"));
        }
        let apps = apps();
        let part = |i: usize| part_of(&apps[i], &apps).map(|app| app.id.as_str());
        assert_eq!((part(0), part(3)), (None, None));
        assert_eq!((part(1), part(2)), (Some("brave-browser"), Some("brave-browser")));
    }

    #[test]
    fn terminals_are_recognised() {
        assert!(has_terminal("12 (a) b) S 1 12 12 34816 12 0"));
        assert!(!has_terminal("12 (zapfast) S 1 12 12 0 -1 0"));
        assert!(!has_terminal(""));
    }

    #[test]
    fn a_program_started_by_another_application_is_not_that_application() {
        assert_eq!(
            who("", "zapfast", "super-auto-pets").as_deref(),
            Some("rocks.zapfast.ZapFast")
        );
        assert_eq!(who("", "something", ""), None);
        // An unknown sandbox does not become the application that opened it.
        assert_eq!(who("org.example.Other", "other", "super-auto-pets"), None);
    }
}
