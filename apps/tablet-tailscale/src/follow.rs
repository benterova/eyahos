// SPDX-License-Identifier: GPL-3.0-only

//! Follows the state of tailscaled and survives its restarts.
//!
//! Nothing here runs on a timer. While tailscaled runs, its bus reports changes. While it does not, the folder of its
//! socket is watched until the socket appears.

use crate::api::{self, Error, mask};
use crate::types::{Device, Notify, Prefs, Status};
use futures::SinkExt;
use futures::channel::mpsc::Sender;
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use rustix::io::Errno;
use std::ffi::{OsStr, OsString};
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::unix::AsyncFd;
use tokio::time::{Instant, sleep, sleep_until};

/// Changes often come in groups. One request for the status answers all of them.
const SETTLE: Duration = Duration::from_millis(250);
/// Between two attempts when tailscaled is there but closes the connection
const MIN_PAUSE: Duration = Duration::from_millis(250);
const MAX_PAUSE: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    /// Everything about all devices
    Full,
    /// The connection, the network, and the exit node if there is one
    Brief,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Link {
    /// Not asked yet
    #[default]
    Unknown,
    Up,
    NotRunning,
    /// The socket itself may not be opened
    Denied,
}

/// The values are those of tailscaled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    None = 0,
    InUseByOther = 1,
    NeedsLogin = 2,
    NeedsApproval = 3,
    Stopped = 4,
    Starting = 5,
    Running = 6,
}

impl From<i64> for State {
    fn from(state: i64) -> Self {
        match state {
            1 => Self::InUseByOther,
            2 => Self::NeedsLogin,
            3 => Self::NeedsApproval,
            4 => Self::Stopped,
            5 => Self::Starting,
            6 => Self::Running,
            _ => Self::None,
        }
    }
}

/// What is known at one moment
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub link: Link,
    pub state: State,
    pub prefs: Arc<Prefs>,
    pub status: Arc<Status>,
    /// A newer status is on its way.
    pub outdated: bool,
    pub login_url: String,
    /// Titles of problems that keep the connection from working
    pub warnings: Vec<String>,
    pub suggested_exit_node: String,
    /// Changes whenever the list of received files may have changed
    pub files: u32,
}

/// What a message changed
#[derive(Debug, Default, PartialEq, Eq)]
struct Change {
    /// Something to show
    visible: bool,
    /// Something that only a new status can tell
    status: bool,
}

impl Snapshot {
    fn apply(&mut self, notify: Notify, detail: Detail) -> Change {
        let mut change = Change::default();
        if let Some(state) = notify.state {
            self.state = state.into();
            if self.state != State::NeedsLogin {
                self.login_url.clear();
            }
            change = Change {
                visible: true,
                status: true,
            };
        }
        if detail == Detail::Full {
            change.visible |= self.patch(&notify);
        }
        if let Some(prefs) = notify.prefs
            && prefs != *self.prefs
        {
            change.visible = true;
            change.status |= prefs.exit_node_id != self.prefs.exit_node_id;
            self.prefs = Arc::new(prefs);
        }
        if let Some(url) = notify.browse_to_url
            && !url.is_empty()
        {
            self.login_url = url;
            change.visible = true;
        }
        if detail == Detail::Brief {
            return change;
        }
        change.status |= notify.self_change.is_some()
            || notify.peers_changed.is_some()
            || notify.peers_removed.is_some();
        if let Some(health) = notify.health {
            let mut warnings: Vec<_> = health
                .warnings
                .into_values()
                .filter(|warning| warning.impacts_connectivity && !warning.title.is_empty())
                .map(|warning| warning.title)
                .collect();
            warnings.sort_unstable();
            change.visible |= warnings != self.warnings;
            self.warnings = warnings;
        }
        if let Some(id) = notify.suggested_exit_node {
            change.visible |= id != self.suggested_exit_node;
            self.suggested_exit_node = id;
        }
        if notify.files_waiting.is_some() || notify.incoming_files.is_some() {
            self.files = self.files.wrapping_add(1);
            change.visible = true;
        }
        change
    }

    /// Devices that came or went, the most frequent message
    fn patch(&mut self, notify: &Notify) -> bool {
        let mut changed = false;
        for patch in &notify.peer_changed_patch {
            // Most patches are about network addresses, which are not shown.
            if patch.online.is_none() && patch.last_seen.is_none() {
                continue;
            }
            let find = |device: &&mut Device| device.node_id == patch.node_id;
            let status = Arc::make_mut(&mut self.status);
            let Some(device) = status.peer.values_mut().find(find) else {
                continue;
            };
            if let Some(online) = patch.online {
                changed |= device.online != online;
                device.online = online;
            }
            if let Some(seen) = &patch.last_seen {
                changed |= !device.online && device.last_seen != *seen;
                device.last_seen.clone_from(seen);
            }
        }
        changed
    }
}

/// Sends the current state and then one snapshot per change, until the receiver is gone.
pub async fn follow(detail: Detail, mut out: Sender<Snapshot>) {
    let mut pause = MIN_PAUSE;
    loop {
        // The watch begins before the attempt, so a socket that appears in between is not missed.
        let folder = FolderWatch::new(&api::socket_path());
        let started = Instant::now();
        let error = match session(detail, &mut out).await {
            Ok(()) => return,
            Err(error) => error,
        };
        let link = match error {
            Some(Error::NotRunning) => Link::NotRunning,
            Some(Error::Denied) => Link::Denied,
            // The connection broke. If tailscaled is still there, continue without showing anything.
            _ => {
                if started.elapsed() > MAX_PAUSE {
                    pause = MIN_PAUSE;
                }
                sleep(pause).await;
                pause = (pause * 2).min(MAX_PAUSE);
                continue;
            }
        };
        pause = MIN_PAUSE;
        let offline = Snapshot {
            link,
            ..Snapshot::default()
        };
        if out.send(offline).await.is_err() {
            return;
        }
        let Ok(folder) = folder else {
            tracing::warn!("cannot wait for the socket of tailscaled");
            return;
        };
        folder.changed().await;
        // The socket exists a moment before somebody listens on it.
        for delay in [50, 100, 200, 400, 800] {
            if api::watch(0).await.is_ok() {
                break;
            }
            sleep(Duration::from_millis(delay)).await;
        }
    }
}

/// One connection. Returns `Ok` when the receiver is gone, else the reason if there is one.
async fn session(detail: Detail, out: &mut Sender<Snapshot>) -> Result<(), Option<Error>> {
    let mask = match detail {
        Detail::Brief => mask::STATE | mask::PREFS,
        Detail::Full => {
            mask::STATE
                | mask::PREFS
                | mask::HEALTH
                | mask::SUGGESTED_EXIT_NODE
                | mask::PEER_PATCHES
        }
    };
    let mut bus = api::watch(mask).await.map_err(Some)?;
    let mut snapshot = Snapshot {
        link: Link::Up,
        ..Snapshot::default()
    };
    let first = bus.next().await.ok_or(None)?;
    snapshot.apply(first, detail);
    // The first snapshot is complete, so nothing jumps when a window opens.
    let mut refresh = Some(Instant::now());
    loop {
        let refresh_at = refresh.unwrap_or_else(Instant::now);
        tokio::select! {
            biased;
            () = sleep_until(refresh_at), if refresh.is_some() => {
                refresh = None;
                snapshot.outdated = false;
                let peers = detail == Detail::Full || !snapshot.prefs.exit_node_id.is_empty();
                match api::status(peers).await {
                    Ok(status) => snapshot.status = Arc::new(status),
                    Err(error @ (Error::NotRunning | Error::Denied)) => return Err(Some(error)),
                    Err(_) => tracing::warn!("cannot read the status of tailscaled"),
                }
                if snapshot.state == State::NeedsLogin && snapshot.login_url.is_empty() {
                    snapshot.login_url.clone_from(&snapshot.status.auth_url);
                }
            }
            notify = bus.next() => {
                let change = snapshot.apply(notify.ok_or(None)?, detail);
                if change.status {
                    // The first change decides, so that a steady stream of them cannot delay this forever.
                    refresh.get_or_insert_with(|| Instant::now() + SETTLE);
                    snapshot.outdated = true;
                }
                if !change.visible {
                    continue;
                }
            }
        }
        if out.send(snapshot.clone()).await.is_err() {
            return Ok(());
        }
    }
}

/// Waits until a file, or the first missing folder on the way to it, is created.
struct FolderWatch {
    fd: AsyncFd<OwnedFd>,
    name: OsString,
}

impl FolderWatch {
    fn new(path: &Path) -> std::io::Result<Self> {
        let fd = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
        let mut path = path;
        loop {
            let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
                return Err(Errno::NOENT.into());
            };
            let events = WatchFlags::CREATE | WatchFlags::MOVED_TO | WatchFlags::ATTRIB;
            match inotify::add_watch(&fd, folder, events | WatchFlags::DELETE_SELF) {
                Ok(_) => {
                    return Ok(Self {
                        name: name.to_owned(),
                        // SAFETY: The `AsyncFd` owns it, so it stays open and the same until it is unregistered.
                        fd: unsafe { AsyncFd::register(fd) }?,
                    });
                }
                Err(Errno::NOENT) => path = folder,
                Err(error) => return Err(error.into()),
            }
        }
    }

    async fn changed(&self) {
        loop {
            let Ok(mut ready) = self.fd.readable().await else {
                return;
            };
            let mut buffer = [MaybeUninit::uninit(); 4096];
            let mut reader = inotify::Reader::new(self.fd.get_ref(), &mut buffer);
            loop {
                match reader.next() {
                    Ok(event) => {
                        let name = event
                            .file_name()
                            .map(|name| OsStr::from_bytes(name.to_bytes()));
                        // Without a name the event is about the folder itself, for example its removal.
                        let gone = event
                            .events()
                            .intersects(ReadFlags::DELETE_SELF | ReadFlags::IGNORED);
                        if gone || name == Some(&self.name) {
                            return;
                        }
                    }
                    Err(Errno::AGAIN) => break,
                    Err(_) => return,
                }
            }
            ready.clear_ready();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notify(json: &str) -> Notify {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn a_login_link_lives_until_the_login() {
        let mut now = Snapshot::default();
        now.apply(
            notify(r#"{"State":2,"ErrMessage":null,"Prefs":null}"#),
            Detail::Full,
        );
        now.apply(
            notify(r#"{"BrowseToURL":"https://login.example/a"}"#),
            Detail::Full,
        );
        assert_eq!(now.login_url, "https://login.example/a");
        let change = now.apply(notify(r#"{"State":6}"#), Detail::Full);
        assert_eq!(
            change,
            Change {
                visible: true,
                status: true
            }
        );
        assert!(now.login_url.is_empty());
    }

    #[test]
    fn patches_change_devices_without_a_request() {
        let status = r#"{"Peer":{"k":{"ID":"n1","NodeID":7,"Online":true}}}"#;
        let mut now = Snapshot {
            status: Arc::new(serde_json::from_str(status).unwrap()),
            ..Snapshot::default()
        };
        let change = now.apply(
            notify(r#"{"PeerChangedPatch":[{"NodeID":7,"Online":false}]}"#),
            Detail::Full,
        );
        assert_eq!(
            change,
            Change {
                visible: true,
                status: false
            }
        );
        assert!(!now.status.peer["k"].online);
        // Addresses are not shown, so nothing is drawn for them.
        let change = now.apply(
            notify(r#"{"PeerChangedPatch":[{"NodeID":7,"Endpoints":["1.2.3.4:5"]}]}"#),
            Detail::Full,
        );
        assert_eq!(change, Change::default());
    }

    #[test]
    fn only_a_new_exit_node_needs_a_status() {
        let mut now = Snapshot::default();
        let change = now.apply(notify(r#"{"Prefs":{"ShieldsUp":true}}"#), Detail::Brief);
        assert_eq!(
            change,
            Change {
                visible: true,
                status: false
            }
        );
        let change = now.apply(notify(r#"{"Prefs":{"ShieldsUp":true}}"#), Detail::Brief);
        assert_eq!(change, Change::default());
        let change = now.apply(
            notify(r#"{"Prefs":{"ShieldsUp":true,"ExitNodeID":"n1"}}"#),
            Detail::Brief,
        );
        assert_eq!(
            change,
            Change {
                visible: true,
                status: true
            }
        );
    }
}
