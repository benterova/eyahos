// SPDX-License-Identifier: GPL-3.0-only

//! A client for the LocalAPI of tailscaled: HTTP on a Unix socket.
//!
//! Requests use HTTP/1.0. The server then sends every body as it is and closes the connection at its end, streams
//! included, so no HTTP library is needed. Nothing in here logs, because answers hold names, addresses and login links.

use crate::types::{ExitNodeSuggestion, Notify, Ping, Profile, Status, WaitingFile};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::fmt;
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::time::timeout;

const SOCKET: &str = "/run/tailscale/tailscaled.sock";
/// Another path for the socket, for tests
const SOCKET_ENV: &str = "TABLET_TAILSCALE_SOCKET";
/// Switching accounts and signing out wait for the server of Tailscale
const PATIENCE: Duration = Duration::from_secs(30);
/// The largest answer that is kept in memory. The state of a network with thousands of devices has a few megabytes.
const MAX_BODY: u64 = 64 << 20;
const MAX_HEAD: u64 = 64 << 10;

/// Everything but the unreserved characters of RFC 3986
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Nothing listens on the socket
    NotRunning,
    /// Changes are only for root and the operator
    Denied,
    /// It took too long
    Timeout,
    /// What tailscaled says, or a problem with the connection
    Failed(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRunning => f.write_str("tailscaled is not running"),
            Self::Denied => f.write_str("access denied"),
            Self::Timeout => f.write_str("no answer"),
            Self::Failed(text) => f.write_str(text),
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub fn socket_path() -> PathBuf {
    std::env::var_os(SOCKET_ENV)
        .filter(|path| !path.is_empty())
        .map_or_else(|| SOCKET.into(), PathBuf::from)
}

pub fn segment(text: &str) -> String {
    utf8_percent_encode(text, SEGMENT).to_string()
}

async fn connect() -> Result<UnixStream> {
    UnixStream::connect(socket_path())
        .await
        .map_err(|error| match error.kind() {
            ErrorKind::NotFound | ErrorKind::ConnectionRefused => Error::NotRunning,
            ErrorKind::PermissionDenied => Error::Denied,
            _ => error.into(),
        })
}

/// An answer whose body has not been read yet. The request ends when this is dropped.
pub struct Response {
    status: u16,
    pub length: Option<u64>,
    pub body: BufReader<UnixStream>,
}

/// The status and the length of the body
fn parse_head(head: &str) -> Option<(u16, Option<u64>)> {
    let mut lines = head.lines();
    let status = lines.next()?.split(' ').nth(1)?.parse().ok()?;
    let length = lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse().ok());
    Some((status, length))
}

/// The message in an answer that reports an error: JSON with one field, or plain text
fn error_text(body: &str) -> String {
    #[derive(serde::Deserialize)]
    struct Body {
        #[serde(alias = "Error")]
        error: String,
    }
    serde_json::from_str::<Body>(body).map_or_else(|_| body.trim().to_owned(), |body| body.error)
}

impl Response {
    async fn read(stream: UnixStream) -> Result<Self> {
        let mut body = BufReader::new(stream);
        let mut head = String::new();
        loop {
            let read = (&mut body).take(MAX_HEAD).read_line(&mut head).await?;
            if read == 0 || head.len() as u64 > MAX_HEAD {
                return Err(Error::Failed("the connection was closed".into()));
            }
            if head.ends_with("\r\n\r\n") || head.ends_with("\n\n") {
                break;
            }
        }
        let (status, length) =
            parse_head(&head).ok_or_else(|| Error::Failed("not an HTTP answer".into()))?;
        Ok(Self {
            status,
            length,
            body,
        })
    }

    async fn text(&mut self) -> Result<Vec<u8>> {
        let mut text = Vec::new();
        let limit = self.length.unwrap_or(MAX_BODY).min(MAX_BODY);
        (&mut self.body).take(limit).read_to_end(&mut text).await?;
        Ok(text)
    }

    async fn check(mut self) -> Result<Self> {
        match self.status {
            200..300 => Ok(self),
            403 => Err(Error::Denied),
            status => {
                let text = error_text(&String::from_utf8_lossy(&self.text().await?));
                Err(Error::Failed(if text.is_empty() {
                    format!("HTTP {status}")
                } else {
                    text
                }))
            }
        }
    }
}

fn head(method: &str, path: &str, length: Option<u64>) -> String {
    let mut head =
        format!("{method} /localapi/v0/{path} HTTP/1.0\r\nHost: local-tailscaled.sock\r\n");
    if let Some(length) = length {
        head += &format!("Content-Length: {length}\r\n");
    }
    head + "\r\n"
}

/// Sends a request and returns as soon as the answer begins.
async fn open(method: &str, path: &str, body: &[u8]) -> Result<Response> {
    let mut stream = connect().await?;
    let length = (method != "GET").then_some(body.len() as u64);
    let mut request = head(method, path, length).into_bytes();
    request.extend_from_slice(body);
    stream.write_all(&request).await?;
    Response::read(stream).await?.check().await
}

async fn call(method: &str, path: &str, body: &[u8]) -> Result<Vec<u8>> {
    timeout(PATIENCE, async {
        open(method, path, body).await?.text().await
    })
    .await
    .map_err(|_| Error::Timeout)?
}

async fn get<T: DeserializeOwned>(path: &str) -> Result<T> {
    let body = call("GET", path, &[]).await?;
    serde_json::from_slice(&body).map_err(|error| Error::Failed(error.to_string()))
}

async fn post(path: &str) -> Result<()> {
    call("POST", path, &[]).await.map(drop)
}

pub async fn status(peers: bool) -> Result<Status> {
    get(&format!("status?peers={peers}")).await
}

/// One switch or choice in the preferences of tailscaled. There is on purpose nothing here that would expose the tablet:
/// no SSH server, no routes, no Funnel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    WantRunning(bool),
    /// A stable node id, or nothing for no exit node
    ExitNode(Option<String>),
    LanAccess(bool),
    MagicDns(bool),
    AcceptRoutes(bool),
    ShieldsUp(bool),
}

impl Edit {
    /// tailscaled changes only the fields that have a field `…Set` beside them.
    fn body(&self) -> Value {
        match self {
            Self::WantRunning(on) => json!({"WantRunning": on, "WantRunningSet": true}),
            Self::ExitNode(id) => json!({
                "ExitNodeID": id.as_deref().unwrap_or_default(), "ExitNodeIDSet": true,
                "ExitNodeIP": "", "ExitNodeIPSet": true,
            }),
            Self::LanAccess(on) => {
                json!({"ExitNodeAllowLANAccess": on, "ExitNodeAllowLANAccessSet": true})
            }
            Self::MagicDns(on) => json!({"CorpDNS": on, "CorpDNSSet": true}),
            Self::AcceptRoutes(on) => json!({"RouteAll": on, "RouteAllSet": true}),
            Self::ShieldsUp(on) => json!({"ShieldsUp": on, "ShieldsUpSet": true}),
        }
    }
}

pub async fn edit(edit: Edit) -> Result<()> {
    let body = edit.body().to_string();
    call("PATCH", "prefs", body.as_bytes()).await.map(drop)
}

/// Asks for a login link. It arrives through [`watch`].
pub async fn login() -> Result<()> {
    post("login-interactive").await
}

pub async fn logout() -> Result<()> {
    post("logout").await
}

/// One ping that also shows the way it took. It does not need the operator.
pub async fn ping(address: &str) -> Result<Ping> {
    let path = format!("ping?ip={}&size=0&type=disco", segment(address));
    let body = timeout(Duration::from_secs(5), call("POST", &path, &[]))
        .await
        .map_err(|_| Error::Timeout)??;
    let ping: Ping =
        serde_json::from_slice(&body).map_err(|error| Error::Failed(error.to_string()))?;
    if ping.err.is_empty() {
        Ok(ping)
    } else {
        Err(Error::Failed(ping.err))
    }
}

pub async fn suggest_exit_node() -> Result<ExitNodeSuggestion> {
    get("suggest-exit-node").await
}

/// All accounts, and the id of the current one
pub async fn profiles() -> Result<(Vec<Profile>, String)> {
    let profiles: Option<Vec<Profile>> = get("profiles/").await?;
    let current: Profile = get("profiles/current").await?;
    Ok((profiles.unwrap_or_default(), current.id))
}

/// Starts with an empty account and leaves the others as they are. Nobody is its operator yet.
pub async fn add_profile() -> Result<()> {
    call("PUT", "profiles/", &[]).await.map(drop)
}

pub async fn switch_profile(id: &str) -> Result<()> {
    post(&format!("profiles/{}", segment(id))).await
}

pub async fn waiting_files() -> Result<Vec<WaitingFile>> {
    let files: Option<Vec<WaitingFile>> = get("files/").await?;
    Ok(files.unwrap_or_default())
}

pub async fn open_file(name: &str) -> Result<Response> {
    let path = format!("files/{}", segment(name));
    timeout(PATIENCE, open("GET", &path, &[]))
        .await
        .map_err(|_| Error::Timeout)?
}

pub async fn delete_file(name: &str) -> Result<()> {
    let path = format!("files/{}", segment(name));
    call("DELETE", &path, &[]).await.map(drop)
}

/// Sends `size` bytes from `source` to a device. `progress` is told how many have been sent.
pub async fn send_file(
    device: &str,
    name: &str,
    size: u64,
    mut source: impl tokio::io::AsyncRead + Unpin,
    mut progress: impl FnMut(u64),
) -> Result<()> {
    let path = format!("file-put/{}/{}", segment(device), segment(name));
    let mut stream = connect().await?;
    stream
        .write_all(head("PUT", &path, Some(size)).as_bytes())
        .await?;
    let mut buffer = vec![0; 128 << 10];
    let mut sent = 0;
    while sent < size {
        let wanted = usize::try_from(size - sent).map_or(buffer.len(), |x| x.min(buffer.len()));
        let read = source.read(&mut buffer[..wanted]).await?;
        if read == 0 {
            return Err(Error::Failed("the file became shorter".into()));
        }
        if stream.write_all(&buffer[..read]).await.is_err() {
            // tailscaled has stopped reading. Its answer says why.
            break;
        }
        sent += read as u64;
        progress(sent);
    }
    Response::read(stream).await?.check().await.map(drop)
}

/// The messages about changes, one JSON object per line. The connection stays open and quiet while nothing changes.
pub struct Bus {
    body: BufReader<UnixStream>,
    line: Vec<u8>,
}

pub mod mask {
    pub const STATE: u64 = 1 << 1;
    pub const PREFS: u64 = 1 << 2;
    pub const HEALTH: u64 = 1 << 7;
    pub const SUGGESTED_EXIT_NODE: u64 = 1 << 10;
    pub const PEER_PATCHES: u64 = 1 << 15;
}

pub async fn watch(mask: u64) -> Result<Bus> {
    let path = format!("watch-ipn-bus?mask={mask}");
    let response = timeout(PATIENCE, open("GET", &path, &[]))
        .await
        .map_err(|_| Error::Timeout)??;
    Ok(Bus {
        body: response.body,
        line: Vec::new(),
    })
}

impl Bus {
    /// The next message, or nothing when tailscaled has closed the connection. This can be cancelled: what has
    /// arrived of a line is kept.
    pub async fn next(&mut self) -> Option<Notify> {
        loop {
            let read = self.body.read_until(b'\n', &mut self.line).await.ok()?;
            if read == 0 {
                return None;
            }
            if !self.line.ends_with(b"\n") {
                continue;
            }
            let notify = serde_json::from_slice(&self.line);
            // Do not keep the memory of one unusually long line.
            self.line.clear();
            self.line.shrink_to(64 << 10);
            match notify {
                Ok(notify) => return Some(notify),
                // The text of the error could quote the message.
                Err(_) => tracing::warn!("cannot read a message from tailscaled"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heads() {
        let head = "HTTP/1.0 200 OK\r\nContent-Type: text/plain\r\ncontent-length: 12\r\n\r\n";
        assert_eq!(parse_head(head), Some((200, Some(12))));
        assert_eq!(
            parse_head("HTTP/1.1 403 Forbidden\r\n\r\n"),
            Some((403, None))
        );
        assert_eq!(parse_head("nonsense"), None);
    }

    #[test]
    fn errors() {
        assert_eq!(error_text(r#"{"error":"no such node"}"#), "no such node");
        assert_eq!(error_text(r#"{"Error":"bad"}"#), "bad");
        assert_eq!(
            error_text("prefs write access denied\n"),
            "prefs write access denied"
        );
    }

    #[test]
    fn names_cannot_leave_their_segment() {
        assert_eq!(segment("../a b/ü?#.txt"), "..%2Fa%20b%2F%C3%BC%3F%23.txt");
    }

    #[test]
    fn edits_set_only_their_own_field() {
        for (edit, fields) in [
            (Edit::WantRunning(false), 2),
            (Edit::ExitNode(None), 4),
            (Edit::LanAccess(true), 2),
            (Edit::MagicDns(true), 2),
            (Edit::AcceptRoutes(true), 2),
            (Edit::ShieldsUp(true), 2),
        ] {
            let body = edit.body();
            let body = body.as_object().unwrap();
            assert_eq!(body.len(), fields);
            for name in body.keys().filter(|name| !name.ends_with("Set")) {
                assert_eq!(body[&format!("{name}Set")], true);
            }
        }
    }
}
