// SPDX-License-Identifier: GPL-3.0-only

//! Volume of the default output, from the audio service in cosmic-settings-daemon. Only followed while the popup is open.

use cosmic::iced::{Subscription, stream};
use cosmic_settings_audio_client::{self as audio, CosmicAudioProxy};
use futures::channel::mpsc;
use futures::{SinkExt, StreamExt, future};
use std::collections::HashMap;
use tokio::sync::watch;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Volume {
    pub level: u32,
    pub muted: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum Request {
    Set(u32),
    ToggleMute,
}

/// A watch channel keeps only the newest request, so a fast drag cannot queue up behind a slow service.
pub type Control = watch::Sender<Option<Request>>;

#[derive(Clone, Debug)]
pub enum Event {
    Ready(Control),
    Changed(Option<Volume>),
}

pub fn follow() -> Subscription<Event> {
    Subscription::run(|| {
        stream::channel(8, |mut output: mpsc::Sender<Event>| async move {
            if let Err(err) = run(&mut output).await {
                tracing::warn!("audio service: {err:?}");
            }
            _ = output.send(Event::Changed(None)).await;
        })
    })
}

async fn run(output: &mut mpsc::Sender<Event>) -> audio::zlink::Result<()> {
    let Ok(events) = audio::connect().await?.recv_events().await? else {
        return Ok(());
    };
    let mut events = std::pin::pin!(events);

    let (sender, mut requests) = watch::channel(None);
    let mut control = audio::connect().await?;
    _ = output.send(Event::Ready(sender)).await;
    let control = async move {
        while requests.changed().await.is_ok() {
            let request = *requests.borrow_and_update();
            _ = match request {
                Some(Request::Set(level)) => control.conn.set_sink_volume(level).await.map(drop),
                Some(Request::ToggleMute) => control.conn.sink_mute_toggle().await.map(drop),
                None => Ok(()),
            };
        }
    };

    let follow = async {
        let mut nodes: HashMap<u32, Volume> = HashMap::new();
        let mut default = None;
        let mut last = None;
        while let Some(event) = events.next().await {
            match event {
                Ok(audio::Event::DefaultSink(id)) => default = Some(id),
                Ok(audio::Event::NodeVolume(id, level, _)) => {
                    nodes.entry(id).or_default().level = level;
                }
                Ok(audio::Event::NodeMute(id, muted)) => nodes.entry(id).or_default().muted = muted,
                Ok(audio::Event::RemoveNode(id)) => _ = nodes.remove(&id),
                _ => continue,
            }
            let now = default.and_then(|id| nodes.get(&id)).copied();
            if now != last {
                last = now;
                _ = output.send(Event::Changed(now)).await;
            }
        }
    };
    future::select(std::pin::pin!(control), std::pin::pin!(follow)).await;
    Ok(())
}
