// SPDX-License-Identifier: GPL-3.0-only

//! Follows the recording streams in PipeWire, on a thread of its own that sleeps until something changes.

use crate::streams::{KEYS, Props, Source, Stream};
use futures::channel::mpsc::UnboundedSender;
use pipewire::client::{Client, ClientListener};
use pipewire::node::{Node, NodeListener, NodeState};
use pipewire::registry::{GlobalObject, RegistryRc};
use pipewire::spa::param::ParamType;
use pipewire::spa::param::format::FormatProperties;
use pipewire::spa::pod::{self, Pod, serialize::PodSerializer};
use pipewire::spa::sys::SPA_PROP_mute;
use pipewire::spa::utils::dict::DictRef;
use pipewire::spa::utils::{Id, SpaTypes};
use pipewire::types::ObjectType;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

pub use crate::calls::SetMute;
pub type Control = pipewire::channel::Sender<SetMute>;

#[derive(Clone)]
pub enum Event {
    /// Connected. Requests to mute go here.
    Ready(Control),
    /// All streams that record from a microphone or the screen now. Sent when that changes.
    Streams(Vec<Stream>),
}

impl std::fmt::Debug for Event {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ready(_) => f.write_str("Ready"),
            Self::Streams(streams) => f.debug_tuple("Streams").field(streams).finish(),
        }
    }
}

const RETRY_MIN: Duration = Duration::from_secs(2);
const RETRY_MAX: Duration = Duration::from_secs(60);

/// Runs until the receiver of the events is gone.
pub fn run(events: UnboundedSender<Event>) {
    let mut wait = RETRY_MIN;
    while !events.is_closed() {
        match connect(&events) {
            // It worked and was lost, so PipeWire probably restarts.
            Ok(()) => wait = RETRY_MIN,
            Err(err) => {
                tracing::warn!("PipeWire: {err}");
                wait = (wait * 2).min(RETRY_MAX);
            }
        }
        _ = events.unbounded_send(Event::Streams(Vec::new()));
        std::thread::sleep(wait);
    }
}

/// A node that records.
struct Recorder {
    // Dropped before the node it listens to.
    _listener: NodeListener,
    node: Node,
    props: Props,
    running: bool,
    muted: bool,
}

struct Owner {
    _listener: ClientListener,
    _client: Client,
    props: Props,
}

struct Other {
    class: String,
    client: Option<u32>,
}

struct Link {
    from: u32,
    to: u32,
}

struct State {
    events: UnboundedSender<Event>,
    recorders: HashMap<u32, Recorder>,
    owners: HashMap<u32, Owner>,
    others: HashMap<u32, Other>,
    links: HashMap<u32, Link>,
    last: Vec<Stream>,
}

fn connect(events: &UnboundedSender<Event>) -> Result<(), pipewire::Error> {
    let main_loop = pipewire::main_loop::MainLoopRc::new(None)?;
    let context = pipewire::context::ContextRc::new(&main_loop, None)?;
    let core = context.connect_rc(None)?;

    let weak_loop = main_loop.downgrade();
    let _core_listener = core
        .add_listener_local()
        .error(move |id, _seq, res, message| {
            const BROKEN_PIPE: i32 = -32;
            if id == 0
                && res == BROKEN_PIPE
                && let Some(main_loop) = weak_loop.upgrade()
            {
                main_loop.quit();
            } else {
                tracing::debug!("PipeWire object {id}: {message}");
            }
        })
        .register();

    let state = Rc::new(RefCell::new(State {
        events: events.clone(),
        recorders: HashMap::new(),
        owners: HashMap::new(),
        others: HashMap::new(),
        links: HashMap::new(),
        last: Vec::new(),
    }));

    let (sender, receiver) = pipewire::channel::channel();
    let _requests = receiver.attach(main_loop.loop_(), {
        let state = state.clone();
        move |request| state.borrow().set_mute(request)
    });
    _ = events.unbounded_send(Event::Ready(sender));

    let registry = core.get_registry_rc()?;
    let weak_registry = registry.downgrade();
    let _registry_listener = registry
        .add_listener_local()
        .global({
            let state = state.clone();
            move |object| {
                if let Some(registry) = weak_registry.upgrade() {
                    add(&registry, object, &state);
                }
            }
        })
        .global_remove({
            let state = state.clone();
            move |id| state.borrow_mut().remove(id)
        })
        .register();

    main_loop.run();
    Ok(())
}

fn keep(props: &DictRef) -> Props {
    props
        .iter()
        .filter(|(key, _)| KEYS.contains(key))
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect()
}

fn add(registry: &RegistryRc, object: &GlobalObject<&DictRef>, state: &Rc<RefCell<State>>) {
    let Some(props) = object.props else { return };
    let number = |key: &str| props.get(key).and_then(|value| value.parse::<u32>().ok());
    match object.type_ {
        ObjectType::Node => match props.get("media.class") {
            Some("Stream/Input/Audio" | "Stream/Input/Video") => {
                add_recorder(registry, object, state);
            }
            class => {
                let other = Other {
                    class: class.unwrap_or_default().to_owned(),
                    client: number("client.id"),
                };
                state.borrow_mut().others.insert(object.id, other);
            }
        },
        ObjectType::Client => add_owner(registry, object, state),
        ObjectType::Link => {
            if let Some((from, to)) = number("link.output.node").zip(number("link.input.node")) {
                let mut state = state.borrow_mut();
                state.links.insert(object.id, Link { from, to });
                if state.recorders.contains_key(&to) {
                    state.report();
                }
            }
        }
        _ => {}
    }
}

fn add_recorder(
    registry: &RegistryRc,
    object: &GlobalObject<&DictRef>,
    state: &Rc<RefCell<State>>,
) {
    let Ok(node) = registry.bind::<Node, _>(object) else {
        return;
    };
    let id = object.id;
    let listener = node
        .add_listener_local()
        .info({
            let state = Rc::downgrade(state);
            move |info| {
                let Some(state) = state.upgrade() else { return };
                let mut state = state.borrow_mut();
                if let Some(recorder) = state.recorders.get_mut(&id) {
                    recorder.running = matches!(info.state(), NodeState::Running);
                    if let Some(props) = info.props() {
                        recorder.props.extend(keep(props));
                    }
                    state.report();
                }
            }
        })
        .param({
            let state = Rc::downgrade(state);
            move |_seq, _type, _index, _next, pod| {
                let Some(muted) = pod.and_then(muted) else {
                    return;
                };
                let Some(state) = state.upgrade() else { return };
                let mut state = state.borrow_mut();
                if let Some(recorder) = state.recorders.get_mut(&id) {
                    recorder.muted = muted;
                    state.report();
                }
            }
        })
        .register();
    // Video streams have no volume, and PipeWire would report an error.
    if object.props.and_then(|props| props.get("media.class")) == Some("Stream/Input/Audio") {
        node.subscribe_params(&[ParamType::Props]);
    }
    let recorder = Recorder {
        _listener: listener,
        node,
        props: object.props.map(keep).unwrap_or_default(),
        running: false,
        muted: false,
    };
    state.borrow_mut().recorders.insert(id, recorder);
}

fn add_owner(registry: &RegistryRc, object: &GlobalObject<&DictRef>, state: &Rc<RefCell<State>>) {
    let Ok(client) = registry.bind::<Client, _>(object) else {
        return;
    };
    let id = object.id;
    let listener = client
        .add_listener_local()
        .info({
            let state = Rc::downgrade(state);
            move |info| {
                let Some((state, props)) = state.upgrade().zip(info.props()) else {
                    return;
                };
                let mut state = state.borrow_mut();
                if let Some(owner) = state.owners.get_mut(&id) {
                    owner.props.extend(keep(props));
                    state.report();
                }
            }
        })
        .register();
    let owner = Owner {
        _listener: listener,
        _client: client,
        props: object.props.map(keep).unwrap_or_default(),
    };
    state.borrow_mut().owners.insert(id, owner);
}

fn muted(pod: &Pod) -> Option<bool> {
    pod.as_object()
        .ok()?
        .find_prop(Id(SPA_PROP_mute))?
        .value()
        .get_bool()
        .ok()
}

impl State {
    fn remove(&mut self, id: u32) {
        self.others.remove(&id);
        self.owners.remove(&id);
        let link = self.links.remove(&id);
        if self.recorders.remove(&id).is_some() || link.is_some() {
            self.report();
        }
    }

    fn streams(&self) -> Vec<Stream> {
        let none = Props::new();
        let owner = |client: Option<u32>| {
            client
                .and_then(|id| self.owners.get(&id))
                .map_or(&none, |owner| &owner.props)
        };
        let source = |id: u32| {
            let other = self.others.get(&id)?;
            let props = owner(other.client);
            let owner = props
                .get("application.process.binary")
                .or_else(|| props.get("application.name"));
            Some(Source {
                class: other.class.clone(),
                owner: owner.cloned().unwrap_or_default(),
            })
        };
        let mut streams: Vec<Stream> = self
            .recorders
            .iter()
            .filter(|(_, recorder)| recorder.running)
            .filter_map(|(&id, recorder)| {
                let client = recorder
                    .props
                    .get("client.id")
                    .and_then(|id| id.parse().ok());
                let sources: Vec<Source> = self
                    .links
                    .values()
                    .filter(|link| link.to == id)
                    .filter_map(|link| source(link.from))
                    .collect();
                Stream::new(id, &recorder.props, owner(client), &sources, recorder.muted)
            })
            .collect();
        streams.sort_by_key(|stream| stream.id);
        streams
    }

    /// The application is only woken up if a stream that matters to it changed.
    fn report(&mut self) {
        let streams = self.streams();
        if streams != self.last {
            self.last.clone_from(&streams);
            _ = self.events.unbounded_send(Event::Streams(streams));
        }
    }

    fn set_mute(&self, SetMute { stream, muted }: SetMute) {
        let Some(recorder) = self.recorders.get(&stream) else {
            return;
        };
        let props = pod::Value::Object(pod::object!(
            SpaTypes::ObjectParamProps,
            ParamType::Props,
            pod::property!(FormatProperties(SPA_PROP_mute), Bool, muted),
        ));
        let bytes = PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &props);
        if let Ok((bytes, _)) = bytes
            && let Some(pod) = Pod::from_bytes(bytes.get_ref())
        {
            recorder.node.set_param(ParamType::Props, 0, pod);
        }
    }
}
