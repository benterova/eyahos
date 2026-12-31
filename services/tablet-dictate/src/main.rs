//! Voice typing, entirely on the tablet.
mod audio;
mod capture;
mod client;
mod daemon;
mod engine;
#[allow(non_camel_case_types, non_snake_case, dead_code)]
mod ffi;
mod media;
mod sherpa;
mod spool;
mod worker;

use std::{
    io::Write,
    path::Path,
    process::{Command, ExitCode, Stdio},
};

const USAGE: &str = "Usage: tablet-dictate            start to record, or stop and type the text
       tablet-dictate start      record until the next command
       tablet-dictate stop       print the text
       tablet-dictate cancel     forget it
       tablet-dictate --file F [--times]
       tablet-dictate microphone [headset|built-in|switch]   which one may be used
       tablet-dictate talk [--left]   for the on-screen keyboard, see src/client.rs
DICTATE_MODEL=large uses the bigger, slower model with --file.";

/// Show a short message
fn notify(text: &str) {
    _ = Command::new("notify-send").args(["-a", "Voice typing", "-t", "2500", text]).stderr(Stdio::null()).status();
    eprintln!("{text}");
}

fn copy(text: &str) {
    let child = Command::new("wl-copy").stdin(Stdio::piped()).spawn();
    if let Ok(mut child) = child {
        _ = child.stdin.take().map(|mut input| input.write_all(text.as_bytes()));
        _ = child.wait();
    }
}

/// For the entry in the menu: the first run starts and the second one types
fn toggle() -> bool {
    match client::stop() {
        None => {
            let started = client::start();
            notify(if started { "Listening. Run again to stop." } else { "No microphone available" });
            started
        }
        Some(text) if text.is_empty() => {
            notify("No speech heard");
            false
        }
        Some(text) => {
            copy(&text);
            let typed = Command::new("wtype").args(["--", &format!("{text} ")]).stderr(Stdio::null()).status();
            if !typed.is_ok_and(|status| status.success()) {
                notify("Copied. Paste to insert it.");
            }
            true
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        [] => Ok(toggle()),
        ["start"] => Ok(client::start()),
        ["cancel"] => Ok(client::cancel()),
        ["stop"] => Ok(client::stop().is_some_and(|text| {
            println!("{text}");
            !text.is_empty()
        })),
        ["talk"] => Ok({
            client::talk(false);
            true
        }),
        // Nothing is started if nothing is left
        ["talk", "--left"] => Ok(client::is_left() && {
            client::talk(true);
            true
        }),
        ["--file", file] => worker::file(Path::new(file), false).map(|()| true),
        ["--file", file, "--times"] => worker::file(Path::new(file), true).map(|()| true),
        ["microphone"] => Ok({
            println!("{}", if audio::may_use_headset() { "headset" } else { "built-in" });
            true
        }),
        ["microphone", which @ ("headset" | "built-in" | "switch")] => {
            let headset = which == "headset" || which == "switch" && !audio::may_use_headset();
            audio::set_headset(headset).map_err(|e| e.to_string()).map(|()| {
                notify(if headset { "Uses a headset's microphone when one is connected" } else { "Always uses the tablet's microphone" });
                true
            })
        }
        ["serve"] => daemon::run().map(|()| true),
        ["worker"] => worker::run().map(|()| true),
        _ => Err(USAGE.to_string()),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::from(2)
        }
    }
}
