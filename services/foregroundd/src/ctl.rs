//! A small socket for the command line and for a switch in the desktop: one line in, a short text back.
use std::{
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
    },
    time::Duration,
};

const PATH: &str = "/run/foregroundd/control";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    #[default]
    Automatic,
    Saver,
    Performance,
}
impl Mode {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "automatic" | "auto" => Some(Mode::Automatic),
            "saver" => Some(Mode::Saver),
            "performance" => Some(Mode::Performance),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Mode::Automatic => "automatic",
            Mode::Saver => "saver",
            Mode::Performance => "performance",
        }
    }
}

pub fn listen() -> Option<UnixListener> {
    std::env::var_os("RUNTIME_DIRECTORY")?;
    let _ = std::fs::remove_file(PATH);
    let l = UnixListener::bind(PATH).ok()?;
    // Everyone may knock; `accept` only lets the owner of the desktop and root in.
    std::fs::set_permissions(PATH, std::fs::Permissions::from_mode(0o666)).ok()?;
    l.set_nonblocking(true).ok()?;
    Some(l)
}

/// The next request, the connection for the answer, and the process that asks.
pub fn accept(l: &UnixListener, uid: u32) -> Option<(String, UnixStream, u32)> {
    let (mut s, _) = l.accept().ok()?;
    let mut c: libc::ucred = unsafe { std::mem::zeroed() };
    let mut n = size_of::<libc::ucred>() as u32;
    let r = unsafe { libc::getsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut c).cast(), &mut n) };
    if r != 0 || (c.uid != uid && c.uid != 0) {
        return None;
    }
    // A client that says nothing must not hold up the engine.
    s.set_nonblocking(false).ok()?;
    s.set_read_timeout(Some(Duration::from_millis(100))).ok()?;
    s.set_write_timeout(Some(Duration::from_millis(100))).ok()?;
    let mut b = [0u8; 64];
    let k = s.read(&mut b).ok()?;
    Some((String::from_utf8_lossy(&b[..k]).trim().to_string(), s, c.pid as u32))
}

pub fn client(args: &[String]) {
    let ask = || -> std::io::Result<String> {
        let mut s = UnixStream::connect(PATH)?;
        s.write_all(args.join(" ").as_bytes())?;
        let mut t = String::new();
        s.read_to_string(&mut t)?;
        Ok(t)
    };
    match ask() {
        Ok(t) => print!("{t}"),
        Err(e) => {
            eprintln!("foregroundd does not answer: {e}");
            std::process::exit(1)
        }
    }
}
