//! What was learned, for each application and kind of animation. One short line each, no titles, addresses or contents:
//! `application kind processor graphics rate day`. Lines that make no sense are dropped. The first line names the kernel: its
//! governors decide how much help is needed, so everything is learned again after a new kernel.
use crate::control::{CPU, GPU, Step};
use std::path::PathBuf;

const MOST: usize = 64;
/// Older knowledge is forgotten: programs, kernels and habits change.
const DAYS: u64 = 30;

#[derive(Clone, PartialEq, Debug)]
pub struct Entry {
    pub app: String,
    pub kind: String,
    pub cpu: usize,
    pub gpu: usize,
    pub rate: u32,
    day: u64,
}

pub struct Store {
    dir: Option<PathBuf>,
    kernel: String,
    pub entries: Vec<Entry>,
}

fn today() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86400)
}

/// An application identifier without anything that could break the file.
pub fn clean(app: &str) -> String {
    let s: String = app.chars().filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c)).take(80).collect();
    if s.is_empty() { "desktop".into() } else { s }
}

fn parse(text: &str, kernel: &str, day: u64) -> Vec<Entry> {
    let line = |l: &str| {
        let f: Vec<&str> = l.split(' ').collect();
        let [app, kind, cpu, gpu, rate, d] = f[..] else { return None };
        let e = Entry { app: app.into(), kind: kind.into(), cpu: cpu.parse().ok()?, gpu: gpu.parse().ok()?, rate: rate.parse().ok()?, day: d.parse().ok()? };
        let known = ["video-low", "video-mid", "video-high", "moving-low", "moving-mid", "moving-high"].contains(&kind);
        (clean(app) == app && known && e.cpu < CPU.len() && e.gpu < GPU.len() && e.rate <= 240 && e.day <= day + 1 && e.day + DAYS >= day).then_some(e)
    };
    if text.lines().next() != Some(kernel) {
        return vec![];
    }
    text.lines().take(1000).filter_map(line).take(MOST).collect()
}

impl Store {
    pub fn load() -> Self {
        let dir = std::env::var_os("STATE_DIRECTORY").map(PathBuf::from);
        let kernel = format!("kernel {}", std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default().trim());
        let text = dir.as_ref().and_then(|d| std::fs::read(d.join("learned")).ok()).unwrap_or_default();
        let entries = parse(&String::from_utf8_lossy(&text), &kernel, today());
        Store { dir, kernel, entries }
    }
    pub fn get(&self, app: &str, kind: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.app == app && e.kind == kind)
    }
    pub fn put(&mut self, app: &str, kind: &str, s: Step, rate: u32) {
        let e = Entry { app: app.into(), kind: kind.into(), cpu: s.cpu, gpu: s.gpu, rate, day: today() };
        if self.get(app, kind) == Some(&e) {
            return;
        }
        // The newest first, so that the oldest falls off the end.
        self.entries.retain(|o| (o.app.as_str(), o.kind.as_str()) != (app, kind));
        self.entries.insert(0, e);
        self.entries.truncate(MOST);
        let lines: String = self.entries.iter().map(|e| format!("{} {} {} {} {} {}\n", e.app, e.kind, e.cpu, e.gpu, e.rate, e.day)).collect();
        self.write("learned", &format!("{}\n{lines}", self.kernel));
    }
    pub fn forget(&mut self) {
        self.entries.clear();
        self.write("learned", "");
    }
    pub fn read(&self, name: &str) -> String {
        self.dir.as_ref().and_then(|d| std::fs::read_to_string(d.join(name)).ok()).unwrap_or_default().trim().to_string()
    }
    /// Written next to the old file and then moved over it, so that a crash leaves one of the two.
    pub fn write(&self, name: &str, text: &str) {
        let Some(d) = &self.dir else { return };
        let new = d.join(format!("{name}.new"));
        if std::fs::write(&new, text).is_ok() {
            let _ = std::fs::rename(new, d.join(name));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_sense_is_loaded() {
        let t = "kernel 1\nbrave video-mid 1 2 60 100\n\nbrave video-mid 9 2 60 100\nx nonsense 0 0 60 100\nold video-mid 0 0 60 1\nfuture video-mid 0 0 60 999\na/b video-mid 0 0 60 100\n\0\u{fffd}\n";
        let e = parse(t, "kernel 1", 100);
        assert!(parse(t, "kernel 2", 100).is_empty());
        assert_eq!(e.len(), 1);
        assert_eq!((e[0].cpu, e[0].gpu), (1, 2));
        assert!(parse(&format!("k\n{}", "brave video-mid 1 2 60 100\n".repeat(500)), "k", 100).len() <= MOST);
    }
    #[test]
    fn names() {
        assert_eq!(clean("com.system76.CosmicFiles"), "com.system76.CosmicFiles");
        assert_eq!(clean("a b/../c\n"), "ab..c");
        assert_eq!(clean(""), "desktop");
    }
    #[test]
    fn bounded() {
        let mut s = Store { dir: None, kernel: "k".into(), entries: vec![] };
        for i in 0..200 {
            s.put(&format!("app{i}"), "video-mid", Step::default(), 60)
        }
        assert_eq!(s.entries.len(), MOST);
        assert!(s.get("app199", "video-mid").is_some() && s.get("app0", "video-mid").is_none());
    }
}
