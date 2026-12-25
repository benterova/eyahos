// SPDX-License-Identifier: GPL-3.0-only

//! The list of notifications.
//!
//! cosmic-notifications sends new notifications only to applets. Each applet has a private socket, which cosmic-panel
//! asks the daemon for and passes on as a file descriptor in `COSMIC_NOTIFICATIONS`. The daemon does not replay old
//! notifications, so the applet has to run from the start of the session and keep the list. The shade gets the list by
//! being such an applet: the desktop entry in `data` starts it with `--panel`. The protocol below is that of
//! cosmic-applet-notifications, where it is private.

use cosmic::iced::futures::{SinkExt, StreamExt, channel::mpsc, future, stream::select};
use cosmic::iced::{Subscription, stream};
use cosmic::widget;
use cosmic_notifications_util::{ActionId, Hint, Image, Notification, markup::html_to_spans};
use rustix::io::{FdFlags, fcntl_setfd};
use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::ops::Deref;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::Mutex;
use zbus::{Connection, MatchRule, MessageStream, connection, proxy};

const FD_VARIABLE: &str = "COSMIC_NOTIFICATIONS";
const KEEP: usize = 100;
/// Raw images above this size are dropped: one 512x512 image already takes a megabyte for as long as it is listed.
const MAX_IMAGE_BYTES: usize = 256 * 256 * 4;

static SOCKET: Mutex<Option<OwnedFd>> = Mutex::new(None);

/// Takes the socket from the environment, so that programs started by the shade do not inherit it.
///
/// # Safety
/// Call this before other threads exist, and only once.
pub unsafe fn take_socket() {
    let Some(fd) = std::env::var(FD_VARIABLE)
        .ok()
        .and_then(|fd| fd.parse::<RawFd>().ok())
    else {
        return;
    };
    // SAFETY: The panel passes this descriptor to us and nothing else in this process knows of it.
    let fd = unsafe {
        std::env::remove_var(FD_VARIABLE);
        OwnedFd::from_raw_fd(fd)
    };
    if fcntl_setfd(&fd, FdFlags::CLOEXEC).is_ok() {
        *SOCKET.lock().unwrap() = Some(fd);
    } else {
        // Not an open descriptor, so do not close it either.
        std::mem::forget(fd);
    }
}

#[derive(Debug, Clone)]
pub enum Event {
    Connected(NotificationsAppletProxy<'static>),
    Disconnected,
    New(Box<Notification>),
    Closed(u32),
}

#[proxy(
    default_service = "com.system76.NotificationsApplet",
    interface = "com.system76.NotificationsApplet",
    default_path = "/com/system76/NotificationsApplet"
)]
pub trait NotificationsApplet {
    #[zbus(signal)]
    fn notify(
        &self,
        app_name: &str,
        id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: Vec<&str>,
        hints: HashMap<&str, zbus::Variant<'_>>,
        expire_timeout: i32,
    ) -> zbus::Result<()>;

    fn invoke_action(&self, id: u32, action: String) -> zbus::Result<()>;
}

/// Runs for as long as the shade does, but only wakes up when a notification arrives or is closed.
pub fn subscription() -> Subscription<Event> {
    Subscription::run(|| {
        stream::channel(16, |mut output: mpsc::Sender<Event>| async move {
            let socket = SOCKET.lock().unwrap().take();
            if let Some(socket) = socket {
                if let Err(err) = follow(socket, &mut output).await {
                    tracing::error!("notifications: {err}");
                }
                _ = output.send(Event::Disconnected).await;
            }
            future::pending().await
        })
    })
}

enum Signal {
    New(Notify),
    Closed(u32),
}

async fn follow(socket: OwnedFd, output: &mut mpsc::Sender<Event>) -> zbus::Result<()> {
    let socket = UnixStream::from(socket);
    socket.set_nonblocking(true)?;
    let applet = connection::Builder::unix_stream(socket)
        .p2p()
        .build()
        .await?;
    let proxy = NotificationsAppletProxy::new(&applet).await?;
    let new = proxy
        .receive_notify()
        .await?
        .map(|signal| Some(Signal::New(signal)));

    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.Notifications")
        .member("NotificationClosed")
        .build()?;
    let session = Connection::session().await?;
    let closed = MessageStream::for_match_rule(rule, &session, NonZeroUsize::new(16))
        .await?
        .map(|message| {
            let (id, _reason) = message.ok()?.body().deserialize::<(u32, u32)>().ok()?;
            Some(Signal::Closed(id))
        });

    _ = output.send(Event::Connected(proxy)).await;
    // The end of the applet connection means that the daemon is gone.
    let new = new
        .map(Some)
        .chain(cosmic::iced::futures::stream::iter([None]));
    let mut signals = select(new, closed.map(Some));
    while let Some(Some(signal)) = signals.next().await {
        let event = match signal {
            Some(Signal::New(signal)) => {
                let Ok(args) = signal.args() else { continue };
                let mut notification = Notification::new(
                    args.app_name,
                    args.id,
                    args.app_icon,
                    args.summary,
                    args.body,
                    args.actions,
                    args.hints,
                    args.expire_timeout,
                );
                notification.hints.retain(|hint| {
                    !matches!(hint, Hint::Image(Image::Data { data, .. }) if data.len() > MAX_IMAGE_BYTES)
                });
                Event::New(Box::new(notification))
            }
            Some(Signal::Closed(id)) => Event::Closed(id),
            None => continue,
        };
        _ = output.send(event).await;
    }
    Ok(())
}

/// A notification with what its card shows. The shade rebuilds its view many times a second while a slider moves, so
/// this is made once, when the notification arrives.
pub struct Listed {
    notification: Notification,
    /// The body without its markup.
    pub plain_body: String,
    /// Clones of this share one image, so the renderer decodes it once and does not see it as changed.
    pub icon: Option<widget::Icon>,
}

impl Listed {
    fn new(mut notification: Notification) -> Self {
        let plain_body = html_to_spans(&notification.body)
            .iter()
            .map(|span| &*span.text)
            .collect();
        let icon = crate::view::card_icon(&notification);
        // The icon has its own copy of the pixels, and nothing else reads them.
        notification
            .hints
            .retain(|hint| !matches!(hint, Hint::Image(Image::Data { .. })));
        Self {
            notification,
            plain_body,
            icon,
        }
    }
}

impl Deref for Listed {
    type Target = Notification;

    fn deref(&self) -> &Notification {
        &self.notification
    }
}

/// Adds a notification at the front, or replaces the one with the same id.
pub fn insert(list: &mut Vec<Listed>, notification: Notification) {
    list.retain(|old| old.id != notification.id);
    list.insert(0, Listed::new(notification));
    list.truncate(KEEP);
}

/// The action that a tap on the notification runs.
pub fn default_action(notification: &Notification) -> Option<&ActionId> {
    let actions = &notification.actions;
    actions
        .iter()
        .find(|(id, _)| *id == ActionId::Default)
        .or_else(|| actions.first())
        .map(|(id, _)| id)
}

pub async fn close(ids: Vec<u32>) {
    let result: zbus::Result<()> = async {
        let session = Connection::session().await?;
        for id in ids {
            session
                .call_method(
                    Some("org.freedesktop.Notifications"),
                    "/org/freedesktop/Notifications",
                    Some("org.freedesktop.Notifications"),
                    "CloseNotification",
                    &id,
                )
                .await?;
        }
        Ok(())
    }
    .await;
    if let Err(err) = result {
        tracing::error!("cannot close notifications: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notification(id: u32, body: &str) -> Notification {
        Notification {
            id,
            app_name: String::new(),
            app_icon: String::new(),
            summary: String::new(),
            body: body.into(),
            actions: Vec::new(),
            hints: vec![Hint::Image(Image::Data {
                width: 1,
                height: 1,
                data: vec![0; 4],
            })],
            expire_timeout: 0,
            time: std::time::SystemTime::now(),
        }
    }

    #[test]
    fn prepared_once_on_arrival() {
        let mut list = Vec::new();
        insert(&mut list, notification(1, "<b>old</b>"));
        insert(&mut list, notification(2, "other"));
        insert(&mut list, notification(1, "<b>new</b> text"));
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].plain_body, "new text");
        assert!(list[0].icon.is_some());
        assert!(list[0].image().is_none());
    }
}
