// SPDX-License-Identifier: GPL-3.0-only

//! State and actions of the system services behind the tiles and sliders.
//!
//! The subscriptions here only run while the shade is open. Brightness and battery come from the subscriptions that
//! the COSMIC applets use. The applets' own Wi-Fi and Bluetooth code is private to them and lists networks and
//! devices, so the few properties that the tiles need are read directly.

use cosmic::iced::Subscription;
use cosmic::iced::futures::{SinkExt, StreamExt, channel::mpsc, future, stream::select};
use cosmic::iced::stream;
use cosmic_settings_audio_client::{self as audio, CosmicAudioProxy};
use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::process::Stdio;
use std::time::Duration;
use tokio::sync::{OnceCell, watch};
use zbus::{
    Connection, DynamicType, MatchRule, MessageStream, OwnedObjectPath, OwnedVariant, Variant,
};

const NM: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const BLUEZ: &str = "org.bluez";
const SENSORS: &str = "net.hadess.SensorProxy";
const LOGIND: &str = "org.freedesktop.login1";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// A radio. The inner value is `None` when the machine does not have it or its service does not run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Radio {
    pub on: bool,
    /// Switched off in hardware or firmware, so software cannot turn it on.
    pub blocked: bool,
    /// Name of the connected network or device.
    pub connected: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Event {
    Wifi(Option<Radio>),
    Bluetooth(Option<Radio>),
    MotionSensor(bool),
}

async fn bus() -> Option<Connection> {
    static BUS: OnceCell<Connection> = OnceCell::const_new();
    BUS.get_or_try_init(Connection::system)
        .await
        .inspect_err(|err| tracing::warn!("no system bus: {err}"))
        .ok()
        .cloned()
}

async fn get<T: TryFrom<OwnedVariant>>(
    bus: &Connection,
    service: &str,
    path: &str,
    interface: &str,
    property: &str,
) -> Option<T> {
    let reply = bus
        .call_method(
            Some(service),
            path,
            Some(PROPERTIES),
            "Get",
            &(interface, property),
        )
        .await
        .inspect_err(|err| tracing::debug!("{service} {property}: {err}"))
        .ok()?;
    reply
        .body()
        .deserialize::<OwnedVariant>()
        .ok()?
        .try_into()
        .ok()
}

async fn set(
    bus: &Connection,
    service: &str,
    path: &str,
    interface: &str,
    property: &str,
    value: bool,
) -> bool {
    let body = (interface, property, Variant::from(value));
    call(bus, service, path, PROPERTIES, "Set", &body).await
}

async fn call<B: zbus::export::serde::Serialize + DynamicType>(
    bus: &Connection,
    service: &str,
    path: &str,
    interface: &str,
    method: &str,
    body: &B,
) -> bool {
    bus.call_method(Some(service), path, Some(interface), method, body)
        .await
        .inspect_err(|err| tracing::error!("{service} {method}: {err}"))
        .is_ok()
}

/// Owns `name` on the session bus while the last value sent is true. cosmic-osd shows no popups
/// then: this shade shows the same values. A crash gives the name back by itself.
pub fn announce(bus: Connection, name: &'static str) -> watch::Sender<bool> {
    let (sender, mut open) = watch::channel(false);
    tokio::spawn(async move {
        while open.changed().await.is_ok() {
            let now = *open.borrow_and_update();
            let result = if now {
                bus.request_name(name).await
            } else {
                bus.release_name(name).await.map(drop)
            };
            if let Err(err) = result {
                tracing::error!("{name}: {err}");
            }
        }
    });
    sender
}

/// The sound that cosmic-osd plays when a volume key is pressed.
pub fn play_volume_sound() {
    const SOUND: &str = "sounds/freedesktop/stereo/audio-volume-change.oga";
    let dirs = std::env::var_os("XDG_DATA_DIRS")
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let Some(path) = std::env::split_paths(&dirs)
        .map(|dir| dir.join(SOUND))
        .find(|path| path.is_file())
    else {
        tracing::warn!("{SOUND} is not installed");
        return;
    };
    let player = tokio::process::Command::new("pw-play")
        .args(["--media-role", "Notification"])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match player {
        Ok(mut player) => _ = tokio::spawn(async move { player.wait().await }),
        Err(err) => tracing::warn!("pw-play: {err}"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Service {
    NetworkManager,
    Bluez,
    Sensors,
}

impl Service {
    const fn name(self) -> &'static str {
        match self {
            Self::NetworkManager => NM,
            Self::Bluez => BLUEZ,
            Self::Sensors => SENSORS,
        }
    }

    const fn path(self) -> &'static str {
        match self {
            Self::NetworkManager => NM_PATH,
            Self::Bluez => "/org/bluez",
            Self::Sensors => "/net/hadess/SensorProxy",
        }
    }

    async fn read(self, bus: &Connection) -> Event {
        match self {
            Self::NetworkManager => Event::Wifi(wifi(bus).await),
            Self::Bluez => Event::Bluetooth(bluetooth(bus).await),
            Self::Sensors => Event::MotionSensor(
                get(bus, SENSORS, self.path(), SENSORS, "HasAccelerometer")
                    .await
                    .unwrap_or(false),
            ),
        }
    }

    /// Something of this service changed, or the service started or stopped.
    async fn changes(self, bus: &Connection) -> zbus::Result<impl StreamExt + Unpin + use<>> {
        let properties = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(self.name())
            .path_namespace(self.path())
            .interface(PROPERTIES)
            .build()?;
        let owner = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender("org.freedesktop.DBus")
            .member("NameOwnerChanged")
            .add_arg(self.name())
            .build()?;
        Ok(select(
            MessageStream::for_match_rule(properties, bus, NonZeroUsize::new(16)).await?,
            MessageStream::for_match_rule(owner, bus, NonZeroUsize::new(4)).await?,
        ))
    }
}

fn watch_service(service: Service) -> Subscription<Event> {
    Subscription::run_with(service, |&service| {
        stream::channel(4, move |mut output: mpsc::Sender<Event>| async move {
            let Some(bus) = bus().await else {
                return future::pending().await;
            };
            let mut changes = match service.changes(&bus).await {
                Ok(changes) => changes,
                Err(err) => {
                    tracing::error!("cannot watch {}: {err}", service.name());
                    return future::pending().await;
                }
            };
            loop {
                _ = output.send(service.read(&bus).await).await;
                if changes.next().await.is_none() {
                    return future::pending().await;
                }
                // Changes come in bursts. Read the state once per burst.
                while let Ok(Some(_)) =
                    tokio::time::timeout(Duration::from_millis(60), changes.next()).await
                {
                }
            }
        })
    })
}

pub fn services() -> Subscription<Event> {
    Subscription::batch(
        [Service::NetworkManager, Service::Bluez, Service::Sensors].map(watch_service),
    )
}

async fn wifi(bus: &Connection) -> Option<Radio> {
    const DEVICE_TYPE_WIFI: u32 = 2;
    let on = get(bus, NM, NM_PATH, NM, "WirelessEnabled").await?;

    let devices: Vec<OwnedObjectPath> = get(bus, NM, NM_PATH, NM, "Devices").await?;
    let mut present = false;
    for device in &devices {
        let interface = "org.freedesktop.NetworkManager.Device";
        let kind: Option<u32> = get(bus, NM, device.as_str(), interface, "DeviceType").await;
        if kind == Some(DEVICE_TYPE_WIFI) {
            present = true;
            break;
        }
    }
    if !present {
        return None;
    }

    let mut connected = None;
    let active: Vec<OwnedObjectPath> = get(bus, NM, NM_PATH, NM, "ActiveConnections")
        .await
        .unwrap_or_default();
    for connection in &active {
        let interface = "org.freedesktop.NetworkManager.Connection.Active";
        let kind: Option<String> = get(bus, NM, connection.as_str(), interface, "Type").await;
        if kind.as_deref() == Some("802-11-wireless") {
            connected = get(bus, NM, connection.as_str(), interface, "Id").await;
        }
    }
    let hardware = get(bus, NM, NM_PATH, NM, "WirelessHardwareEnabled").await;
    Some(Radio {
        on,
        blocked: hardware == Some(false),
        connected,
    })
}

type Objects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedVariant>>>;

async fn bluez_objects(bus: &Connection) -> Option<Objects> {
    let reply = bus
        .call_method(
            Some(BLUEZ),
            "/",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .await
        .inspect_err(|err| tracing::debug!("bluez: {err}"))
        .ok()?;
    reply.body().deserialize().ok()
}

fn property<T: TryFrom<OwnedVariant>>(
    interface: &HashMap<String, OwnedVariant>,
    name: &str,
) -> Option<T> {
    interface.get(name)?.try_clone().ok()?.try_into().ok()
}

async fn bluetooth(bus: &Connection) -> Option<Radio> {
    let objects = bluez_objects(bus).await?;
    let mut radio: Option<Radio> = None;
    let mut connected = None;
    for interfaces in objects.values() {
        if let Some(adapter) = interfaces.get("org.bluez.Adapter1") {
            radio.get_or_insert_default().on |= property(adapter, "Powered").unwrap_or(false);
        }
        if let Some(device) = interfaces.get("org.bluez.Device1")
            && property(device, "Connected").unwrap_or(false)
        {
            connected = property::<String>(device, "Alias");
        }
    }
    radio.map(|radio| Radio { connected, ..radio })
}

/// Returns whether the service accepted the change, like the two functions below.
pub async fn set_wifi(on: bool) -> bool {
    match bus().await {
        Some(bus) => set(&bus, NM, NM_PATH, NM, "WirelessEnabled", on).await,
        None => false,
    }
}

pub async fn set_bluetooth(on: bool) -> bool {
    let Some(bus) = bus().await else { return false };
    let mut done = false;
    for (path, interfaces) in bluez_objects(&bus).await.unwrap_or_default() {
        if interfaces.contains_key("org.bluez.Adapter1") {
            done |= set(
                &bus,
                BLUEZ,
                path.as_str(),
                "org.bluez.Adapter1",
                "Powered",
                on,
            )
            .await;
        }
    }
    done
}

/// Airplane mode has the same meaning as in the network applet and cosmic-settings: all radios off.
pub async fn set_airplane_mode(on: bool, wifi: bool, bluetooth: bool) -> bool {
    let mut done = true;
    if wifi {
        done &= set_wifi(!on).await;
        if let Some(bus) = bus().await {
            // Most tablets have no mobile data, so this may fail.
            set(&bus, NM, NM_PATH, NM, "WwanEnabled", !on).await;
        }
    }
    if bluetooth {
        done &= set_bluetooth(!on).await;
    }
    done
}

pub async fn lock() {
    if let Some(bus) = bus().await {
        // "auto" is the session of the caller, or the user's graphical session.
        let path = "/org/freedesktop/login1/session/auto";
        call(
            &bus,
            LOGIND,
            path,
            "org.freedesktop.login1.Session",
            "Lock",
            &(),
        )
        .await;
    }
}

pub async fn suspend() {
    if let Some(bus) = bus().await {
        let path = "/org/freedesktop/login1";
        call(
            &bus,
            LOGIND,
            path,
            "org.freedesktop.login1.Manager",
            "Suspend",
            &true,
        )
        .await;
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Volume {
    /// Percent.
    pub level: u32,
    pub muted: bool,
}

#[derive(Debug, Clone, Copy)]
pub enum VolumeRequest {
    Set(u32),
    ToggleMute,
}

#[derive(Debug, Clone)]
pub enum VolumeEvent {
    Ready(watch::Sender<Option<VolumeRequest>>),
    Changed(Volume),
    Gone,
}

/// Volume of the default output, from the audio service in cosmic-settings-daemon.
pub fn volume() -> Subscription<VolumeEvent> {
    Subscription::run(|| {
        stream::channel(8, |mut output: mpsc::Sender<VolumeEvent>| async move {
            loop {
                if let Err(err) = follow_volume(&mut output).await {
                    tracing::warn!("audio service: {err:?}");
                }
                _ = output.send(VolumeEvent::Gone).await;
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        })
    })
}

async fn follow_volume(output: &mut mpsc::Sender<VolumeEvent>) -> audio::zlink::Result<()> {
    let Ok(events) = audio::connect().await?.recv_events().await? else {
        return Ok(());
    };
    let mut events = std::pin::pin!(events);

    // A watch channel keeps only the newest request, so a fast drag cannot queue up behind a slow service.
    let (sender, mut requests) = watch::channel(None);
    let mut control = audio::connect().await?;
    _ = output.send(VolumeEvent::Ready(sender)).await;
    let control = async move {
        while requests.changed().await.is_ok() {
            let request = *requests.borrow_and_update();
            _ = match request {
                Some(VolumeRequest::Set(level)) => {
                    control.conn.set_sink_volume(level).await.map(drop)
                }
                Some(VolumeRequest::ToggleMute) => control.conn.sink_mute_toggle().await.map(drop),
                None => Ok(()),
            };
        }
    };

    let follow = async {
        let mut nodes: HashMap<u32, Volume> = HashMap::new();
        let mut default = None;
        let mut last = None;
        while let Some(event) = events.next().await {
            let silent = Volume {
                level: 0,
                muted: false,
            };
            match event {
                Ok(audio::Event::DefaultSink(id)) => default = Some(id),
                Ok(audio::Event::NodeVolume(id, level, _)) => {
                    nodes.entry(id).or_insert(silent).level = level;
                }
                Ok(audio::Event::NodeMute(id, muted)) => {
                    nodes.entry(id).or_insert(silent).muted = muted;
                }
                Ok(audio::Event::RemoveNode(id)) => _ = nodes.remove(&id),
                _ => continue,
            }
            let now = default.and_then(|id| nodes.get(&id)).copied();
            if now != last {
                last = now;
                _ = output
                    .send(now.map_or(VolumeEvent::Gone, VolumeEvent::Changed))
                    .await;
            }
        }
    };
    future::select(std::pin::pin!(control), std::pin::pin!(follow)).await;
    Ok(())
}
