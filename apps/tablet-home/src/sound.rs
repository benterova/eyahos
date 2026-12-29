// SPDX-License-Identifier: GPL-3.0-only

//! What applications play, and how loud, straight from `PipeWire`.
//!
//! The thread only runs while a volume is set for some application, or while a card with a slider is open. It sleeps
//! until a stream comes, goes or changes its volume.
//!
//! `WirePlumber` remembers volumes too, but under the role of a stream if it has one ("Music"), which several
//! applications share, and it knows nothing of icons. It stays in charge of what it remembers. This program knows the
//! application behind a stream and corrects the volume when the stream appears.

use calloop::channel as events;
use pipewire as pw;
use pw::spa;
use spa::param::ParamType;
use spa::pod::deserialize::PodDeserializer;
use spa::pod::serialize::PodSerializer;
use spa::pod::{Object, Pod, Property, PropertyFlags, Value, ValueArray};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

/// Something that plays.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stream {
    pub id: u32,
    /// Its process, 0 if that cannot be told.
    pub pid: u32,
    /// The program that the stream names. The process number of a sandbox means nothing outside of it.
    pub binary: String,
    pub sandbox: String,
    /// The name under which `WirePlumber` remembers its volume.
    pub key: String,
    pub level: Level,
}

/// From 0 to 1 as the ear hears it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level {
    pub volume: f32,
    pub muted: bool,
}

impl Default for Level {
    fn default() -> Self {
        Self {
            volume: 1.0,
            muted: false,
        }
    }
}

pub enum Request {
    Set(u32, Level),
    Stop,
}

pub struct Sound {
    requests: pw::channel::Sender<Request>,
}

impl Sound {
    /// `streams` gets all that is there, again after every change.
    pub fn start(streams: events::Sender<Vec<Stream>>) -> Option<Self> {
        let (requests, queue) = pw::channel::channel();
        std::thread::Builder::new()
            .name("sound".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                pw::init();
                let mut queue = queue;
                loop {
                    let (back, stopped) = match session(&streams, queue) {
                        Ok(end) => end,
                        Err(err) => {
                            tracing::warn!("PipeWire: {err}");
                            return;
                        }
                    };
                    if stopped {
                        return;
                    }
                    queue = back;
                    // It ended or was restarted.
                    _ = streams.send(Vec::new());
                    std::thread::sleep(Duration::from_secs(3));
                }
            })
            .inspect_err(|err| tracing::error!("cannot start a thread: {err}"))
            .ok()?;
        Some(Self { requests })
    }

    pub fn set(&self, stream: u32, level: Level) {
        _ = self.requests.send(Request::Set(stream, level));
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        _ = self.requests.send(Request::Stop);
    }
}

struct Node {
    proxy: pw::node::Node,
    _listener: pw::node::NodeListener,
    stream: Option<Stream>,
    channels: usize,
    /// The properties and the volume are both known.
    complete: bool,
}

type Nodes = Rc<RefCell<HashMap<u32, Node>>>;
type Queue = pw::channel::Receiver<Request>;

/// Runs until `PipeWire` ends (false) or nobody needs this any more (true).
fn session(streams: &events::Sender<Vec<Stream>>, queue: Queue) -> Result<(Queue, bool), pw::Error> {
    let main = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&main, None)?;
    let Ok(core) = context.connect_rc(None) else {
        return Ok((queue, false));
    };
    let registry = core.get_registry_rc()?;
    let nodes = Nodes::default();
    // The process and the sandbox of everything that is connected.
    let clients: Rc<RefCell<HashMap<u32, (u32, String)>>> = Rc::default();
    let stopped = Rc::new(std::cell::Cell::new(false));

    let tell = {
        let (nodes, streams) = (nodes.clone(), streams.clone());
        Rc::new(move || {
            let nodes = nodes.borrow();
            let mut all: Vec<_> = nodes
                .values()
                .filter(|node| node.complete)
                .filter_map(|node| node.stream.clone())
                .collect();
            all.sort_by_key(|stream| stream.id);
            _ = streams.send(all);
        })
    };

    let attached = queue.attach(main.loop_(), {
        let (main, nodes, stopped) = (main.clone(), nodes.clone(), stopped.clone());
        move |request| match request {
            Request::Stop => {
                stopped.set(true);
                main.quit();
            }
            Request::Set(id, level) => {
                if let Some(node) = nodes.borrow().get(&id)
                    && let Some(bytes) = props(level, node.channels)
                    && let Some(pod) = Pod::from_bytes(&bytes)
                {
                    node.proxy.set_param(ParamType::Props, 0, pod);
                }
            }
        }
    });
    let _core_listener = core
        .add_listener_local()
        .error({
            let main = main.clone();
            move |id, _, _, message| {
                tracing::debug!("PipeWire: {message}");
                if id == 0 {
                    main.quit();
                }
            }
        })
        .register();

    let weak = registry.downgrade();
    let _registry_listener = registry
        .add_listener_local()
        .global({
            let (nodes, clients, tell) = (nodes.clone(), clients.clone(), tell.clone());
            move |global| {
                let get = |key| global.props.and_then(|props| props.get(key));
                if global.type_ == pw::types::ObjectType::Client {
                    let pid = get("pipewire.sec.pid").and_then(|pid| pid.parse().ok());
                    let sandbox = get("pipewire.access.portal.app_id")
                        .or_else(|| get("pipewire.sec.app-id"))
                        .unwrap_or_default();
                    let client = (pid.unwrap_or(0), sandbox.to_owned());
                    clients.borrow_mut().insert(global.id, client);
                    return;
                }
                if global.type_ != pw::types::ObjectType::Node
                    || get("media.class") != Some("Stream/Output/Audio")
                {
                    return;
                }
                let Some(registry) = weak.upgrade() else {
                    return;
                };
                let Ok(proxy) = registry.bind::<pw::node::Node, _>(global) else {
                    return;
                };
                let id = global.id;
                let info = {
                    let (nodes, clients, tell) = (nodes.clone(), clients.clone(), tell.clone());
                    move |info: &pw::node::NodeInfoRef| {
                        let Some(props) = info.props() else { return };
                        let mut nodes = nodes.borrow_mut();
                        let Some(node) = nodes.get_mut(&id).filter(|node| node.stream.is_none())
                        else {
                            return;
                        };
                        let Some(stream) = describe(id, |key| props.get(key), &clients.borrow())
                        else {
                            return;
                        };
                        node.stream = Some(stream);
                        node.proxy.subscribe_params(&[ParamType::Props]);
                        drop(nodes);
                        tell();
                    }
                };
                let param = {
                    let (nodes, tell) = (nodes.clone(), tell.clone());
                    move |_, kind, _, _, pod: Option<&Pod>| {
                        let Some((level, channels)) =
                            pod.filter(|_| kind == ParamType::Props).and_then(read_props)
                        else {
                            return;
                        };
                        let mut nodes = nodes.borrow_mut();
                        let Some(node) = nodes.get_mut(&id) else { return };
                        let Some(stream) = &mut node.stream else {
                            return;
                        };
                        if node.complete && stream.level == level && node.channels == channels {
                            return;
                        }
                        stream.level = level;
                        (node.channels, node.complete) = (channels, true);
                        drop(nodes);
                        tell();
                    }
                };
                let listener = proxy.add_listener_local().info(info).param(param).register();
                let node = Node {
                    proxy,
                    _listener: listener,
                    stream: None,
                    channels: 0,
                    complete: false,
                };
                nodes.borrow_mut().insert(id, node);
            }
        })
        .global_remove({
            let (nodes, clients) = (nodes.clone(), clients);
            move |id| {
                clients.borrow_mut().remove(&id);
                let gone = nodes.borrow_mut().remove(&id);
                if gone.is_some() {
                    tell();
                }
            }
        })
        .register();
    main.run();
    nodes.borrow_mut().clear();
    Ok((attached.deattach(), stopped.get()))
}

/// What the properties of a stream say. `None` for the filters of the sound system itself.
fn describe<'a>(
    id: u32,
    get: impl Fn(&str) -> Option<&'a str>,
    clients: &HashMap<u32, (u32, String)>,
) -> Option<Stream> {
    let client = get("client.id").and_then(|id| id.parse().ok());
    let (pid, sandbox) = client
        .and_then(|id: u32| clients.get(&id).cloned())
        .unwrap_or_default();
    let sandbox = get("pipewire.access.portal.app_id").map_or(sandbox, ToOwned::to_owned);
    let binary = get("application.process.binary").unwrap_or_default();
    // Streams that come through the PulseAudio server name their process themselves.
    let named = get("application.process.id").and_then(|pid| pid.parse().ok());
    let is_filter = get("node.link-group").is_some();
    if is_filter {
        return None;
    }
    Some(Stream {
        id,
        pid: named.unwrap_or(pid),
        binary: binary.to_owned(),
        sandbox,
        key: remembered_as(&get)?,
        level: Level::default(),
    })
}

/// The name that `WirePlumber` 0.5 gives a stream in its `stream-properties` (`formKey` in `state-stream.lua`).
fn remembered_as<'a>(get: &impl Fn(&str) -> Option<&'a str>) -> Option<String> {
    let class = get("media.class")?.trim_start_matches("Stream/");
    let names = [
        "media.role",
        "application.id",
        "application.name",
        "media.name",
        "node.name",
    ];
    names
        .into_iter()
        .find_map(|name| Some(format!("{class}:{name}:{}", get(name)?)))
}

fn read_props(pod: &Pod) -> Option<(Level, usize)> {
    let (_, value) = PodDeserializer::deserialize_any_from(pod.as_bytes()).ok()?;
    let Value::Object(object) = value else {
        return None;
    };
    let mut level = Level::default();
    let mut channels = None;
    for property in object.properties {
        match (property.key, property.value) {
            (spa::sys::SPA_PROP_mute, Value::Bool(muted)) => level.muted = muted,
            (spa::sys::SPA_PROP_channelVolumes, Value::ValueArray(ValueArray::Float(volumes))) => {
                level.volume = volumes.iter().copied().fold(0.0, f32::max).cbrt();
                channels = Some(volumes.len());
            }
            _ => {}
        }
    }
    Some((level, channels.filter(|count| *count > 0)?))
}

fn props(level: Level, channels: usize) -> Option<Vec<u8>> {
    let property = |key, value| Property {
        key,
        flags: PropertyFlags::empty(),
        value,
    };
    let volume = level.volume.clamp(0.0, 1.0).powi(3);
    let object = Object {
        type_: spa::utils::SpaTypes::ObjectParamProps.as_raw(),
        id: ParamType::Props.as_raw(),
        properties: vec![
            property(spa::sys::SPA_PROP_mute, Value::Bool(level.muted)),
            property(
                spa::sys::SPA_PROP_channelVolumes,
                Value::ValueArray(ValueArray::Float(vec![volume; channels])),
            ),
        ],
    };
    let buffer = std::io::Cursor::new(Vec::new());
    PodSerializer::serialize(buffer, &Value::Object(object))
        .ok()
        .map(|(buffer, _)| buffer.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_volume_reads_back_as_it_was_written() {
        for (volume, muted, channels) in [(0.0, true, 1), (0.35, false, 2), (1.0, false, 6)] {
            let bytes = props(Level { volume, muted }, channels).unwrap();
            let (level, count) = read_props(Pod::from_bytes(&bytes).unwrap()).unwrap();
            assert!((level.volume - volume).abs() < 0.001);
            assert_eq!((level.muted, count), (muted, channels));
        }
    }

    #[test]
    fn streams_are_named_as_wireplumber_does() {
        let props = HashMap::from([
            ("media.class", "Stream/Output/Audio"),
            ("application.name", "Spotifast"),
            ("application.process.id", "7"),
            ("client.id", "40"),
        ]);
        let clients = HashMap::from([(40, (751, "org.example.App".to_owned()))]);
        let stream = describe(1, |key| props.get(key).copied(), &clients).unwrap();
        assert_eq!(stream.key, "Output/Audio:application.name:Spotifast");
        assert_eq!((stream.pid, stream.sandbox.as_str()), (7, "org.example.App"));
        let role = |key: &str| (key == "media.role").then_some("Music").or(props.get(key).copied());
        let stream = describe(1, role, &clients).unwrap();
        assert_eq!(stream.key, "Output/Audio:media.role:Music");
    }
}
