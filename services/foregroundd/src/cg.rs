//! Writing to control groups. Errors are ignored: a group can vanish between finding it and writing to it.
use crate::{apps, config::Config};
use std::path::{Path, PathBuf};

pub fn write(dir: &Path, file: &str, value: impl ToString) {
    let f = dir.join(file);
    let v = value.to_string();
    if std::fs::read_to_string(&f).is_ok_and(|old| old.trim() == v) {
        return;
    }
    let _ = std::fs::write(f, v);
}

const GPU: &str = "/sys/class/devfreq/5900000.gpu";

/// Lowest clock of the graphics processor. Nothing asks for the slowest clock there is, which is the kernel's default.
pub fn gpu_floor(mhz: Option<u64>) {
    let slowest = || std::fs::read_to_string(format!("{GPU}/available_frequencies")).ok()?.split_whitespace().filter_map(|f| f.parse::<u64>().ok()).min();
    if let Some(hz) = mhz.map(|m| m * 1_000_000).or_else(slowest) {
        write(Path::new(GPU), "min_freq", hz)
    }
}

/// Highest clock of the graphics processor. The kernel has no cooling for it below its emergency stop.
pub fn gpu_ceiling(mhz: Option<u64>) {
    let fastest = || std::fs::read_to_string(format!("{GPU}/available_frequencies")).ok()?.split_whitespace().filter_map(|f| f.parse::<u64>().ok()).max();
    if let Some(hz) = mhz.map(|m| m * 1_000_000).or_else(fastest) {
        write(Path::new(GPU), "max_freq", hz)
    }
}

/// The clock of the graphics processor at this moment, in MHz.
pub fn gpu_clock() -> Option<f64> {
    Some(std::fs::read_to_string(format!("{GPU}/cur_freq")).ok()?.trim().parse::<f64>().ok()? / 1e6)
}

/// How the kernel chooses the depth of sleep of an idle core. Its default "menu" often sleeps so deep between two pictures
/// that the next one is late: waking up takes about 2 ms.
pub fn idle_governor(name: &str) {
    const D: &str = "/sys/devices/system/cpu/cpuidle";
    if std::fs::read_to_string(format!("{D}/available_governors")).is_ok_and(|a| a.split_whitespace().any(|g| g == name)) {
        write(Path::new(D), "current_governor", name)
    }
}

/// The groups above the applications. A clamp or a memory protection only counts up to the value of every group above.
fn parents(uid: u32) -> Vec<PathBuf> {
    let app = apps::app_slice(uid);
    app.ancestors().take_while(|p| *p != Path::new(apps::ROOT)).map(Path::to_path_buf).collect()
}

pub fn prepare(c: &Config) {
    for p in parents(c.uid) {
        write(&p, "cpu.uclamp.min", "max");
        write(&p, "memory.low", (c.shell_memory_low + c.top_memory_low) << 20);
    }
}

/// The CPU controller has to be on for the applications. The unit files installed with this program make systemd turn it
/// on, but only when the next application starts.
pub fn enable_cpu(uid: u32) {
    let app = apps::app_slice(uid);
    for p in [app].into_iter().chain(apps::slices(uid)) {
        if std::fs::read_to_string(p.join("cgroup.subtree_control")).is_ok_and(|s| !s.split_whitespace().any(|c| c == "cpu")) {
            let _ = std::fs::write(p.join("cgroup.subtree_control"), "+cpu");
        }
    }
}

/// Tells systemd-oomd to leave the application in front alone as long as there is another choice.
pub fn oom_hint(dir: &Path, avoid: bool) {
    let Ok(p) = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes()) else { return };
    let n = c"user.oomd_avoid";
    unsafe {
        if avoid {
            libc::setxattr(p.as_ptr(), n.as_ptr(), c"1".as_ptr().cast(), 1, 0);
        } else {
            libc::removexattr(p.as_ptr(), n.as_ptr());
        }
    }
}

/// Only for the thread that calls it.
pub fn lowest_priority() {
    // SAFETY: both calls take and return plain numbers.
    unsafe { libc::setpriority(libc::PRIO_PROCESS, libc::syscall(libc::SYS_gettid) as u32, 19) };
}

/// Asks the kernel to move unused memory of a hidden application to compressed swap. Runs in its own thread at low priority.
/// With `graphics`, its pictures and textures first become memory that can be swapped, see `memory::release_graphics`.
pub fn reclaim(dir: &Path, percent: u64, graphics: bool) {
    let dir = dir.to_path_buf();
    std::thread::spawn(move || {
        lowest_priority();
        if graphics {
            // Not all of it: a buffer that the desktop still shows, for example in the overview, is among the newest.
            crate::memory::release_graphics(crate::memory::graphics_of(&dir) / 4 * 3)
        }
        let Ok(cur) = std::fs::read_to_string(dir.join("memory.current")).unwrap_or_default().trim().parse::<u64>() else { return };
        // Small steps, so that it can stop early when the application comes back to the front.
        let mut left = cur * percent / 100;
        while left > 0 && std::fs::read_to_string(dir.join("cpu.uclamp.max")).is_ok_and(|m| m.trim() != "max") {
            let step = left.min(16 << 20);
            // Program code stays: reading it again from storage takes longer than unpacking memory. Older kernels do not know
            // the second word and get the plain request.
            let f = dir.join("memory.reclaim");
            match std::fs::write(&f, format!("{step} swappiness=max")) {
                Err(e) if e.raw_os_error() == Some(libc::EINVAL) && std::fs::write(&f, step.to_string()).is_ok() => {}
                Err(_) => break,
                Ok(()) => {}
            }
            left -= step;
        }
    });
}

/// Back to the kernel's defaults everywhere. Also runs after a crash, from the service file.
pub fn reset(uid: u32) {
    gpu_floor(None);
    gpu_ceiling(None);
    idle_governor("menu");
    crate::screen::restore(uid);
    crate::memory::reset();
    crate::call::reset();
    let app = apps::app_slice(uid);
    let sessions = app.ancestors().nth(2).map(apps::children).unwrap_or_default();
    let leaves = apps::children(&app).into_iter().chain(apps::leaves(uid)).chain([apps::session_slice(uid)]).chain(sessions.into_iter().filter(|p| p.extension().is_some_and(|e| e == "scope")));
    for p in parents(uid) {
        write(&p, "cpu.uclamp.min", "0.00");
        write(&p, "memory.low", 0);
    }
    for p in leaves {
        write(&p, "cgroup.freeze", 0);
        write(&p, "cpu.uclamp.min", "0.00");
        write(&p, "cpu.uclamp.max", "max");
        write(&p, "memory.low", 0);
        write(&p, "cpu.weight", 100);
        oom_hint(&p, false);
    }
}
