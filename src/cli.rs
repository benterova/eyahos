// SPDX-License-Identifier: GPL-3.0-only

//! The interface for the tile in the shade: a line of JSON per change, and a switch. It starts without the toolkit.

use crate::api::{self, Edit};
use crate::fl;
use crate::follow::{Detail, Snapshot, follow};
use crate::model::{Phase, exit_node_name};
use futures::StreamExt;
use serde_json::json;
use std::io::{self, Write};
use std::process::ExitCode;
use std::time::Duration;
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;
use tokio::time::timeout;

pub const USAGE: &str = "\
Manage the Tailscale connection. Without arguments: open the window.

  status          print the state as one line of JSON
  status --watch  print it now and after every change, until nobody reads it
  toggle          switch the connection on or off; fails if that needs the window, for example to sign in";

/// The window has to explain something first.
const NEEDS_WINDOW: u8 = 2;

fn detail(now: &Snapshot) -> String {
    match (now.phase(), now.exit_node()) {
        (Phase::Connected, Some(node)) => fl!("tile-exit-node", name = exit_node_name(node)),
        (Phase::Connected, None) if now.lacks_exit_node() => {
            fl!("tile-exit-node-gone")
        }
        _ => now.summary(),
    }
}

fn line(now: &Snapshot) -> String {
    let phase = now.phase();
    json!({
        "state": phase.name(),
        "on": phase.is_on(),
        "title": "Tailscale",
        "detail": detail(now),
        "needs_app": !phase.can_toggle(),
    })
    .to_string()
}

fn print(line: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{line}")?;
    out.flush()
}

/// Ends when the reader of a pipe is gone. Without this the program would notice only at the next change.
async fn reader_gone() {
    // SAFETY: Nothing in this program closes the standard output, and its number does not change.
    let out = unsafe { AsyncFd::register_with_interest(io::stdout(), Interest::ERROR) };
    if let Ok(out) = out {
        _ = out.ready(Interest::ERROR).await;
    } else {
        std::future::pending::<()>().await;
    }
}

async fn status(watch: bool) -> ExitCode {
    let (sender, mut snapshots) = futures::channel::mpsc::channel::<Snapshot>(1);
    let print_all = async {
        let mut last = String::new();
        while let Some(now) = snapshots.next().await {
            // The name of a new exit node comes a moment later.
            let nameless = !now.prefs.exit_node_id.is_empty() && now.exit_node().is_none();
            let waits = now.phase() == Phase::Connected && now.outdated && nameless;
            if now.phase() == Phase::Unknown || waits {
                continue;
            }
            let line = line(&now);
            if line == last {
                continue;
            }
            if print(&line).is_err() || !watch {
                break;
            }
            last = line;
        }
    };
    tokio::select! {
        () = follow(Detail::Brief, sender) => {}
        () = print_all => {}
        () = reader_gone(), if watch => {}
    }
    ExitCode::SUCCESS
}

async fn toggle() -> ExitCode {
    let (sender, mut snapshots) = futures::channel::mpsc::channel::<Snapshot>(1);
    let first = async {
        tokio::select! {
            () = follow(Detail::Brief, sender) => None,
            first = snapshots.next() => first,
        }
    };
    let Ok(Some(now)) = timeout(Duration::from_secs(5), first).await else {
        return ExitCode::from(NEEDS_WINDOW);
    };
    let phase = now.phase();
    if phase.can_toggle() && api::edit(Edit::WantRunning(!phase.is_on())).await.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(NEEDS_WINDOW)
    }
}

pub fn run(arguments: &[&str]) -> ExitCode {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let Ok(runtime) = runtime else {
        return ExitCode::FAILURE;
    };
    match arguments {
        ["status"] => runtime.block_on(status(false)),
        ["status", "--watch"] => runtime.block_on(status(true)),
        ["toggle"] => runtime.block_on(toggle()),
        ["--help" | "-h"] => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::FAILURE
        }
    }
}
