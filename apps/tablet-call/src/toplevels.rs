// SPDX-License-Identifier: GPL-3.0-only

//! Follows the open windows, on a thread with its own connection to the compositor.
//!
//! The list is always kept, because it matters which window was active when a call begins. The application is only
//! woken up for changes while there is a call.

use crate::windows::Window;
use cosmic::cctk::{
    self,
    cosmic_protocols::{
        toplevel_info::v1::client::zcosmic_toplevel_handle_v1::State as WindowState,
        toplevel_management::v1::client::zcosmic_toplevel_manager_v1::ZcosmicToplelevelManagementCapabilitiesV1,
    },
    sctk::{
        self,
        reexports::{calloop, calloop_wayland_source::WaylandSource},
        registry::{ProvidesRegistryState, RegistryState},
        seat::{Capability, SeatHandler, SeatState},
    },
    toplevel_info::{ToplevelInfoHandler, ToplevelInfoState},
    toplevel_management::{ToplevelManagerHandler, ToplevelManagerState},
    wayland_client::{
        Connection, QueueHandle, WEnum, globals::registry_queue_init, protocol::wl_seat::WlSeat,
    },
    wayland_protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
};
use futures::channel::mpsc::UnboundedSender;
use std::os::fd::{FromRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Identifies a window. The protocol object only serves as a name here.
pub type Handle = ExtForeignToplevelHandleV1;

#[derive(Default)]
pub struct Shared {
    windows: Mutex<Vec<(Handle, Window)>>,
    /// Whether the application wants to hear about changes.
    pub interested: AtomicBool,
}

impl Shared {
    pub fn windows(&self) -> MutexGuard<'_, Vec<(Handle, Window)>> {
        self.windows.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Send a window to bring it to the front.
pub type Activate = calloop::channel::Sender<Handle>;

pub fn start(shared: Arc<Shared>, changed: UnboundedSender<()>) -> Activate {
    let (sender, requests) = calloop::channel::channel();
    let thread = std::thread::Builder::new().name("windows".into());
    let started = thread.spawn(move || {
        if let Err(err) = run(shared, changed, requests) {
            tracing::error!("list of windows: {err}");
        }
    });
    if let Err(err) = started {
        tracing::error!("list of windows: {err}");
    }
    sender
}

struct State {
    shared: Arc<Shared>,
    changed: UnboundedSender<()>,
    exit: bool,
    activations: u64,
    registry: RegistryState,
    seats: SeatState,
    info: ToplevelInfoState,
    manager: ToplevelManagerState,
}

fn run(
    shared: Arc<Shared>,
    changed: UnboundedSender<()>,
    requests: calloop::channel::Channel<Handle>,
) -> Result<(), Box<dyn std::error::Error>> {
    // The panel passes a connection that may see and activate windows (X-HostWaylandDisplay in the desktop file).
    let socket = std::env::var("X_PRIVILEGED_WAYLAND_SOCKET")
        .ok()
        .and_then(|fd| fd.parse::<RawFd>().ok());
    let connection = match socket {
        // SAFETY: The descriptor was opened for this process and nothing else uses it.
        Some(fd) => Connection::from_socket(unsafe { UnixStream::from_raw_fd(fd) })?,
        None => Connection::connect_to_env()?,
    };
    let (globals, queue) = registry_queue_init::<State>(&connection)?;
    let qh = queue.handle();
    let registry = RegistryState::new(&globals);
    let mut state = State {
        shared,
        changed,
        exit: false,
        activations: 0,
        seats: SeatState::new(&globals, &qh),
        info: ToplevelInfoState::try_new(&registry, &qh).ok_or("the compositor does not tell")?,
        manager: ToplevelManagerState::try_new(&registry, &qh)
            .ok_or("the compositor does not let windows be activated")?,
        registry,
    };

    let mut event_loop = calloop::EventLoop::<State>::try_new()?;
    WaylandSource::new(connection, queue)
        .insert(event_loop.handle())
        .map_err(|err| err.error)?;
    event_loop
        .handle()
        .insert_source(requests, |event, (), state| match event {
            calloop::channel::Event::Msg(handle) => state.activate(&handle),
            calloop::channel::Event::Closed => state.exit = true,
        })
        .map_err(|err| err.error)?;
    while !state.exit {
        event_loop.dispatch(None, &mut state)?;
    }
    Ok(())
}

impl State {
    fn activate(&self, handle: &Handle) {
        let window = self
            .info
            .info(handle)
            .and_then(|info| info.cosmic_toplevel.as_ref());
        if let Some((window, seat)) = window.zip(self.seats.seats().next()) {
            self.manager.manager.activate(window, &seat);
        }
    }

    fn update(&mut self, handle: &Handle) {
        let Some(info) = self.info.info(handle) else {
            return;
        };
        let activated = info.state.contains(&WindowState::Activated);
        let mut windows = self.shared.windows();
        let index = windows
            .iter()
            .position(|(known, _)| known == handle)
            .unwrap_or_else(|| {
                windows.push((handle.clone(), Window::default()));
                windows.len() - 1
            });
        let window = &mut windows[index].1;
        let before = window.clone();
        if activated && !window.activated {
            self.activations += 1;
            window.active = self.activations;
        }
        window.activated = activated;
        window.id.clone_from(&info.identifier);
        window.app_id.clone_from(&info.app_id);
        window.title.clone_from(&info.title);
        let changed = *window != before;
        drop(windows);
        if changed {
            self.tell();
        }
    }

    fn tell(&self) {
        if self.shared.interested.load(Ordering::Relaxed) {
            _ = self.changed.unbounded_send(());
        }
    }
}

impl ToplevelInfoHandler for State {
    fn toplevel_info_state(&mut self) -> &mut ToplevelInfoState {
        &mut self.info
    }

    fn new_toplevel(&mut self, _: &Connection, _: &QueueHandle<Self>, handle: &Handle) {
        self.update(handle);
    }

    fn update_toplevel(&mut self, _: &Connection, _: &QueueHandle<Self>, handle: &Handle) {
        self.update(handle);
    }

    fn toplevel_closed(&mut self, _: &Connection, _: &QueueHandle<Self>, handle: &Handle) {
        self.shared.windows().retain(|(known, _)| known != handle);
        self.tell();
    }
}

impl ToplevelManagerHandler for State {
    fn toplevel_manager_state(&mut self) -> &mut ToplevelManagerState {
        &mut self.manager
    }

    fn capabilities(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: Vec<WEnum<ZcosmicToplelevelManagementCapabilitiesV1>>,
    ) {
    }
}

impl SeatHandler for State {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
    fn new_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat, _: Capability) {}
    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: WlSeat,
        _: Capability,
    ) {
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
}

impl ProvidesRegistryState for State {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }

    sctk::registry_handlers!(SeatState);
}

sctk::delegate_seat!(State);
sctk::delegate_registry!(State);
cctk::delegate_toplevel_info!(State);
cctk::delegate_toplevel_manager!(State);
