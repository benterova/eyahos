//! eyahos-splash: the picture between the first moment of Linux and the lock screen, and at shutdown.
//!
//!   eyahos-splash boot [--panic <module>] [--turn 0|90|180|270] [--limit <seconds>]
//!       returns as soon as the console is held (some milliseconds) and prints the number of the process that stays
//!   eyahos-splash stop [--turn ...] [--limit <seconds>]
//!   eyahos-splash text [<pid>] [<reason>]     ends the picture and shows the text again
//!
//! A small parent process watches the one that draws. Whatever happens to the drawing process, the parent brings the text
//! back. Words on the kernel command line: eyahos=text (no picture), eyahos.turn=, eyahos.limit=.
#![cfg_attr(not(test), no_main)]
#![cfg_attr(test, allow(dead_code, unused_imports))]
use eyahos::raster::Rect;
use eyahos::scene::{Scene, Story, Turn};
use eyahos::sys::{self, Dir, Frame, Vt};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::raw::{c_char, c_int};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The desktop's console. It is prepared in advance, so that the change to it does not show an empty text screen.
const DESKTOP: u16 = 7;
/// The picture's own console while systemd starts and stops things. logind starts login prompts only on 1 to 6.
const STAGE: u16 = 8;
const TICK: Duration = Duration::from_millis(10);
/// A picture every fourth tick: 25 per second.
const TICKS: u32 = 4;
const MODULE: &str = "eyahos_panic";

static ASKED: AtomicBool = AtomicBool::new(false);
extern "C" fn asked(_: c_int) {
    ASKED.store(true, Ordering::Relaxed);
}

struct Ctx {
    dev: Dir,
    sys: Dir,
    proc: Dir,
    story: Story,
    turn: Turn,
    limit: f32,
}

impl Ctx {
    fn log(&self, text: &str) {
        let _ = self.dev.write("kmsg", format!("<6>eyahos-splash: {text}\n").as_bytes());
    }

    /// Text on the screen again, with the reason and the kernel's last messages.
    fn text(&self, reason: &str) {
        self.log(&format!("text: {reason}"));
        sys::console_level(7);
        let tail = sys::log_tail(&self.dev, 34);
        // The login prompt is on the first console. A console that the desktop has taken stays in front, so that the desktop
        // can still appear on it later.
        if let Some(v) = Vt::open(&self.dev, 1).filter(|v| !v.is_taken()) {
            v.set_text(true);
        }
        self.leave_stage(1);
        if Vt::front(&self.dev) == Some(DESKTOP) && self.systemd_runs() && !self.front_is_taken() {
            if let Some(d) = Vt::open(&self.dev, DESKTOP) {
                d.change_to(&self.dev, 1);
            }
        }
        let front = Vt::front(&self.dev).unwrap_or(1);
        for n in [DESKTOP, front] {
            if let Some(v) = Vt::open(&self.dev, n).filter(|v| n == front || !v.is_taken()) {
                v.set_text(true);
            }
        }
        let say = format!("\x1b[0m\x1b[?25h\r\n{tail}\r\n\x1b[1meyahOS: {reason}\x1b[0m\r\n\r\n");
        let _ = self.dev.write(&format!("tty{front}"), say.as_bytes());
        self.status_messages();
    }

    /// Asks systemd to print what it starts and stops from now on.
    fn status_messages(&self) -> bool {
        self.systemd_runs() && sys::send(1, 34 + 20)
    }

    fn systemd_runs(&self) -> bool {
        self.proc.read("1/comm").is_ok_and(|c| c.trim() == "systemd")
    }

    /// Moves the picture to a console of its own: login prompts put theirs back to text whenever they start. In the
    /// background that does no harm. True when nothing is left to do.
    fn enter_stage(&self) -> bool {
        let Some(front) = Vt::front(&self.dev) else { return false };
        if !self.proc.read("1/comm").is_ok_and(|c| c.starts_with("systemd")) || self.front_is_taken() {
            return false;
        }
        if front == STAGE || (self.story == Story::Start && front != 1) {
            return true;
        }
        let (Some(v), Some(stage)) = (Vt::open(&self.dev, front), Vt::open(&self.dev, STAGE)) else { return true };
        stage.set_text(false);
        // Whatever is written to /dev/console lands here. With every colour equal to the background it stays invisible
        // even if somebody turns this console to text; the messages are in the journal, and `text` uses another console.
        let plain: String = (0..16).map(|n| format!("\x1b]P{n:X}090C0D")).collect();
        let _ = self.dev.write(&format!("tty{STAGE}"), format!("{plain}\x1b[2J\x1b[?25l").as_bytes());
        let done = v.change_to(&self.dev, STAGE);
        stage.charge(true);
        done
    }

    /// Gives the picture's own console back, going to `next` if it is still in front.
    fn leave_stage(&self, next: u16) {
        let front = Vt::front(&self.dev);
        let Some(first) = Vt::open(&self.dev, 1) else { return };
        if let (Some(stage), true) = (Vt::open(&self.dev, STAGE), front == Some(STAGE)) {
            stage.change_to(&self.dev, next);
        }
        if let (Some(stage), true) = (Vt::open(&self.dev, STAGE), front.is_some()) {
            stage.set_text(true);
            stage.charge(false);
        }
        first.free(STAGE);
    }

    /// Turns the consoles that show text to graphics. True if the one in front was among them.
    /// The one in front is held even when the desktop has taken it: a login program that starts late on /dev/console puts
    /// it back to text, and the text would show until the desktop's first picture.
    fn hold_consoles(&self) -> bool {
        let front = Vt::front(&self.dev);
        let mut front_changed = false;
        for n in [front, Some(DESKTOP)].into_iter().flatten() {
            if let Some(v) = Vt::open(&self.dev, n) {
                if v.is_text() && (Some(n) == front || !v.is_taken()) {
                    v.set_text(false);
                    front_changed |= Some(n) == front;
                }
            }
        }
        front_changed
    }

    fn front_is_taken(&self) -> bool {
        Vt::front(&self.dev).filter(|n| *n != STAGE).and_then(|n| Vt::open(&self.dev, n)).is_some_and(|v| v.is_taken())
    }
}

/// Draws until the desktop is there or text is needed. `ready` is told when the console no longer shows text.
fn draw(x: &Ctx, mut beat: std::fs::File, mut ready: Option<std::io::PipeWriter>) -> i32 {
    let mut frame: Option<Frame> = None;
    let mut scene: Option<Scene> = None;
    let mut begin = None;
    let (mut keys, mut held) = (Vec::new(), 0);
    let mut ours: Option<Vec<u32>> = None;
    let mut taken_at = None;
    let mut unsupported = 0;
    let mut dark = false;
    let mut moved = false;
    let started = sys::uptime();

    for n in 0u32.. {
        if ASKED.load(Ordering::Relaxed) {
            x.text("the picture was ended to show text");
            return 0;
        }
        let now = sys::uptime();
        if n % 50 == 0 {
            let _ = beat.write_all(b".");
        }

        // The display driver: simpledrm first, then the real one takes its place.
        if frame.as_ref().is_some_and(|f| !f.is_alive()) {
            x.log("display driver gone, waiting for the next one");
            frame = None;
            ours = None;
        }
        let mut all = false;
        if frame.is_none() {
            match Frame::open(&x.dev) {
                Ok(f) => {
                    x.log(&format!("drawing on {} ({} x {})", f.name, f.w, f.h));
                    let turn = x.turn.on_driver(&f.name);
                    if scene.as_ref().is_none_or(|s| (s.canvas.w, s.canvas.h, s.turn) != (f.w, f.h, turn)) {
                        scene = Some(Scene::new(f.w, f.h, turn));
                    }
                    frame = Some(f);
                    all = true;
                    dark = true;
                    unsupported = 0;
                }
                Err(e) if e.contains("not supported") => {
                    unsupported += 1;
                    if unsupported > 20 {
                        x.text(&e);
                        return 0;
                    }
                }
                Err(_) => {}
            }
        }
        if frame.is_some() {
            all |= x.hold_consoles();
            if !moved && n % 10 == 0 {
                moved = x.enter_stage();
            }
            if let (Some(STAGE), Some(v)) = (Vt::front(&x.dev), Vt::open(&x.dev, STAGE)) {
                v.allow();
            }
        }
        if let Some(mut r) = ready.take() {
            let _ = r.write_all(b".");
        }

        // The picture.
        if let (Some(f), Some(s)) = (&frame, &mut scene) {
            if all || n % TICKS == 0 {
                // At shutdown the desktop may still cover the picture; the story waits until it is gone, but not for ever: a
                // desktop that was killed leaves its console marked as taken.
                if x.story == Story::Stop && now - started < 2.0 && x.front_is_taken() {
                    begin = None;
                }
                let t = now - *begin.get_or_insert(now);
                let mut dirty = s.draw(x.story, t);
                if all {
                    dirty = vec![s.canvas.all()];
                }
                let shown = |r: &Rect| f.show(&s.canvas.px, *r);
                if !dirty.iter().all(shown) {
                    frame = None;
                } else if std::mem::take(&mut dark) {
                    f.light();
                    ours = sys::display_state(&x.sys);
                }
            }
        }

        // Trouble, or the wish to see the text.
        if n % 10 == 5 {
            held = if sys::volume_key(&x.dev, &mut keys, n % 100 == 5) { held + 1 } else { 0 };
            if held >= 3 {
                x.text("volume key held, showing the messages");
                return 0;
            }
        }
        if now > x.limit {
            let what = if x.story == Story::Start { "the desktop did not appear in time" } else { "switching off takes unusually long" };
            x.text(&format!("{what} ({:.0} s)", x.limit));
            return 0;
        }

        // The desktop: first it takes charge of its console, then its first picture replaces ours.
        if x.story == Story::Start && n % 10 == 0 {
            let pictures = sys::display_state(&x.sys);
            if !x.front_is_taken() {
                taken_at = None;
                ours = pictures;
            } else {
                let since = now - *taken_at.get_or_insert_with(|| {
                    x.log("the desktop has taken its console");
                    now
                });
                let there = match (&pictures, &ours) {
                    (Some(p), Some(o)) => !p.is_empty() && p.iter().any(|n| !o.contains(n)),
                    _ => since > 6.0,
                };
                if there {
                    x.log("the desktop shows its first picture, done");
                    // Give the console of the start back to text, for whoever changes to it later.
                    if let (Some(v), false) = (Vt::open(&x.dev, 1), Vt::front(&x.dev) == Some(1)) {
                        v.set_text(true);
                    }
                    x.leave_stage(DESKTOP);
                    sys::unload_module(MODULE);
                    return 0;
                }
            }
        }
        std::thread::sleep(TICK);
    }
    0
}

/// Watches the drawing process. It must report at least every five seconds.
fn watch(x: &Ctx, child: i32, mut beat: std::fs::File) {
    let mut asked_at = None;
    let bad = loop {
        if ASKED.load(Ordering::Relaxed) && asked_at.is_none() {
            asked_at = Some(sys::uptime());
            sys::send(child, sys::SIGTERM);
        }
        if asked_at.is_some_and(|t| sys::uptime() - t > 1.0) {
            break "the picture did not end when asked";
        }
        match sys::wait_readable(beat.as_raw_fd(), if asked_at.is_some() { 200 } else { 5000 }) {
            None => continue,
            Some(false) if asked_at.is_some() => continue,
            Some(false) => break "the picture stood still",
            Some(true) => {
                if beat.read(&mut [0; 64]).unwrap_or(0) == 0 {
                    // The pipe is closed: the process is ending.
                    let code = (0..100).find_map(|_| {
                        std::thread::sleep(TICK);
                        sys::ended(child)
                    });
                    if code == Some(0) {
                        return;
                    }
                    break "the program that draws the picture failed";
                }
            }
        }
    };
    sys::send(child, sys::SIGKILL);
    x.text(bad);
}

/// A word of the kernel command line that asks for text or stands for a start in which text is needed.
fn wants_text(cmdline: &str) -> Option<&str> {
    cmdline.split_ascii_whitespace().find(|w| {
        matches!(*w, "eyahos=text" | "tabhold" | "single" | "emergency" | "rescue" | "1" | "s" | "S" | "-b")
            || w.starts_with("systemd.unit=")
            || w.starts_with("init=")
    })
}

fn value<'a>(cmdline: &'a str, key: &str) -> Option<&'a str> {
    cmdline.split_ascii_whitespace().filter_map(|w| w.strip_prefix(key)).next_back()
}

fn run(args: &[String]) -> i32 {
    let open = || Some((Dir::open("/dev").ok()?, Dir::open("/sys").ok()?, Dir::open("/proc").ok()?));
    let Some((dev, sysfs, proc)) = open() else { return 2 };
    let cmdline = proc.read("cmdline").unwrap_or_default();
    let opt = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str);
    let mode = args.get(1).map_or("", String::as_str);
    let turn = value(&cmdline, "eyahos.turn=").or(opt("--turn")).and_then(|d| Turn::from_degrees(d.parse().ok()?));
    let limit = value(&cmdline, "eyahos.limit=").filter(|_| mode == "boot").or(opt("--limit")).and_then(|d| d.parse::<f32>().ok());
    let mut x = Ctx { dev, sys: sysfs, proc, story: Story::Start, turn: turn.unwrap_or(Turn::Right), limit: limit.unwrap_or(45.0) };

    match mode {
        "text" => {
            if let Some(pid) = args.get(2).and_then(|p| p.parse::<i32>().ok()).filter(|p| *p > 1) {
                sys::send(pid, sys::SIGTERM);
                if !(0..150).any(|_| {
                    std::thread::sleep(TICK);
                    // The caller may not have collected it yet, so an ended process can still answer to signal 0.
                    x.proc.read(&format!("{pid}/stat")).map_or(true, |s| s.contains(") Z "))
                }) {
                    sys::send(-pid, sys::SIGKILL);
                }
            }
            x.text(args.get(3).map_or("showing the messages", String::as_str));
            return 0;
        }
        "boot" => {
            if let Some(w) = wants_text(&cmdline) {
                x.log(&format!("no picture, because of \"{w}\" on the command line"));
                sys::console_level(7);
                let front = Vt::front(&x.dev).unwrap_or(1);
                let _ = x.dev.write(&format!("tty{front}"), format!("\x1b[?25h{}", sys::log_tail(&x.dev, 200)).as_bytes());
                if !matches!(sys::split(), Ok(None)) {
                    return 0;
                }
                sys::detach(&x.dev);
                // Once systemd runs, let it print its messages too.
                for _ in 0..600 {
                    std::thread::sleep(Duration::from_millis(100));
                    if x.status_messages() {
                        std::thread::sleep(Duration::from_millis(400));
                        x.status_messages();
                        break;
                    }
                }
                return 0;
            }
            // Without this helper a panic would stay hidden behind the picture, so there is no picture without it.
            if let Err(e) = sys::load_module(opt("--panic").unwrap_or("/lib/eyahos/eyahos_panic.ko")) {
                x.text(&format!("no picture: {e}"));
                return 3;
            }
        }
        "stop" => {
            x.story = Story::Stop;
            // Helpful, but not needed: after a kernel update the module of the root system may not fit.
            let _ = sys::load_module(opt("--panic").unwrap_or("/usr/lib/eyahos/eyahos_panic.ko"));
            x.limit = sys::uptime() + limit.unwrap_or(25.0);
        }
        _ => return 2,
    }

    let mut ready = None;
    if mode == "boot" {
        let Ok((r, w)) = std::io::pipe() else { return 2 };
        match sys::split() {
            Ok(Some(stays)) => {
                drop(w);
                sys::wait_readable(r.as_raw_fd(), 300);
                println!("{stays}");
                return 0;
            }
            Ok(None) => ready = Some(w),
            Err(_) => return 2,
        }
    }
    sys::detach(&x.dev);
    sys::on_signal(sys::SIGTERM, Some(asked));
    for s in [sys::SIGHUP, sys::SIGINT, sys::SIGPIPE, sys::SIGUSR1] {
        sys::on_signal(s, None);
    }
    let Ok((r, w)) = std::io::pipe() else { return 2 };
    match sys::split() {
        Ok(Some(child)) => {
            drop(w);
            drop(ready);
            sys::stay_in_memory();
            watch(&x, child, std::fs::File::from(std::os::fd::OwnedFd::from(r)));
            0
        }
        Ok(None) => {
            drop(r);
            sys::stay_in_memory();
            sys::quit(draw(&x, std::fs::File::from(std::os::fd::OwnedFd::from(w)), ready))
        }
        Err(_) => 2,
    }
}

/// # Safety
/// Called by the C start code with the usual arguments.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn main(argc: c_int, argv: *mut *mut c_char) -> c_int {
    let args: Vec<String> =
        (0..argc as usize).map(|i| std::ffi::CStr::from_ptr(*argv.add(i)).to_string_lossy().into_owned()).collect();
    if args.get(1).is_some_and(|m| m == "stop") && !args[0].starts_with('@') {
        let mut again: Vec<&str> = vec!["@eyahos-splash"];
        again.extend(args[1..].iter().map(String::as_str));
        sys::run_from_memory(&again);
    }
    // systemd does not kill processes of root whose name begins with '@' ("root storage daemons"). It reads the name from
    // here, so it can be changed in place.
    if argc > 0 && args.get(1).is_some_and(|m| m == "boot") && **argv != 0 {
        **argv = b'@' as c_char;
    }
    run(&args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_words() {
        assert_eq!(wants_text("quiet loglevel=3 root=LABEL=DEBIAN_ROOT rw"), None);
        assert_eq!(wants_text("quiet tabhold rw"), Some("tabhold"));
        assert_eq!(wants_text("rw eyahos=text"), Some("eyahos=text"));
        assert_eq!(wants_text("systemd.unit=rescue.target"), Some("systemd.unit=rescue.target"));
        assert_eq!(wants_text("singletons swiotlb=1"), None);
        assert_eq!(value("a eyahos.turn=90 b eyahos.turn=0", "eyahos.turn="), Some("0"));
        assert_eq!(value("a", "eyahos.turn="), None);
    }
}
