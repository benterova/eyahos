// SPDX-License-Identifier: GPL-3.0-only

mod app;
mod apps;
mod cover;
mod deck;
mod dismiss;
mod gesture;
mod localize;
mod media;
mod mpris;
mod notifications;
mod player;
mod slide;
mod system;
mod tailscale;
mod tasks;
mod view;
mod windows;

use app::{APP_ID, Command, Flags, Shade};
use cosmic::app::Settings;
use cosmic::iced;
use cosmic::iced::futures::executor::block_on;
use rustix::io::{FdFlags, fcntl_setfd};
use std::collections::HashMap;
use std::os::fd::{BorrowedFd, RawFd};
use std::time::Duration;
use zbus::Variant;

const USAGE: &str = "\
Pull-down quick settings and notifications. Without arguments: open the shade, or close it if it is open.

  open     open the shade
  close    close the shade
  --panel  start hidden, as an applet of cosmic-panel (this is how the shade gets notifications)";

fn main() -> iced::Result {
    let mut flags = Flags::default();
    for argument in std::env::args().skip(1) {
        match argument.as_str() {
            "open" => flags.command = Some(Command::Open),
            "close" => flags.command = Some(Command::Close),
            "--panel" => flags.panel = true,
            _ => {
                println!("{USAGE}");
                return Ok(());
            }
        }
    }
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();

    if flags.panel {
        // SAFETY: No other thread runs yet.
        unsafe {
            leave_panel_display();
            notifications::take_socket();
        }
        if !block_on(become_the_instance()) {
            // The panel starts one applet per output. One shade is enough, and the panel leaves an applet that
            // exits without an error alone.
            return Ok(());
        }
    }

    let settings = Settings::default()
        .no_main_window(true)
        .exit_on_close(false)
        .is_daemon(true);
    cosmic::app::run_single_instance::<Shade>(settings, flags)
}

/// The panel gives its applets a connection to itself. The shade needs a layer surface, so it connects to the
/// compositor instead. The panel's connection stays open and unused: closing it would look like a crashed applet.
///
/// # Safety
/// Call this before other threads exist.
unsafe fn leave_panel_display() {
    if let Some(fd) = std::env::var("WAYLAND_SOCKET")
        .ok()
        .and_then(|fd| fd.parse::<RawFd>().ok())
    {
        // SAFETY: The descriptor comes from the panel and stays open for the life of this process.
        unsafe {
            std::env::remove_var("WAYLAND_SOCKET");
            _ = fcntl_setfd(BorrowedFd::borrow_raw(fd), FdFlags::CLOEXEC);
        }
    }
}

/// An edge swipe may have started a shade before the panel did. That one has no notifications, so it makes way.
/// Returns false if the running shade stays.
async fn become_the_instance() -> bool {
    let Ok(bus) = zbus::Connection::session().await else {
        return true;
    };
    let Ok(dbus) = zbus::fdo::DBusProxy::new(&bus).await else {
        return true;
    };
    let name = zbus::names::BusName::try_from(APP_ID).expect("the app id is a valid bus name");
    for _ in 0..20 {
        if !dbus.name_has_owner(name.clone()).await.unwrap_or(false) {
            return true;
        }
        let no_data = HashMap::<&str, Variant<'_>>::new();
        _ = bus
            .call_method(
                Some(APP_ID),
                format!("/{}", APP_ID.replace('.', "/")),
                Some("org.freedesktop.DbusActivation"),
                "ActivateAction",
                &(Command::MakeWay.to_string(), Vec::<&str>::new(), no_data),
            )
            .await;
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}
