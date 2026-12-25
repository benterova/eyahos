// SPDX-License-Identifier: GPL-3.0-only

//! Starts other programs.

use std::io;
use std::process::Stdio;
use tokio::process::Command;

/// The helper that makes this user the operator. polkit asks for the password.
const OPERATOR: &str = "/usr/libexec/cosmic-ext-tablet-tailscale-operator";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grant {
    Done,
    /// The person has closed the question.
    Dismissed,
    Failed,
}

pub async fn become_operator() -> Grant {
    let result = Command::new("pkexec")
        .arg(OPERATOR)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await;
    match result.ok().and_then(|status| status.code()) {
        Some(0) => Grant::Done,
        Some(126) => Grant::Dismissed,
        _ => Grant::Failed,
    }
}

/// Keeps the terminal open if the connection fails, so that the reason can be read.
const SSH: &str = r#"ssh -l "$1" -- "$2" || { printf '\n%s ' "$3"; read -r _; }"#;

/// Starts a program that outlives this one. `token` lets its window come to the front.
fn spawn(mut command: Command, token: Option<String>) -> io::Result<()> {
    if let Some(token) = token {
        command.env("XDG_ACTIVATION_TOKEN", token);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    // Without this it would stay in the process table after its end.
    tokio::spawn(async move { child.wait().await });
    Ok(())
}

pub fn browser(url: &str, token: Option<String>) -> io::Result<()> {
    let mut command = Command::new("xdg-open");
    command.arg(url);
    spawn(command, token)
}

pub fn is_user_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// `user` and `target` are checked by the caller and never become part of a script.
pub fn ssh(user: &str, target: &str, hint: &str, token: Option<String>) -> io::Result<()> {
    let mut command = Command::new("cosmic-term");
    command.args(["--", "sh", "-c", SSH, "sh", user, target, hint]);
    spawn(command, token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_names() {
        assert!(is_user_name("ben"));
        assert!(is_user_name("_apt"));
        assert!(!is_user_name(""));
        assert!(!is_user_name("-oProxyCommand=x"));
        assert!(!is_user_name("a b"));
        assert!(!is_user_name("a;b"));
    }
}
