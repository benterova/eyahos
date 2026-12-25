//! Which processes and control groups belong to a window.
//!
//! The desktop starts every application as `app-<name>@<random>.service`, inside `app-app\x2d<name>.slice`. Browsers then move their first process into a
//! second group, `app-<name>-<pid>.scope`, and leave helpers behind in the first one. Groups that are connected through
//! parent and child processes therefore count as one application.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

pub const ROOT: &str = "/sys/fs/cgroup";

pub struct Group {
    pub paths: Vec<PathBuf>,
    pub pids: Vec<u32>,
    names: Vec<String>,
}

#[cfg(test)]
impl Group {
    pub fn for_test(path: &str, pid: u32) -> Self {
        Group { paths: vec![path.into()], pids: vec![pid], names: vec![] }
    }
}

pub fn app_slice(uid: u32) -> PathBuf {
    format!("{ROOT}/user.slice/user-{uid}.slice/user@{uid}.service/app.slice").into()
}

/// Where the launcher, the application library and the overview run once they were used.
pub fn session_slice(uid: u32) -> PathBuf {
    app_slice(uid).with_file_name("session.slice")
}

pub fn children(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect()
}

fn read(p: impl AsRef<Path>) -> String {
    std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

/// Only letters and digits in lower case, so that "brave-browser", "brave_browser" and "Brave Browser" are the same.
fn plain(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn unit_name(unit: &str) -> String {
    let s = unit.strip_prefix("app-").unwrap_or(unit).replace("\\x2d", "-");
    let s = s.strip_suffix(".service").or(s.strip_suffix(".scope")).unwrap_or(&s);
    let s = s.split('@').next().unwrap_or("");
    match s.rsplit_once('-') {
        Some((a, n)) if n.bytes().all(|b| b.is_ascii_digit()) => a.to_string(),
        _ => s.to_string(),
    }
}

/// The slices that systemd puts between app.slice and the instances of one application.
pub fn slices(uid: u32) -> Vec<PathBuf> {
    children(&app_slice(uid)).into_iter().filter(|p| unit(p).starts_with("app-") && unit(p).ends_with(".slice")).collect()
}

fn unit(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Units of other kinds, such as `run-u12.service` from systemd-run, can hold an application too. The parts of the desktop
/// are left out here.
fn is_app(unit: &str) -> bool {
    !unit.starts_with("cosmic-") && !unit.ends_with(".slice") && !unit.contains("@autostart")
}

/// Every group with an application in it, or with a helper service that never gets a window and so is never changed.
pub fn leaves(uid: u32) -> Vec<PathBuf> {
    let mut all = children(&app_slice(uid));
    all.extend(slices(uid).iter().flat_map(|s| children(s)));
    all.retain(|p| is_app(&unit(p)));
    all
}

/// The group itself and, if there is one, the slice around it: a share only counts against groups on the same level.
pub fn with_slice(leaf: &Path) -> Vec<PathBuf> {
    let mut v = vec![leaf.to_path_buf()];
    v.extend(leaf.parent().filter(|p| unit(p).starts_with("app-")).map(Path::to_path_buf));
    v
}

pub fn scan(uid: u32) -> Vec<Group> {
    let mut owner: HashMap<u32, usize> = HashMap::new();
    let mut groups: Vec<Group> = vec![];
    let (mut handlers, mut moved) = (vec![], vec![]);
    for d in leaves(uid) {
        let pids: Vec<u32> = read(d.join("cgroup.procs")).lines().filter_map(|l| l.parse().ok()).collect();
        if pids.is_empty() {
            continue;
        }
        let mut names = vec![plain(&unit_name(&unit(&d)))];
        for p in &pids {
            owner.insert(*p, groups.len());
            let exe = std::fs::read_link(format!("/proc/{p}/exe")).unwrap_or_default();
            let program = exe.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
            if program.ends_with("crashpad_handler") {
                handlers.push((*p, groups.len(), dir));
            } else if unit(&d).ends_with(&format!("-{p}.scope")) {
                moved.push((*p, groups.len(), dir));
            }
            names.push(plain(&program));
            let cmd = read(format!("/proc/{p}/cmdline"));
            let mut args = cmd.split('\0');
            // Chromium separates its arguments with spaces.
            names.push(plain(args.next().unwrap_or("").split(' ').next().unwrap_or("").rsplit('/').next().unwrap_or("")));
            // Scripts: the name of the script says more than the name of the interpreter.
            if let Some(a) = args.next().filter(|a| a.starts_with('/')) {
                names.push(plain(a.rsplit('/').next().unwrap_or("")))
            }
        }
        names.sort();
        names.dedup();
        groups.push(Group { paths: with_slice(&d), pids, names });
    }
    // Join groups whose processes are related.
    let mut root: Vec<usize> = (0..groups.len()).collect();
    fn top(r: &[usize], mut i: usize) -> usize {
        while r[i] != i {
            i = r[i]
        }
        i
    }
    for (p, g) in &owner {
        let stat = read(format!("/proc/{p}/stat"));
        let parent = stat.rsplit(") ").next().and_then(|s| s.split(' ').nth(1)?.parse::<u32>().ok());
        if let Some(o) = parent.and_then(|q| owner.get(&q)) {
            let (a, b) = (top(&root, *g), top(&root, *o));
            root[a.max(b)] = a.min(b);
        }
    }
    // Chromium and Electron move their first process to a group named after its number. When it was started without a shell
    // around it, only its crash handler stays behind, started right after it from the same folder.
    for (p, g, dir) in &handlers {
        if let Some((_, m, _)) = moved.iter().filter(|(q, _, d)| q < p && d == dir).max_by_key(|(q, ..)| *q) {
            let (a, b) = (top(&root, *g), top(&root, *m));
            root[a.max(b)] = a.min(b);
        }
    }
    // The first group of a set has the lowest number, so going backwards never moves a group that is still needed.
    for i in (1..groups.len()).rev() {
        let t = top(&root, i);
        if t != i {
            let g = std::mem::replace(&mut groups[i], Group { paths: vec![], pids: vec![], names: vec![] });
            groups[t].paths.extend(g.paths);
            groups[t].pids.extend(g.pids);
            groups[t].names.extend(g.names);
        }
    }
    groups.retain(|g| !g.paths.is_empty());
    groups
}

/// The application of a window: an equal name wins, then the longest name that contains the other. Two copies of one
/// program look the same from here, so both are returned.
pub fn find(groups: &[Group], app_id: &str) -> Vec<usize> {
    let id = plain(app_id);
    if id.is_empty() {
        return vec![];
    }
    let score = |n: &String| {
        if *n == id {
            1000
        } else if n.len() >= 4 && (id.contains(n.as_str()) || n.contains(&id)) {
            n.len().min(id.len())
        } else {
            0
        }
    };
    let scores: Vec<usize> = groups.iter().map(|g| g.names.iter().map(score).max().unwrap_or(0)).collect();
    let best = scores.iter().copied().max().unwrap_or(0);
    (0..groups.len()).filter(|i| best > 0 && scores[*i] == best).collect()
}

/// The application that a sound stream belongs to. Nothing means: unknown, so better slow down nobody.
pub fn find_stream(groups: &[Group], s: &crate::audio::Stream) -> Vec<usize> {
    let bin = plain(&s.binary);
    for p in s.pids.iter().filter(|p| **p > 1) {
        // The number can come from inside a sandbox and then name a stranger here, so the program has to fit as well.
        if let Some(i) = groups.iter().position(|g| g.pids.contains(p) && (bin.is_empty() || g.names.contains(&bin))) {
            return vec![i];
        }
    }
    if !s.app_id.is_empty() {
        return find(groups, &s.app_id);
    }
    if ["electron", "chrome", "chromium", "brave"].contains(&bin.as_str()) { vec![] } else { find(groups, &s.binary) }
}

pub fn compositor(uid: u32) -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    std::fs::read_dir("/proc")
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .find(|p| read(format!("/proc/{p}/comm")).trim() == "cosmic-comp" && std::fs::metadata(format!("/proc/{p}")).is_ok_and(|m| m.uid() == uid))
}

/// The login session with the compositor, the panel and the shade.
pub fn shell_group(uid: u32) -> Option<PathBuf> {
    let cg = read(format!("/proc/{}/cgroup", compositor(uid)?));
    Some(Path::new(ROOT).join(cg.lines().find_map(|l| l.strip_prefix("0::/"))?.trim()))
}

/// Parts of the desktop that run next to the applications: home screen, keyboard, and in session.slice the launcher, the
/// overview, the sound system and the message bus. That slice counts as one: systemd does not divide the processor inside it.
pub fn shell_helpers(uid: u32) -> Vec<PathBuf> {
    children(&app_slice(uid)).into_iter().filter(|p| unit(p).starts_with("cosmic-")).chain([session_slice(uid)]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn g(names: &[&str]) -> Group {
        Group { paths: vec![], pids: vec![], names: names.iter().map(|n| plain(n)).collect() }
    }
    #[test]
    fn units() {
        assert_eq!(unit_name("app-brave_browser@Ab12.service"), "brave_browser");
        assert_eq!(unit_name("app-org.chromium.Chromium-13198.scope"), "org.chromium.Chromium");
        assert_eq!(unit_name("app-flatpak-com.github.x.teams_for_linux-2577453980.scope"), "flatpak-com.github.x.teams_for_linux");
        assert_eq!(unit_name("app-geoclue\\x2ddemo@x.service"), "geoclue-demo");
    }
    #[test]
    fn sound() {
        let mut l = [g(&["org.chromium.Chromium", "brave"]), g(&["flatpak-com.github.IsmaelMartinez.teams_for_linux", "bwrap", "teams-for-linux"])];
        l[0].pids = vec![50, 51];
        let s = |pid, binary: &str, app_id: &str| crate::audio::Stream { pids: vec![9, pid], binary: binary.into(), app_id: app_id.into(), capture: false };
        assert_eq!(find_stream(&l, &s(51, "brave", "")), [0]);
        assert_eq!(find_stream(&l, &s(51, "teams-for-linux", "")), [1]);
        assert_eq!(find_stream(&l, &s(51, "electron", "com.github.IsmaelMartinez.teams_for_linux")), [1]);
        assert!(find_stream(&l, &s(3, "electron", "")).is_empty());
        assert!(is_app("run-p12-i13.service") && !is_app("cosmic-osk.scope"));
    }
    #[test]
    fn windows() {
        let l = [g(&["org.chromium.Chromium", "brave"]), g(&["com.system76.CosmicTerm", "cosmic-term"]), g(&["vesktop"]), g(&["com.system76.CosmicFiles"])];
        assert_eq!(find(&l, "brave-browser"), [0]);
        assert_eq!(find(&l, "com.system76.CosmicTerm"), [1]);
        assert_eq!(find(&l, "vesktop"), [2]);
        assert!(find(&l, "com.system76.CosmicSettings").is_empty());
        assert!(find(&l, "").is_empty());
    }
}
