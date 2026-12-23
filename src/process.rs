// SPDX-License-Identifier: GPL-3.0-only

//! Names of the application behind a process id.
//!
//! Browsers and Electron record from a child process, and the compositor does not tell which process owns a window.
//! So the names of the process and of its parents are collected, to be compared with the application ids of windows.

use std::fs;
use std::path::Path;

/// Services of the session. The search ends there.
const SESSION: &[&str] = &["systemd", "init", "cosmic-session", "cosmic-comp", "login"];
/// Programs that run other programs.
const RUNTIMES: &[&str] = &[
    "electron", "python", "node", "java", "gjs", "sh", "bash", "dash", "zsh", "fish", "env",
];
const MAX_DEPTH: usize = 16;

/// Whether the name says nothing about the application. Versions do not matter: `python3.13`, `electron39`.
fn is_runtime(name: &str) -> bool {
    let name = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    RUNTIMES.contains(&name)
}

/// Names of the process and its parents, nearest first, but runtimes such as Electron last. `proc` is `/proc`, except in tests.
pub fn names(proc: &Path, pid: u32) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut add = |name: String| {
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    };
    let mut pid = pid;
    for _ in 0..MAX_DEPTH {
        if pid <= 1 {
            break;
        }
        let dir = proc.join(pid.to_string());
        let Some(program) = program(&dir) else { break };
        if SESSION.contains(&program.as_str()) {
            break;
        }
        add(program);
        if let Some(app) = fs::read_to_string(dir.join("cgroup"))
            .ok()
            .and_then(|cgroup| app_of_cgroup(&cgroup))
        {
            add(app);
        }
        let Some(parent) = fs::read_to_string(dir.join("stat"))
            .ok()
            .and_then(|stat| parent_of_stat(&stat))
        else {
            break;
        };
        pid = parent;
    }
    names.sort_by_key(|name| is_runtime(name));
    names
}

fn program(dir: &Path) -> Option<String> {
    // The link cannot be read for processes that dropped their privileges, such as a browser's sandbox helper.
    if let Ok(path) = fs::read_link(dir.join("exe")) {
        let name = path.file_name()?.to_string_lossy();
        // Added when the program was updated while it runs.
        return Some(name.trim_end_matches(" (deleted)").to_owned());
    }
    let name = fs::read_to_string(dir.join("comm")).ok()?;
    Some(name.trim_end().to_owned())
}

/// The fourth field. The second one is the program name in brackets, which may itself contain spaces and brackets.
fn parent_of_stat(stat: &str) -> Option<u32> {
    let (_, rest) = stat.rsplit_once(") ")?;
    rest.split(' ').nth(1)?.parse().ok()
}

/// The application id in the name of a systemd unit, such as `app-brave_browser@x1Y2.service` from COSMIC's launcher or
/// `app-flatpak-org.example.App-123.scope`.
fn app_of_cgroup(cgroup: &str) -> Option<String> {
    let unit = cgroup.trim_end().rsplit('/').next()?;
    let unit = unit
        .strip_suffix(".service")
        .or_else(|| unit.strip_suffix(".scope"))?
        .strip_prefix("app-")?;
    let app = match unit.split_once('@') {
        Some((app, _)) => app,
        None => unit
            .rsplit_once('-')
            .filter(|(_, end)| end.bytes().all(|byte| byte.is_ascii_digit()))
            .map_or(unit, |(app, _)| app),
    };
    let app = ["flatpak-", "gnome-", "cosmic-"]
        .iter()
        .find_map(|launcher| app.strip_prefix(launcher).filter(|app| app.contains('.')))
        .unwrap_or(app);
    Some(app.replace("\\x2d", "-"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn parent_with_a_strange_program_name() {
        assert_eq!(parent_of_stat("12 (a) b) S 34 12 12 0"), Some(34));
        assert_eq!(parent_of_stat("12 (brave) S 1 12"), Some(1));
        assert_eq!(parent_of_stat("nonsense"), None);
    }

    #[test]
    fn application_of_a_unit() {
        let app = |unit: &str| app_of_cgroup(&format!("0::/user.slice/app.slice/{unit}\n"));
        assert_eq!(
            app("app-brave_browser@aB3.service").as_deref(),
            Some("brave_browser")
        );
        assert_eq!(
            app("app-flatpak-com.discordapp.Discord-812.scope").as_deref(),
            Some("com.discordapp.Discord")
        );
        assert_eq!(
            app("app-brave\\x2dbrowser@aB3.service").as_deref(),
            Some("brave-browser")
        );
        assert_eq!(app("cosmic-session.service"), None);
        assert_eq!(app("session-2.scope"), None);
    }

    #[test]
    fn names_go_up_to_the_session() {
        let proc = std::env::temp_dir().join(format!("tablet-call-proc-{}", std::process::id()));
        let process = |pid: u32, parent: u32, exe: &str, unit: &str| {
            let dir = proc.join(pid.to_string());
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("stat"), format!("{pid} (x) S {parent} 1 1")).unwrap();
            fs::write(dir.join("cgroup"), format!("0::/{unit}\n")).unwrap();
            symlink(exe, dir.join("exe")).unwrap();
        };
        process(10, 1, "/usr/bin/cosmic-session", "session-1.scope");
        process(20, 10, "/opt/Discord/Discord", "app-discord@x.service");
        process(
            30,
            20,
            "/opt/Discord/Discord (deleted)",
            "app-discord@x.service",
        );
        process(40, 30, "/opt/Discord/helper", "app-discord@x.service");
        assert_eq!(names(&proc, 40), ["helper", "discord", "Discord"]);
        assert!(names(&proc, 99).is_empty());

        // An application that uses the Electron of the distribution.
        process(
            50,
            10,
            "/usr/lib/electron39/electron39",
            "app-vesktop@x.service",
        );
        process(
            60,
            50,
            "/usr/lib/electron39/electron39",
            "app-vesktop@x.service",
        );
        assert_eq!(names(&proc, 60), ["vesktop", "electron39"]);
        fs::remove_dir_all(&proc).unwrap();
    }
}
