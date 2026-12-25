// SPDX-License-Identifier: GPL-3.0-only

//! Panel applet that leads back to a running call.
//!
//! A call is an application that records from the microphone, or shares the screen. `sound` follows the streams in
//! PipeWire, `streams` decides which ones count, `calls` when a call begins and ends, `windows` which window it is.
//! `memory` keeps the microphone off after a reconnect.

mod app;
mod calls;
mod config;
mod localize;
mod memory;
mod pill;
mod process;
mod sound;
mod streams;
mod toplevels;
mod view;
mod volume;
mod windows;

fn main() -> cosmic::iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();
    localize::localize();
    cosmic::applet::run::<app::App>(())
}
