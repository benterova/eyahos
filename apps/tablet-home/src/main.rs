// SPDX-License-Identifier: GPL-3.0-only

//! The home screen of the tablet edition of COSMIC: a clock, a few large favourites, and an alphabet to reach the rest.

mod anim;
mod apps;
mod canvas;
mod capture;
mod card;
mod config;
mod icons;
mod localize;
mod notices;
mod order;
mod paint;
mod player;
mod prefs;
mod scrub;
mod services;
mod sound;
mod surface;
mod tasks;
mod text;
mod ui;
mod view;
mod watch;
mod wayland;
mod who;

use services::Command;

const USAGE: &str = "\
Home screen for COSMIC on tablets. It keeps running. Started again, it passes one of these on to the running one:

  home     go back to the start view (default)
  apps     open the list of all applications
  search   open the list and search in it";

fn main() {
    let command = match std::env::args().nth(1).as_deref() {
        None => None,
        Some(name) => {
            let Some(command) = Command::parse(name) else {
                println!("{USAGE}");
                return;
            };
            Some(command)
        }
    };
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();
    localize::localize();
    wayland::run(command);
}
