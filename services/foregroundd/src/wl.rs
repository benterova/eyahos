//! The list of windows, from the compositor.
use cosmic_protocols::toplevel_info::v1::client::{zcosmic_toplevel_handle_v1 as zth, zcosmic_toplevel_info_v1 as zti};
use std::os::{
    fd::{AsRawFd, RawFd},
    unix::net::UnixStream,
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_output, wl_registry},
};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{ext_foreign_toplevel_handle_v1 as fth, ext_foreign_toplevel_list_v1 as ftl};

pub struct Window {
    foreign: fth::ExtForeignToplevelHandleV1,
    cosmic: Option<zth::ZcosmicToplevelHandleV1>,
    pub app_id: String,
    pub activated: bool,
    minimized: bool,
    rect: Option<[i32; 4]>,
}

impl Window {
    /// Not minimized and not covered completely by the window in front.
    pub fn visible(&self, all: &[Window]) -> bool {
        let covered = |f: &Window| match (f.rect, self.rect) {
            (Some(f), Some(s)) => f[0] <= s[0] && f[1] <= s[1] && f[0] + f[2] >= s[0] + s[2] && f[1] + f[3] >= s[1] + s[3],
            _ => false,
        };
        !self.minimized && !all.iter().any(|w| w.activated && covered(w))
    }
}

#[derive(Default)]
struct State {
    windows: Vec<Window>,
    info: Option<zti::ZcosmicToplevelInfoV1>,
    changed: bool,
    list_changed: bool,
    mode: Option<(i32, i32, f64)>,
}

pub struct Client {
    pub pid: u32,
    /// Name of the socket, for programs that are started for the desktop.
    pub display: String,
    conn: Connection,
    queue: EventQueue<State>,
    state: State,
}

impl Client {
    pub fn connect(uid: u32) -> Option<Self> {
        let comp = crate::apps::compositor(uid)?;
        for e in std::fs::read_dir(format!("/run/user/{uid}")).ok()?.flatten() {
            let n = e.file_name().into_string().unwrap_or_default();
            if !n.starts_with("wayland-") || n.ends_with(".lock") {
                continue;
            }
            let Ok(s) = UnixStream::connect(e.path()) else { continue };
            // Other programs can have sockets with such names too.
            let mut c: libc::ucred = unsafe { std::mem::zeroed() };
            let mut l = size_of::<libc::ucred>() as u32;
            unsafe { libc::getsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut c).cast(), &mut l) };
            if c.pid as u32 != comp {
                continue;
            }
            let conn = Connection::from_socket(s).ok()?;
            let (globals, queue) = registry_queue_init::<State>(&conn).ok()?;
            let qh = queue.handle();
            let mut state = State { changed: true, list_changed: true, ..Default::default() };
            state.info = Some(globals.bind(&qh, 2..=2, ()).ok()?);
            // Sizes are only sent for outputs that this client knows.
            for g in globals.contents().clone_list().iter().filter(|g| g.interface == "wl_output") {
                globals.registry().bind::<wl_output::WlOutput, _, _>(g.name, 1, &qh, ());
            }
            let _: ftl::ExtForeignToplevelListV1 = globals.bind(&qh, 1..=1, ()).ok()?;
            return Some(Client { pid: comp, display: n, conn, queue, state });
        }
        None
    }
    pub fn fd(&self) -> RawFd {
        self.conn.backend().poll_fd().as_raw_fd()
    }
    /// Reads what is there without waiting. False: the compositor is gone.
    pub fn dispatch(&mut self) -> bool {
        loop {
            if self.queue.dispatch_pending(&mut self.state).is_err() || self.queue.flush().is_err() {
                return false;
            }
            let Some(g) = self.queue.prepare_read() else { continue };
            match g.read() {
                Ok(0) => return true,
                Ok(_) => {}
                Err(wayland_client::backend::WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => return true,
                Err(_) => return false,
            }
        }
    }
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.state.changed)
    }
    pub fn take_list_changed(&mut self) -> bool {
        std::mem::take(&mut self.state.list_changed)
    }
    /// Width, height and refresh rate of the screen.
    pub fn mode(&self) -> Option<(i32, i32, f64)> {
        self.state.mode
    }
    pub fn windows(&self) -> &[Window] {
        &self.state.windows
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, r: &wl_registry::WlRegistry, e: wl_registry::Event, _: &GlobalListContents, _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { name, interface, .. } = e
            && interface == "wl_output"
        {
            r.bind::<wl_output::WlOutput, _, _>(name, 1, qh, ());
        }
    }
}
impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(s: &mut Self, _: &wl_output::WlOutput, e: wl_output::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_output::Event::Mode { flags: WEnum::Value(f), width, height, refresh } = e
            && f.contains(wl_output::Mode::Current)
        {
            s.mode = Some((width, height, refresh as f64 / 1000.0));
        }
    }
}
wayland_client::delegate_noop!(State: ignore zti::ZcosmicToplevelInfoV1);

impl Dispatch<ftl::ExtForeignToplevelListV1, ()> for State {
    fn event(s: &mut Self, _: &ftl::ExtForeignToplevelListV1, e: ftl::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let ftl::Event::Toplevel { toplevel } = e {
            let cosmic = s.info.as_ref().map(|i| i.get_cosmic_toplevel(&toplevel, qh, ()));
            s.windows.push(Window { foreign: toplevel, cosmic, app_id: String::new(), activated: false, minimized: false, rect: None });
        }
    }
    event_created_child!(State, ftl::ExtForeignToplevelListV1, [ ftl::EVT_TOPLEVEL_OPCODE => (fth::ExtForeignToplevelHandleV1, ()) ]);
}
impl Dispatch<fth::ExtForeignToplevelHandleV1, ()> for State {
    fn event(s: &mut Self, h: &fth::ExtForeignToplevelHandleV1, e: fth::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let Some(i) = s.windows.iter().position(|w| w.foreign == *h) else { return };
        match e {
            fth::Event::AppId { app_id } if s.windows[i].app_id != app_id => s.windows[i].app_id = app_id,
            fth::Event::Closed => {
                let w = s.windows.remove(i);
                if let Some(c) = w.cosmic {
                    c.destroy()
                }
                w.foreign.destroy();
            }
            _ => return,
        }
        s.changed = true;
        s.list_changed = true;
    }
}
impl Dispatch<zth::ZcosmicToplevelHandleV1, ()> for State {
    fn event(s: &mut Self, h: &zth::ZcosmicToplevelHandleV1, e: zth::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let Some(w) = s.windows.iter_mut().find(|w| w.cosmic.as_ref().is_some_and(|c| c.id() == h.id())) else { return };
        match e {
            zth::Event::State { state } => {
                let has = |v: zth::State| state.chunks_exact(4).any(|b| b == (v as u32).to_ne_bytes());
                let n = (has(zth::State::Activated), has(zth::State::Minimized));
                s.changed |= n != (w.activated, w.minimized);
                (w.activated, w.minimized) = n;
            }
            zth::Event::Geometry { x, y, width, height, .. } => {
                let r = Some([x, y, width, height]);
                s.changed |= w.rect != r;
                w.rect = r;
            }
            _ => {}
        }
    }
}
