// SPDX-License-Identifier: GPL-3.0-only

//! Follows the open windows, to go to the one that plays.
//!
//! This is a second connection to the compositor, with a thread that sleeps until a window changes. It exists only while
//! there is a media player. Nothing here wakes the rest of the program: it looks at the list when it needs it.

use crate::tasks::{Tasks, Window};
use cosmic::cctk::cosmic_protocols::toplevel_info::v1::client::zcosmic_toplevel_handle_v1::{
    State, ZcosmicToplevelHandleV1,
};
use cosmic::cctk::cosmic_protocols::toplevel_management::v1::client::zcosmic_toplevel_manager_v1::ZcosmicToplelevelManagementCapabilitiesV1;
use cosmic::cctk::sctk::registry::RegistryState;
use cosmic::cctk::toplevel_info::{ToplevelInfoHandler, ToplevelInfoState};
use cosmic::cctk::toplevel_management::{ToplevelManagerHandler, ToplevelManagerState};
use cosmic::cctk::wayland_client::globals::{GlobalListContents, registry_queue_init};
use cosmic::cctk::wayland_client::protocol::wl_registry::{self, WlRegistry};
use cosmic::cctk::wayland_client::protocol::wl_seat::WlSeat;
use cosmic::cctk::wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop,
};
use cosmic::cctk::wayland_protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1;
use cosmic::cctk::{delegate_toplevel_info, delegate_toplevel_manager};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Instant;
use tokio::sync::Notify;

struct List {
    tasks: Tasks,
    handles: HashMap<u32, ZcosmicToplevelHandleV1>,
}

struct Shared {
    connection: Connection,
    /// Activates windows. Not every compositor lets a program do that.
    manager: Option<(ToplevelManagerState, WlSeat)>,
    list: Mutex<List>,
    changed: Notify,
}

/// The windows are followed for as long as a copy of this exists.
#[derive(Clone)]
pub struct Windows(Arc<Shared>);

impl std::fmt::Debug for Windows {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Windows")
    }
}

fn lock(list: &Mutex<List>) -> MutexGuard<'_, List> {
    list.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Windows {
    /// Waits for the compositor, so do not call this in the thread that draws.
    pub fn follow() -> Option<Self> {
        let connection = Connection::connect_to_env().ok()?;
        let (globals, mut queue) = registry_queue_init::<Follower>(&connection).ok()?;
        let handle = queue.handle();
        let registry = RegistryState::new(&globals);
        let manager = ToplevelManagerState::try_new(&registry, &handle);
        let seat = globals.bind::<WlSeat, _, _>(&handle, 1..=1, ()).ok();
        let shared = Arc::new(Shared {
            manager: manager.zip(seat),
            list: Mutex::new(List {
                tasks: Tasks::new(),
                handles: HashMap::new(),
            }),
            changed: Notify::new(),
            connection,
        });
        let mut follower = Follower {
            toplevels: ToplevelInfoState::try_new(&registry, &handle)?,
            shared: Arc::downgrade(&shared),
        };
        // First the windows, then what the second protocol says about them.
        for _ in 0..3 {
            queue.roundtrip(&mut follower).ok()?;
        }
        std::thread::Builder::new()
            .name("windows".into())
            .spawn(move || {
                while follower.shared.strong_count() > 0 {
                    if let Err(err) = queue.blocking_dispatch(&mut follower) {
                        tracing::warn!("cannot follow the windows: {err}");
                        return;
                    }
                }
            })
            .ok()?;
        Some(Self(shared))
    }

    pub fn tasks(&self) -> Tasks {
        lock(&self.0.list).tasks.clone()
    }

    pub fn activate(&self, window: u32) -> bool {
        let handle = lock(&self.0.list).handles.get(&window).cloned();
        let (Some((manager, seat)), Some(handle)) = (&self.0.manager, handle) else {
            tracing::warn!("the compositor does not let this program control windows");
            return false;
        };
        manager.manager.activate(&handle, seat);
        self.0.connection.flush().is_ok()
    }

    /// Waits until a window opens, closes or changes.
    pub async fn changed(self) {
        self.0.changed.notified().await;
    }
}

struct Follower {
    toplevels: ToplevelInfoState,
    /// Without a strong reference left this ends, at the next change.
    shared: Weak<Shared>,
}

impl Follower {
    fn window_changed(&self, handle: &ExtForeignToplevelHandleV1) {
        let (Some(shared), Some(info)) = (self.shared.upgrade(), self.toplevels.info(handle))
        else {
            return;
        };
        let window = Window {
            id: handle.id().protocol_id(),
            app_id: info.app_id.clone(),
            title: info.title.clone(),
            active: info.state.contains(&State::Activated),
        };
        let mut list = lock(&shared.list);
        if let Some(handle) = &info.cosmic_toplevel {
            list.handles.insert(window.id, handle.clone());
        }
        list.tasks.update(window, Instant::now());
        drop(list);
        shared.changed.notify_waiters();
    }
}

impl ToplevelInfoHandler for Follower {
    fn toplevel_info_state(&mut self) -> &mut ToplevelInfoState {
        &mut self.toplevels
    }

    fn new_toplevel(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        handle: &ExtForeignToplevelHandleV1,
    ) {
        self.window_changed(handle);
    }

    fn update_toplevel(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        handle: &ExtForeignToplevelHandleV1,
    ) {
        self.window_changed(handle);
    }

    fn toplevel_closed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        handle: &ExtForeignToplevelHandleV1,
    ) {
        if let Some(shared) = self.shared.upgrade() {
            let id = handle.id().protocol_id();
            let mut list = lock(&shared.list);
            list.handles.remove(&id);
            list.tasks.closed(id, Instant::now());
        }
    }
}

impl ToplevelManagerHandler for Follower {
    fn toplevel_manager_state(&mut self) -> &mut ToplevelManagerState {
        unreachable!("only the delegate below could ask, and it does not")
    }

    fn capabilities(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: Vec<WEnum<ZcosmicToplelevelManagementCapabilitiesV1>>,
    ) {
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Follower {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Follower: ignore WlSeat);
delegate_toplevel_info!(Follower);
delegate_toplevel_manager!(Follower);
