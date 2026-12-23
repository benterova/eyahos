// SPDX-License-Identifier: GPL-3.0-only

//! Manage a Tailscale connection on a tablet.
//!
//! `api` talks to tailscaled, `follow` turns its messages into snapshots of the state, `model` says what they mean.
//! `app` and `view` are the window, `cli` is the interface for the tile in the shade.

mod api;
mod app;
mod cli;
mod files;
mod follow;
mod localize;
mod look;
mod model;
mod open;
mod types;
mod view;

use std::process::ExitCode;

fn main() -> ExitCode {
    // Names, addresses and login links are never logged. The toolkit logs only problems unless somebody asks for more.
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
    localize::localize();

    let arguments: Vec<_> = std::env::args().skip(1).collect();
    if !arguments.is_empty() {
        let arguments: Vec<_> = arguments.iter().map(String::as_str).collect();
        return cli::run(&arguments);
    }
    match cosmic::app::run_single_instance::<app::App>(app::settings(), app::Flags) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error}");
            ExitCode::FAILURE
        }
    }
}
