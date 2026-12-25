// SPDX-License-Identifier: GPL-3.0-only

//! The Tailscale tile. The Tailscale app does the work: `status --watch` prints a line of JSON per change, and `toggle`
//! switches the connection.

use cosmic::iced::Subscription;
use cosmic::iced::futures::{SinkExt, channel::mpsc, future};
use cosmic::iced::stream;
use serde::Deserialize;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

pub const APP: &str = "cosmic-ext-tablet-tailscale";

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Status {
    pub on: bool,
    /// The state in words, or the exit node
    pub detail: String,
    /// Switching needs something that only the app can explain, for example a sign-in.
    pub needs_app: bool,
}

/// The state while the shade is open. The program ends together with the subscription.
pub fn status() -> Subscription<Option<Status>> {
    Subscription::run(|| {
        stream::channel(4, |mut output: mpsc::Sender<Option<Status>>| async move {
            if let Err(err) = follow(&mut output).await {
                tracing::warn!("cannot run {APP}: {err}");
            }
            _ = output.send(None).await;
            // Try again when the shade is opened the next time.
            future::pending::<()>().await;
        })
    })
}

async fn follow(output: &mut mpsc::Sender<Option<Status>>) -> std::io::Result<()> {
    let mut child = Command::new(APP)
        .args(["status", "--watch"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let Some(stdout) = child.stdout.take() else {
        return Ok(());
    };
    let mut lines = BufReader::new(stdout).lines();
    while let Some(line) = lines.next_line().await? {
        if let Ok(status) = serde_json::from_str(&line)
            && output.send(Some(status)).await.is_err()
        {
            break;
        }
    }
    Ok(())
}

/// Returns whether it worked. If not, the app has to explain why.
pub async fn toggle() -> bool {
    let result = Command::new(APP)
        .arg("toggle")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await;
    result.is_ok_and(|status| status.success())
}
