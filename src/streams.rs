// SPDX-License-Identifier: GPL-3.0-only

//! What a recording stream is, and whether it means that a call is on.

use crate::config::Config;
use std::collections::HashMap;

pub type Props = HashMap<String, String>;

/// The properties of streams and clients that are looked at. The others are not kept.
pub const KEYS: &[&str] = &[
    "application.id",
    "application.name",
    "application.process.binary",
    "application.process.id",
    "client.id",
    "media.class",
    "media.name",
    "node.link-group",
    "node.name",
    "pipewire.access.portal.app_id",
    "pipewire.sec.pid",
    "resample.peaks",
    "stream.capture.sink",
    "stream.monitor",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Microphone,
    Screen,
}

/// The other end of a link: the node that a stream records from.
#[derive(Clone, Debug, Default)]
pub struct Source {
    pub class: String,
    /// The program that offers the node. Only the portal matters.
    pub owner: String,
}

/// A stream that an application records with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stream {
    pub id: u32,
    pub kind: Kind,
    pub muted: bool,
    pub node_name: String,
    pub app_name: String,
    pub binary: String,
    /// The Flatpak application. Its process id is only valid inside its sandbox.
    pub portal_app: String,
    pub pid: Option<u32>,
}

impl Stream {
    /// Returns nothing if the stream does not record from a microphone or from the screen, whoever owns it.
    ///
    /// `node` and `client` are the properties of the stream and of its connection to PipeWire.
    pub fn new(
        id: u32,
        node: &Props,
        client: &Props,
        sources: &[Source],
        muted: bool,
    ) -> Option<Self> {
        let get = |key: &str| {
            node.get(key)
                .or_else(|| client.get(key))
                .filter(|value| !value.is_empty())
        };
        let text = |key: &str| get(key).cloned().unwrap_or_default();
        let is = |key: &str| get(key).is_some_and(|value| value == "true" || value == "1");

        let kind = match node.get("media.class")?.as_str() {
            "Stream/Input/Audio" => Kind::Microphone,
            "Stream/Input/Video" => Kind::Screen,
            _ => return None,
        };
        let counts = match kind {
            Kind::Microphone => {
                let from_output = !sources.is_empty()
                    && sources.iter().all(|source| {
                        source.class.starts_with("Audio/Sink")
                            || source.class.starts_with("Stream/Output")
                    });
                let monitor = is("stream.capture.sink") || is("stream.monitor") || from_output;
                let meter = is("resample.peaks") || text("media.name") == "Peak detect";
                // Filters, loopbacks and echo cancellation join their two sides in a link group.
                let filter = node.contains_key("node.link-group");
                !monitor && !meter && !filter
            }
            // Without the portal on the other end it is a camera.
            Kind::Screen => sources
                .iter()
                .any(|source| source.owner.starts_with("xdg-desktop-portal")),
        };
        counts.then(|| Self {
            id,
            kind,
            muted,
            node_name: text("node.name"),
            app_name: plain_name(&text("application.name")).to_owned(),
            binary: text("application.process.binary"),
            portal_app: text("pipewire.access.portal.app_id"),
            pid: get("application.process.id").and_then(|pid| pid.parse().ok()),
        })
    }

    pub fn counts(&self, config: &Config) -> bool {
        let ignored_app = [
            &self.app_name,
            &self.binary,
            &self.portal_app,
            &self.node_name,
        ]
        .into_iter()
        .any(|name| config.ignored_apps.iter().any(|entry| covers(entry, name)));
        let ignored_node = config
            .ignored_nodes
            .iter()
            .any(|start| self.node_name.starts_with(start.as_str()));
        !ignored_app && !ignored_node
    }
}

/// ALSA programs appear as `PipeWire ALSA [arecord]` or `ALSA plug-in [arecord]`.
fn plain_name(name: &str) -> &str {
    name.strip_suffix(']')
        .and_then(|name| name.rsplit_once('['))
        .map_or(name, |(_, program)| program)
}

/// Whether the name is the entry, or the entry followed by a separator and more.
fn covers(entry: &str, name: &str) -> bool {
    let (entry, name) = (entry.to_lowercase(), name.to_lowercase());
    !entry.is_empty()
        && name
            .strip_prefix(entry.as_str())
            .is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(list: &[(&str, &str)]) -> Props {
        list.iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    fn source(class: &str, owner: &str) -> Source {
        Source {
            class: class.into(),
            owner: owner.into(),
        }
    }

    /// Whether an audio stream with these properties, recording from a source of this class, is a call.
    fn audio(list: &[(&str, &str)], class: &str) -> bool {
        let mut node = props(list);
        node.insert("media.class".into(), "Stream/Input/Audio".into());
        Stream::new(1, &node, &Props::new(), &[source(class, "")], false)
            .is_some_and(|stream| stream.counts(&Config::default()))
    }

    #[test]
    fn microphone_of_an_application_counts() {
        let brave = [
            ("application.name", "Brave input"),
            ("application.process.binary", "brave"),
        ];
        assert!(audio(&brave, "Audio/Source"));
        assert!(audio(&brave, "Audio/Source/Virtual"));
        assert!(audio(
            &[("application.name", "WEBRTC VoiceEngine")],
            "Audio/Source"
        ));
        assert!(audio(
            &[("application.name", "PipeWire ALSA [zoom]")],
            "Audio/Source"
        ));
    }

    #[test]
    fn microphone_counts_before_the_link_is_known() {
        let node = props(&[
            ("media.class", "Stream/Input/Audio"),
            ("application.name", "Discord"),
        ]);
        assert!(Stream::new(1, &node, &Props::new(), &[], false).is_some());
    }

    #[test]
    fn output_monitors_do_not_count() {
        let recorder = ("application.name", "Recorder");
        assert!(!audio(&[recorder], "Audio/Sink"));
        assert!(!audio(&[recorder], "Stream/Output/Audio"));
        assert!(!audio(
            &[recorder, ("stream.capture.sink", "true")],
            "Audio/Source"
        ));
    }

    #[test]
    fn level_meters_do_not_count() {
        let meter = ("application.name", "Volume Control");
        assert!(!audio(&[meter, ("resample.peaks", "true")], "Audio/Source"));
        assert!(!audio(
            &[meter, ("media.name", "Peak detect")],
            "Audio/Source"
        ));
    }

    #[test]
    fn microphone_filter_does_not_count() {
        assert!(!audio(&[("node.name", "tablet_mic_input")], "Audio/Source"));
        assert!(!audio(
            &[
                ("node.name", "input.filter-chain-12-3"),
                ("node.link-group", "filter-chain-12-3")
            ],
            "Audio/Source"
        ));
        assert!(!audio(
            &[("application.process.binary", "pipewire")],
            "Audio/Source"
        ));
    }

    #[test]
    fn listed_programs_do_not_count() {
        for name in [
            "tablet-dictate",
            "parakeet",
            "whisper.cpp",
            "Whisper-server",
            "pw-record",
            "arecord",
            "cosmic-settings-daemon",
        ] {
            assert!(!audio(&[("application.name", name)], "Audio/Source"));
            assert!(!audio(
                &[("application.process.binary", name)],
                "Audio/Source"
            ));
        }
        // How ALSA programs call themselves.
        assert!(!audio(
            &[("application.name", "ALSA plug-in [arecord]")],
            "Audio/Source"
        ));
        // Only whole words are covered.
        assert!(audio(&[("application.name", "Whispering")], "Audio/Source"));
    }

    #[test]
    fn list_comes_from_the_settings() {
        let node = props(&[
            ("media.class", "Stream/Input/Audio"),
            ("application.name", "Sound Recorder"),
        ]);
        let stream = Stream::new(1, &node, &Props::new(), &[], false).unwrap();
        let mut config = Config::default();
        assert!(stream.counts(&config));
        config.ignored_apps.push("sound recorder".into());
        assert!(!stream.counts(&config));
    }

    #[test]
    fn only_the_portal_is_a_shared_screen() {
        let node = props(&[
            ("media.class", "Stream/Input/Video"),
            ("application.name", "Chromium"),
        ]);
        let new = |source| Stream::new(1, &node, &Props::new(), &[source], false);
        let shared = new(source("Video/Source", "xdg-desktop-portal-cosmic"));
        assert_eq!(shared.unwrap().kind, Kind::Screen);
        assert!(new(source("Video/Source", "wireplumber")).is_none());
        assert!(Stream::new(1, &node, &Props::new(), &[], false).is_none());
    }

    #[test]
    fn client_fills_what_the_stream_does_not_say() {
        let node = props(&[("media.class", "Stream/Input/Audio")]);
        let client = props(&[
            ("application.process.id", "4711"),
            ("pipewire.access.portal.app_id", "com.discordapp.Discord"),
        ]);
        let stream = Stream::new(1, &node, &client, &[], true).unwrap();
        assert_eq!(stream.pid, Some(4711));
        assert_eq!(stream.portal_app, "com.discordapp.Discord");
        assert!(stream.muted);
    }
}
