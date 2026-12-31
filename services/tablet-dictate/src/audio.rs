//! What PipeWire has at the moment, asked through `pactl`, and which microphone to use.
use serde_json::Value;
use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
};

fn pactl(what: &str) -> Vec<Value> {
    let output = Command::new("pactl").args(["-f", "json", "list", what]).stdin(Stdio::null()).stderr(Stdio::null()).output();
    output.ok().and_then(|output| serde_json::from_slice(&output.stdout).ok()).unwrap_or_default()
}

fn default(what: &str) -> String {
    let output = Command::new("pactl").arg(what).stdin(Stdio::null()).stderr(Stdio::null()).output();
    output.map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string()).unwrap_or_default()
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name].as_str().unwrap_or_default()
}

fn property<'a>(value: &'a Value, name: &str) -> &'a str {
    text(&value["properties"], name)
}

/// A stream of a program that plays or records now
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stream {
    /// The name of the application, when it runs in a sandbox
    pub app: String,
    /// Its process. Inside a sandbox the numbers are different, so there only `app` counts.
    pub pid: u32,
}

fn streams(list: &[Value], clients: &[Value]) -> Vec<Stream> {
    let runs = |stream: &&Value| {
        stream["corked"].as_bool() == Some(false)
            // The filters of the tablet's own sound, and this program
            && !property(stream, "application.name").is_empty()
            && property(stream, "node.name") != "tablet-dictate"
            && property(stream, "stream.monitor") != "true"
    };
    let of = |stream: &Value| {
        // Programs that use PipeWire itself, not its PulseAudio side, only say there who they are
        // `pactl` writes the number of the client as text here
        let number = stream["client"].as_str().and_then(|text| text.parse().ok()).or_else(|| stream["client"].as_u64());
        let client = clients.iter().find(|client| number.is_some() && client["index"].as_u64() == number);
        let find = |name: &str| match property(stream, name) {
            "" => client.map_or("", |client| property(client, name)).to_string(),
            value => value.to_string(),
        };
        Stream { app: find("pipewire.access.portal.app_id"), pid: find("application.process.id").parse().unwrap_or(0) }
    };
    list.iter().filter(runs).map(of).collect()
}

pub fn playing() -> Vec<Stream> {
    streams(&pactl("sink-inputs"), &pactl("clients"))
}

pub fn recording() -> Vec<Stream> {
    streams(&pactl("source-outputs"), &pactl("clients"))
}

/// Where the sound comes out
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Output {
    /// The output, and on the tablet itself whether headphones are plugged in
    pub name: String,
    /// Number of the Bluetooth device's card. A connection gets a new one each time, but another profile does not.
    pub card: Option<u64>,
    /// It plays in the quality for music
    pub music: bool,
}

fn address(value: &Value) -> &str {
    property(value, "api.bluez5.address")
}

fn output_of(name: &str, sinks: &[Value], cards: &[Value]) -> Output {
    let Some(sink) = sinks.iter().find(|sink| text(sink, "name") == name) else { return Output::default() };
    let bluetooth = property(sink, "device.api") == "bluez5";
    let card = cards.iter().find(|card| bluetooth && address(card) == address(sink)).and_then(|card| card["index"].as_u64());
    let name = if bluetooth { address(sink).to_string() } else { format!("{name} {}", text(sink, "active_port")) };
    Output { name, card, music: !bluetooth || property(sink, "api.bluez5.profile").starts_with("a2dp") }
}

pub fn output() -> Output {
    output_of(&default("get-default-sink"), &pactl("sinks"), &pactl("cards"))
}

/// The microphones for a dictation, as targets for `pw-record`
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Microphones {
    /// `None` is the one that is chosen in the settings
    pub built_in: Option<String>,
    pub headset: Option<String>,
}

/// Something that is worn near the mouth. A loudspeaker across the room hears badly, and so does a car.
const WORN: [&str; 3] = ["headset", "headphone", "hands-free"];

/// A profile with 16 kHz or more. With the 8 kHz of the old codec CVSD more words are wrong than with the built-in microphone.
fn wide(name: &str, profile: &Value) -> bool {
    let codec = text(profile, "description");
    name.starts_with("headset-head-unit") && (codec.contains("mSBC") || codec.contains("LC3"))
}

fn is_wide(cards: &[Value]) -> bool {
    cards.iter().any(|card| {
        let active = text(card, "active_profile");
        property(card, "device.api") == "bluez5" && wide(active, &card["profiles"][active])
    })
}

/// Whether a headset is in such a profile now. WirePlumber takes the one that was used last.
pub fn headset_is_wide() -> bool {
    is_wide(&pactl("cards"))
}

fn choose(sources: &[Value], cards: &[Value], default: &str, others_record: bool) -> Microphones {
    let has = |name: &str| sources.iter().any(|source| text(source, "name") == name);
    let headset = cards.iter().find_map(|card| {
        if property(card, "device.api") != "bluez5" || !WORN.contains(&property(card, "device.form_factor")) {
            return None;
        }
        let good = card["profiles"].as_object()?.iter().any(|(name, profile)| wide(name, profile));
        let ready = text(card, "active_profile").starts_with("headset-head-unit");
        // WirePlumber changes the profile for whoever records from this source, and changes it back afterwards, also after a
        // crash. The sound of somebody else's call must not change for it.
        let source = format!("bluez_input.{}", address(card));
        (good && (ready || !others_record) && has(&source)).then_some(source)
    });
    // While the headset's microphone is used it can become the default, and must not be recorded twice
    let built_in = match default {
        _ if default.starts_with("bluez_input.") => has("tablet_mic").then(|| "tablet_mic".to_string()),
        "" => None,
        _ => headset.is_some().then(|| default.to_string()),
    };
    Microphones { built_in, headset }
}

fn setting() -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    let config = config.unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"));
    config.join("tablet-dictate/microphone")
}

/// Whether the microphone of a headset may be used
pub fn may_use_headset() -> bool {
    fs::read_to_string(setting()).map_or(true, |text| text.trim() != "built-in")
}

pub fn set_headset(may: bool) -> std::io::Result<()> {
    let path = setting();
    path.parent().map_or(Ok(()), fs::create_dir_all)?;
    fs::write(path, if may { "headset\n" } else { "built-in\n" })
}

pub fn microphones() -> Microphones {
    let (sources, default) = (pactl("sources"), default("get-default-source"));
    let cards = if may_use_headset() && sources.iter().any(|source| text(source, "name").starts_with("bluez_input.")) {
        pactl("cards")
    } else {
        Vec::new()
    };
    let others = !cards.is_empty() && !recording().is_empty();
    choose(&sources, &cards, &default, others)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn card(form: &str, profiles: &[&str], active: &str) -> Vec<Value> {
        let codec = |name: &str| if name.ends_with("unit") { "Headset Head Unit (HSP/HFP, codec mSBC)" } else { "Other" };
        let profiles: serde_json::Map<String, Value> = profiles.iter().map(|name| (name.to_string(), json!({"description": codec(name)}))).collect();
        vec![json!({"index": 7, "active_profile": active, "profiles": profiles,
            "properties": {"device.api": "bluez5", "device.form_factor": form, "api.bluez5.address": "AA:BB"}})]
    }

    #[test]
    fn picks_the_microphone() {
        let sources = [json!({"name": "tablet_mic"}), json!({"name": "bluez_input.AA:BB"})];
        let headset = |cards: &[Value], others| choose(&sources, cards, "tablet_mic", others).headset;
        let both = ["a2dp-sink", "headset-head-unit", "headset-head-unit-cvsd"];
        let source = Some("bluez_input.AA:BB".to_string());
        assert_eq!(headset(&card("headset", &both, "a2dp-sink"), false), source);
        assert_eq!(headset(&card("headphone", &both, "a2dp-sink"), false), source);
        assert_eq!(headset(&card("speaker", &both, "a2dp-sink"), false), None);
        assert_eq!(headset(&card("", &both, "a2dp-sink"), false), None);
        assert_eq!(headset(&card("headset", &["a2dp-sink", "headset-head-unit-cvsd"], "a2dp-sink"), false), None);
        assert_eq!(headset(&card("headset", &["a2dp-sink"], "a2dp-sink"), false), None);
        assert!(is_wide(&card("headset", &both, "headset-head-unit")));
        assert!(!is_wide(&card("headset", &both, "headset-head-unit-cvsd")));
        // Somebody is in a call
        assert_eq!(headset(&card("headset", &both, "a2dp-sink"), true), None);
        assert_eq!(headset(&card("headset", &both, "headset-head-unit"), true), source);
        assert_eq!(choose(&sources[..1], &card("headset", &both, "a2dp-sink"), "tablet_mic", false).headset, None);
        assert_eq!(choose(&sources, &[], "tablet_mic", false).built_in, None);
        assert_eq!(choose(&sources, &card("headset", &both, "a2dp-sink"), "usb", false).built_in, Some("usb".to_string()));
        assert_eq!(choose(&sources, &[], "bluez_input.AA:BB", false).built_in, Some("tablet_mic".to_string()));
    }

    #[test]
    fn knows_a_new_connection() {
        let sink = |profile: &str| {
            vec![json!({"name": "bluez_output.X", "properties": {"device.api": "bluez5", "api.bluez5.address": "AA:BB", "api.bluez5.profile": profile}})]
        };
        let cards = card("headset", &[], "");
        let music = output_of("bluez_output.X", &sink("a2dp-sink"), &cards);
        let call = output_of("bluez_output.X", &sink("headset-head-unit"), &cards);
        assert_eq!((music.card, music.music, call.music), (Some(7), true, false));
        assert_eq!(music.name, call.name);
        assert_eq!(output_of("gone", &sink("a2dp-sink"), &cards), Output::default());
    }

    #[test]
    fn only_streams_that_run() {
        let stream = |corked: bool, name: &str| json!({"corked": corked, "properties": {"application.name": name, "application.process.id": "12"}});
        let one = [Stream { app: String::new(), pid: 12 }];
        assert_eq!(streams(&[stream(false, "a"), stream(true, "b"), stream(false, "")], &[]), one);
        let native = json!({"corked": false, "client": "5", "properties": {"application.name": "mpv"}});
        let clients = [json!({"index": 4, "properties": {}}), json!({"index": 5, "properties": {"application.process.id": "12"}})];
        assert_eq!(streams(&[native], &clients), one);
    }
}
