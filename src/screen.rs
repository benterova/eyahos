//! Changes the refresh rate for a video, with the desktop's own tool. Off unless `video_refresh` is set.
use std::{os::unix::process::CommandExt, path::PathBuf, process::Stdio};

fn note() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("RUNTIME_DIRECTORY")?).join("screen"))
}

/// The built-in screen. Others are left alone.
fn output() -> Option<String> {
    let names = std::fs::read_dir("/sys/class/drm").ok()?.flatten().filter_map(|e| e.file_name().into_string().ok());
    names.filter_map(|n| Some(n.split_once('-')?.1.to_string())).find(|n| n.starts_with("DSI-") || n.starts_with("eDP-"))
}

fn run(uid: u32, display: &str, mode: (i32, i32), hz: f64) {
    let Some(o) = output() else { return };
    let r = std::process::Command::new("cosmic-randr")
        .args(["mode", &o, &mode.0.to_string(), &mode.1.to_string(), "--refresh", &hz.to_string()])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("XDG_RUNTIME_DIR", format!("/run/user/{uid}"))
        .env("WAYLAND_DISPLAY", display)
        .uid(uid)
        .gid(uid)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if let Ok(mut c) = r {
        std::thread::spawn(move || c.wait());
    }
}

/// The old rate is noted first, so that it comes back even after a crash.
pub fn change(uid: u32, display: &str, old: (i32, i32, f64), hz: f64) {
    if let Some(n) = note()
        && std::fs::write(n, format!("{display} {} {} {}", old.0, old.1, old.2)).is_ok()
    {
        run(uid, display, (old.0, old.1), hz)
    }
}

pub fn restore(uid: u32) {
    let Some(n) = note() else { return };
    let text = std::fs::read_to_string(&n).unwrap_or_default();
    let f: Vec<&str> = text.split(' ').collect();
    if let [display, w, h, hz] = f[..]
        && let (Ok(w), Ok(h), Ok(hz)) = (w.parse(), h.parse(), hz.parse())
    {
        run(uid, display, (w, h), hz);
        let _ = std::fs::remove_file(n);
    }
}
