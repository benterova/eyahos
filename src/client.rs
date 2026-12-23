// SPDX-License-Identifier: GPL-3.0-only

//! The window's side of the connection to the player.

use crate::protocol::{BUS_NAME, Command, State};
use futures_util::StreamExt;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

#[zbus::proxy(
    interface = "io.github.cosmic_ext.Audiobooks.Player",
    default_service = "io.github.cosmic_ext.Audiobooks.Player",
    default_path = "/io/github/cosmic_ext/Audiobooks/Player"
)]
trait Player {
    #[zbus(name = "Do", no_autostart)]
    fn run(&self, command: &str) -> zbus::Result<()>;

    #[zbus(no_autostart)]
    fn state(&self) -> zbus::Result<String>;

    #[zbus(signal)]
    fn changed(&self, state: &str) -> zbus::Result<()>;
}

/// Starts the player if it does not run.
async fn start(bus: &zbus::fdo::DBusProxy<'_>) -> zbus::Result<()> {
    let name = || zbus::names::BusName::try_from(BUS_NAME);
    if bus.name_has_owner(name()?).await? {
        return Ok(());
    }
    // The session starts it, so that it does not belong to the window.
    let result = bus.start_service_by_name(zbus::names::WellKnownName::try_from(BUS_NAME)?, 0).await;
    let Err(err) = result else { return Ok(()) };
    tracing::info!("the session cannot start the player: {err}");
    let program = std::env::current_exe().map_err(|err| zbus::Error::Failure(err.to_string()))?.with_file_name("audiobooks-player");
    let mut child = std::process::Command::new(program).spawn().map_err(|err| zbus::Error::Failure(err.to_string()))?;
    std::thread::spawn(move || child.wait());
    for _ in 0..100 {
        if bus.name_has_owner(name()?).await? {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    Err(zbus::Error::Failure("the player does not start".into()))
}

/// Passes commands on, and reports the state whenever it changes. `None` means that the player cannot be reached.
pub async fn run(mut commands: UnboundedReceiver<Command>, states: UnboundedSender<Option<State>>) -> zbus::Result<()> {
    let connection = zbus::Connection::session().await?;
    let bus = zbus::fdo::DBusProxy::new(&connection).await?;
    let player = PlayerProxy::new(&connection).await?;
    let mut owners = bus.receive_name_owner_changed_with_args(&[(0, BUS_NAME)]).await?;
    let mut changes = player.receive_changed().await?;
    let read = |text: &str| serde_json::from_str::<State>(text).ok();
    // The player may have been running all the time.
    if let Ok(text) = player.state().await {
        let _ = states.send(read(&text));
    }
    loop {
        tokio::select! {
            command = commands.recv() => {
                let Some(command) = command else { return Ok(()) };
                let text = serde_json::to_string(&command).unwrap_or_default();
                // Nothing is started only to be told to stop.
                let starts = matches!(command, Command::Load { .. });
                let result = async {
                    if starts {
                        start(&bus).await?;
                    }
                    player.run(&text).await
                };
                if let Err(err) = result.await {
                    tracing::warn!("{command:?}: {err}");
                    if starts {
                        let _ = states.send(None);
                    }
                }
            }
            Some(change) = changes.next() => {
                if let Some(state) = change.args().ok().and_then(|args| read(args.state)) {
                    let _ = states.send(Some(state));
                }
            }
            Some(owner) = owners.next() => {
                if owner.args().is_ok_and(|args| args.new_owner().is_none()) {
                    let _ = states.send(Some(State::default()));
                }
            }
        }
    }
}
