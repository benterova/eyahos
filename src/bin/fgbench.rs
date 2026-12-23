//! Measuring tool for the tablet.
//!   fgbench frames [--secs N] [--work N] [--touch] [--app-id ID]   full-screen window that redraws at every frame callback
//!   fgbench hog [--secs N] [--threads N] [--mem MB] [--app-id ID]  window with threads that burn CPU
//!   fgbench launch <app id> <command...>                          time until the first window of the command, in ms
//!   fgbench guard [--secs N]                                      allows test touches while a window titled "fgstat" is in front
//!   fgbench watch [--secs N]                                      print window changes with time stamps
//! Times come from presentation feedback, so they are what the screen showed.
use std::{
    collections::HashMap,
    fs::File,
    io::Write,
    os::fd::{AsFd, FromRawFd},
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum, delegate_noop, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::*,
};
use cosmic_protocols::toplevel_info::v1::client::{zcosmic_toplevel_handle_v1 as zth, zcosmic_toplevel_info_v1 as zti};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{ext_foreign_toplevel_handle_v1 as fth, ext_foreign_toplevel_list_v1 as ftl};
use wayland_protocols::wp::presentation_time::client::{wp_presentation, wp_presentation_feedback};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

fn now_ms() -> f64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec as f64 * 1e3 + t.tv_nsec as f64 / 1e6
}

/// A fixed amount of work, so that a slow core or a low clock takes longer. 1 unit is about 1 ms on a fast core at full speed.
fn burn(units: f64) {
    let mut x = 0x9e3779b97f4a7c15u64;
    for _ in 0..(units * 550_000.0) as u64 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
    }
    std::hint::black_box(x);
}

const W: i32 = 640;
const H: i32 = 400;

#[derive(Default)]
struct App {
    frame_ready: bool,
    configured: bool,
    active: bool,
    /// How often another window took the front.
    lost: u32,
    touch_mode: bool,
    /// Time stamp of the oldest touch event that is not on screen yet, in ms as sent by the compositor.
    touch: Option<u32>,
    touching: bool,
    presents: Vec<f64>,
    refresh: f64,
    discarded: u32,
    latency: Vec<f64>,
    quiet: bool,
    /// app id, title, in front
    windows: HashMap<u32, (String, String, bool)>,
    names: HashMap<u32, u32>,
    info: Option<zti::ZcosmicToplevelInfoV1>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for App {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
delegate_noop!(App: ignore wl_compositor::WlCompositor);
delegate_noop!(App: ignore wl_surface::WlSurface);
delegate_noop!(App: ignore wl_shm::WlShm);
delegate_noop!(App: ignore wl_shm_pool::WlShmPool);
delegate_noop!(App: ignore wl_buffer::WlBuffer);
delegate_noop!(App: ignore wl_seat::WlSeat);
delegate_noop!(App: ignore wl_output::WlOutput);
delegate_noop!(App: ignore wp_presentation::WpPresentation);
delegate_noop!(App: ignore zti::ZcosmicToplevelInfoV1);

impl Dispatch<wl_callback::WlCallback, ()> for App {
    fn event(s: &mut Self, _: &wl_callback::WlCallback, _: wl_callback::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        s.frame_ready = true;
    }
}
impl Dispatch<wl_touch::WlTouch, ()> for App {
    fn event(s: &mut Self, _: &wl_touch::WlTouch, e: wl_touch::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match e {
            wl_touch::Event::Down { time, .. } => {
                s.touching = true;
                s.touch.get_or_insert(time);
            }
            wl_touch::Event::Motion { time, .. } => {
                s.touch.get_or_insert(time);
            }
            wl_touch::Event::Up { .. } | wl_touch::Event::Cancel => s.touching = false,
            _ => {}
        }
    }
}
impl Dispatch<wp_presentation_feedback::WpPresentationFeedback, Option<u32>> for App {
    fn event(s: &mut Self, _: &wp_presentation_feedback::WpPresentationFeedback, e: wp_presentation_feedback::Event, touch: &Option<u32>, _: &Connection, _: &QueueHandle<Self>) {
        match e {
            wp_presentation_feedback::Event::Presented { tv_sec_hi, tv_sec_lo, tv_nsec, refresh, .. } => {
                let t = (((tv_sec_hi as u64) << 32) + tv_sec_lo as u64) as f64 * 1e3 + tv_nsec as f64 / 1e6;
                if refresh > 0 {
                    s.refresh = refresh as f64 / 1e6;
                }
                s.presents.push(t);
                if let Some(d) = touch {
                    let l = ((t as u64 as u32).wrapping_sub(*d)) as i32 as f64;
                    if (0.0..2000.0).contains(&l) {
                        s.latency.push(l);
                    }
                }
            }
            wp_presentation_feedback::Event::Discarded => s.discarded += 1,
            _ => {}
        }
    }
}
impl Dispatch<xdg_wm_base::XdgWmBase, ()> for App {
    fn event(_: &mut Self, b: &xdg_wm_base::XdgWmBase, e: xdg_wm_base::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_wm_base::Event::Ping { serial } = e {
            b.pong(serial)
        }
    }
}
impl Dispatch<xdg_surface::XdgSurface, ()> for App {
    fn event(s: &mut Self, x: &xdg_surface::XdgSurface, e: xdg_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_surface::Event::Configure { serial } = e {
            x.ack_configure(serial);
            s.configured = true;
        }
    }
}
impl Dispatch<xdg_toplevel::XdgToplevel, ()> for App {
    fn event(s: &mut Self, _: &xdg_toplevel::XdgToplevel, e: xdg_toplevel::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match e {
            xdg_toplevel::Event::Close => std::process::exit(0),
            xdg_toplevel::Event::Configure { states, .. } => {
                let on = states.chunks_exact(4).any(|b| b == (xdg_toplevel::State::Activated as u32).to_ne_bytes());
                if s.active && !on { s.lost += 1 }
                s.active = on;
                // Test touches are only sent while this names a running test window, so that they never reach another window.
                let _ = std::fs::write("/tmp/fgbench.front", if on { std::process::id().to_string() } else { "0".into() });
            }
            _ => {}
        }
    }
}
use wayland_client::Proxy;
impl Dispatch<ftl::ExtForeignToplevelListV1, ()> for App {
    fn event(s: &mut Self, _: &ftl::ExtForeignToplevelListV1, e: ftl::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let ftl::Event::Toplevel { toplevel } = e {
            let id = toplevel.id().protocol_id();
            s.windows.insert(id, Default::default());
            if let Some(i) = &s.info {
                let h = i.get_cosmic_toplevel(&toplevel, qh, ());
                s.names.insert(h.id().protocol_id(), id);
            }
        }
    }
    event_created_child!(App, ftl::ExtForeignToplevelListV1, [ ftl::EVT_TOPLEVEL_OPCODE => (fth::ExtForeignToplevelHandleV1, ()) ]);
}
impl Dispatch<fth::ExtForeignToplevelHandleV1, ()> for App {
    fn event(s: &mut Self, h: &fth::ExtForeignToplevelHandleV1, e: fth::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let id = h.id().protocol_id();
        let w = s.windows.entry(id).or_default();
        match e {
            fth::Event::AppId { app_id } => {
                w.0 = app_id;
                if s.quiet { return }
                println!("{:.1} {id} window {}", now_ms(), w.0);
            }
            fth::Event::Title { title } => {
                if title != w.1 && title.starts_with("fgstat ") { println!("{title}") }
                w.1 = title;
            }
            fth::Event::Closed => {
                if !s.quiet { println!("{:.1} {id} closed {}", now_ms(), w.0) }
                s.windows.remove(&id);
            }
            _ => {}
        }
    }
}
impl Dispatch<zth::ZcosmicToplevelHandleV1, ()> for App {
    fn event(s: &mut Self, h: &zth::ZcosmicToplevelHandleV1, e: zth::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let id = s.names.get(&h.id().protocol_id()).copied().unwrap_or(0);
        let app = s.windows.get(&id).map(|w| w.0.clone()).unwrap_or_default();
        if let zth::Event::State { state } = &e && let Some(w) = s.windows.get_mut(&id) {
            w.2 = state.chunks_exact(4).any(|b| b == 2u32.to_ne_bytes());
        }
        if s.quiet { return }
        match e {
            zth::Event::State { state } => {
                let st: Vec<u32> = state.chunks_exact(4).map(|b| u32::from_ne_bytes(b.try_into().unwrap())).collect();
                println!("{:.1} {id} state {st:?} {app}", now_ms());
            }
            zth::Event::Geometry { x, y, width, height, .. } => println!("{:.1} {id} geometry {x},{y} {width}x{height} {app}", now_ms()),
            zth::Event::OutputEnter { .. } => println!("{:.1} {id} output_enter {app}", now_ms()),
            zth::Event::OutputLeave { .. } => println!("{:.1} {id} output_leave {app}", now_ms()),
            _ => {}
        }
    }
}

fn pct(v: &[f64], p: f64) -> f64 {
    if v.is_empty() { return f64::NAN }
    v[((v.len() - 1) as f64 * p).round() as usize]
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mode = args.get(1).cloned().unwrap_or_default();
    let opt = |n: &str, d: f64| args.iter().position(|a| a == n).and_then(|i| args.get(i + 1)?.parse().ok()).unwrap_or(d);
    let app_id = args.iter().position(|a| a == "--app-id").map(|i| args[i + 1].clone()).unwrap_or(format!("fg{mode}"));
    let secs = opt("--secs", 10.0);
    if mode == "burn" {
        // How long one unit of work takes, for the core this runs on (use taskset).
        burn(20.0);
        let t = Instant::now();
        burn(20.0);
        return println!("{:.2} ms per unit", t.elapsed().as_secs_f64() * 50.0);
    }
    let conn = Connection::connect_to_env().expect("no Wayland display");
    let (globals, mut q) = registry_queue_init::<App>(&conn).unwrap();
    let qh = q.handle();
    let mut app = App { touch_mode: args.iter().any(|a| a == "--touch"), ..Default::default() };
    let end = Instant::now() + Duration::from_secs_f64(secs);
    // Ends the program also when the compositor sends nothing any more.
    if mode != "frames" {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs_f64(secs));
            std::process::exit(0)
        });
    }
    if mode == "launch" || mode == "guard" {
        app.quiet = true;
        app.info = globals.bind(&qh, 2..=2, ()).ok();
        let _list: ftl::ExtForeignToplevelListV1 = globals.bind(&qh, 1..=1, ()).unwrap();
        q.roundtrip(&mut app).unwrap();
        q.roundtrip(&mut app).unwrap();
        if mode == "guard" {
            loop {
                let on = app.windows.values().any(|w| w.2 && w.1.starts_with("fgstat"));
                let _ = std::fs::write("/tmp/fgbench.front", if on { std::process::id().to_string() } else { "0".into() });
                q.blocking_dispatch(&mut app).unwrap();
            }
        }
        let before: Vec<u32> = app.windows.keys().copied().collect();
        let t = now_ms();
        let _ = std::process::Command::new(&args[3]).args(&args[4..]).spawn();
        loop {
            q.blocking_dispatch(&mut app).unwrap();
            if app.windows.iter().any(|(i, w)| !before.contains(i) && w.0.to_lowercase().contains(&args[2].to_lowercase())) {
                return println!("{:.0}", now_ms() - t);
            }
        }
    }
    if mode == "watch" {
        app.info = globals.bind(&qh, 2..=2, ()).ok();
        let _list: ftl::ExtForeignToplevelListV1 = globals.bind(&qh, 1..=1, ()).unwrap();
        loop { q.blocking_dispatch(&mut app).unwrap(); }
    }

    let comp: wl_compositor::WlCompositor = globals.bind(&qh, 4..=4, ()).unwrap();
    let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ()).unwrap();
    let wm: xdg_wm_base::XdgWmBase = globals.bind(&qh, 1..=2, ()).unwrap();
    let pres: wp_presentation::WpPresentation = globals.bind(&qh, 1..=1, ()).unwrap();
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=1, ()).unwrap();
    let _touch = app.touch_mode.then(|| seat.get_touch(&qh, ()));
    let surface = comp.create_surface(&qh, ());
    let xs = wm.get_xdg_surface(&surface, &qh, ());
    let top = xs.get_toplevel(&qh, ());
    top.set_app_id(app_id.clone());
    top.set_title(app_id);
    surface.commit();
    while !app.configured { q.blocking_dispatch(&mut app).unwrap(); }

    let size = (W * H * 4) as usize;
    let file = unsafe { File::from_raw_fd(libc::memfd_create(c"fgbench".as_ptr(), 0)) };
    file.set_len(size as u64 * 3).unwrap();
    let pool = shm.create_pool(file.as_fd(), size as i32 * 3, &qh, ());
    let bufs: Vec<_> = (0..3).map(|i| pool.create_buffer(size as i32 * i, W, H, W * 4, wl_shm::Format::Xrgb8888, &qh, ())).collect();
    let map = unsafe { libc::mmap(std::ptr::null_mut(), size * 3, libc::PROT_WRITE | libc::PROT_READ, libc::MAP_SHARED, std::os::fd::AsRawFd::as_raw_fd(&file), 0) } as *mut u32;
    let work = opt("--work", 3.0);

    if mode == "hog" {
        for _ in 0..opt("--threads", 8.0) as usize { std::thread::spawn(|| loop { burn(10.0) }); }
        let mb = opt("--mem", 0.0) as usize;
        if mb > 0 {
            std::thread::spawn(move || {
                let mut v = vec![1u8; mb << 20];
                let mut n = 0u64;
                loop {
                    for (i, c) in v.chunks_mut(4096).enumerate() { n = n.wrapping_mul(6364136223846793005).wrapping_add(i as u64); c[..512].iter_mut().enumerate().for_each(|(j, b)| *b = (n >> (j % 56)) as u8); }
                    std::thread::sleep(Duration::from_millis(200));
                }
            });
        }
    }
    let mut n = 0usize;
    let start = now_ms();
    let mut bursts: Vec<(usize, usize)> = vec![];
    app.frame_ready = true;
    let mut dirty = true;
    let mut pending: Option<u32> = None;
    while Instant::now() < end {
        q.dispatch_pending(&mut app).unwrap();
        if let Some(t) = app.touch.take() { pending.get_or_insert(t); dirty = true; }
        let animate = mode == "frames" && !app.touch_mode;
        if app.frame_ready && (dirty || animate) {
            if mode == "frames" { burn(work) }
            let buf = unsafe { std::slice::from_raw_parts_mut(map.add(n % 3 * (W * H) as usize), (W * H) as usize) };
            let x = (n * 7) % W as usize;
            for row in buf.chunks_exact_mut(W as usize) { row.fill(0xff20242c); row[x..(x + 40).min(W as usize)].fill(0xff5fb3b3); }
            surface.attach(Some(&bufs[n % 3]), 0, 0);
            surface.damage_buffer(0, 0, W, H);
            surface.frame(&qh, ());
            pres.feedback(&surface, &qh, pending.take());
            surface.commit();
            app.frame_ready = false;
            dirty = false;
            n += 1;
            continue;
        }
        q.flush().unwrap();
        if let Some(g) = q.prepare_read() {
            let mut p = libc::pollfd { fd: std::os::fd::AsRawFd::as_raw_fd(&g.connection_fd()), events: libc::POLLIN, revents: 0 };
            if unsafe { libc::poll(&mut p, 1, 100) } > 0 { let _ = g.read(); }
        }
    }
    let _ = (&mut bursts, start, WEnum::Value(0u32));
    let _ = std::fs::write("/tmp/fgbench.front", "0");
    if mode != "frames" { return }
    if app.lost > 0 || !app.active { print!("DISTURBED ") }
    // Skip the first second: that is the opening animation.
    let first = app.presents.first().copied().unwrap_or(0.0) + 1000.0;
    let v: Vec<f64> = app.presents.iter().copied().filter(|t| *t > first).collect();
    let r = if app.refresh > 0.0 { app.refresh } else { 1000.0 / 90.0 };
    // In touch mode a pause between two swipes is not a dropped frame.
    let mut d: Vec<f64> = v.windows(2).map(|w| w[1] - w[0]).filter(|x| !app.touch_mode || *x < 150.0).collect();
    d.sort_by(f64::total_cmp);
    let missed: f64 = d.iter().map(|x| (x / r).round().max(1.0) - 1.0).sum();
    let total: f64 = d.iter().sum();
    app.latency.sort_by(f64::total_cmp);
    let l = &app.latency;
    let _ = writeln!(std::io::stdout(),
        "frames={} fps={:.1} missed%={:.1} int_p50={:.1} p95={:.1} p99={:.1} max={:.1} refresh={r:.2} | touch n={} p50={:.0} p95={:.0} max={:.0}",
        d.len(), d.len() as f64 * 1e3 / total, 100.0 * missed / (missed + d.len() as f64), pct(&d, 0.5), pct(&d, 0.95), pct(&d, 0.99), pct(&d, 1.0),
        l.len(), pct(l, 0.5), pct(l, 0.95), pct(l, 1.0));
}
