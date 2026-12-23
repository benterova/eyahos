// SPDX-License-Identifier: GPL-3.0-only

//! Lets the person who asks through pkexec manage Tailscale: it runs `tailscale set --operator=<their name>` and nothing else.
//!
//! It runs as root, so it takes no arguments, uses nothing from the environment except the user id that pkexec sets, and has no
//! other task. polkit decides who may start it; see `data/polkit`.

use std::ffi::{CStr, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode};

const TAILSCALE: &str = "/usr/bin/tailscale";

/// The user id as pkexec writes it: digits only. Root needs no permission.
fn parse(id: &str) -> Option<u32> {
    if !id.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    id.parse().ok().filter(|id| *id != 0)
}

fn user_name(id: u32) -> Option<Vec<u8>> {
    // SAFETY: This program has one thread. The entry is copied before anything else can change it.
    let name = unsafe {
        let entry = libc::getpwuid(id);
        if entry.is_null() || (*entry).pw_name.is_null() {
            return None;
        }
        CStr::from_ptr((*entry).pw_name).to_bytes().to_vec()
    };
    (!name.is_empty()).then_some(name)
}

fn main() -> ExitCode {
    let fail = |reason: &str| {
        eprintln!("{reason}");
        ExitCode::FAILURE
    };
    if std::env::args_os().len() != 1 {
        return fail("this program takes no arguments");
    }
    // SAFETY: It only reads a number of this process.
    if unsafe { libc::geteuid() } != 0 {
        return fail("this program must be started with pkexec");
    }
    let id = std::env::var("PKEXEC_UID").ok();
    let Some(name) = id.as_deref().and_then(parse).and_then(user_name) else {
        return fail("the calling user is not known");
    };
    let mut option = b"--operator=".to_vec();
    option.extend(name);
    let error = Command::new(TAILSCALE)
        .arg("set")
        .arg(OsStr::from_bytes(&option))
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .current_dir("/")
        .exec();
    fail(&format!("{TAILSCALE}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn user_ids() {
        assert_eq!(parse("1000"), Some(1000));
        for bad in [
            "",
            "0",
            "00",
            "-1",
            "+1000",
            " 1000",
            "1000x",
            "4294967296",
            "ben",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
}
