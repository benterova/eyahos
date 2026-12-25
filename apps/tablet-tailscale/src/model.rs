// SPDX-License-Identifier: GPL-3.0-only

//! What the state of tailscaled means for a person.

use crate::fl;
use crate::follow::{Link, Snapshot, State};
use crate::types::Device;
use jiff::Timestamp;
use std::cmp::Reverse;
use std::collections::BTreeMap;

const TAILDROP_AVAILABLE: i64 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Before the first answer
    Unknown,
    NotRunning,
    NoAccess,
    InUseByOther,
    NeedsLogin,
    NeedsApproval,
    Off,
    Connecting,
    Connected,
}

impl Phase {
    /// For other programs. Do not change these.
    pub fn name(self) -> &'static str {
        match self {
            Self::Unknown | Self::Connecting => "connecting",
            Self::NotRunning | Self::NoAccess | Self::InUseByOther => "no-daemon",
            Self::NeedsLogin => "needs-login",
            Self::NeedsApproval => "needs-approval",
            Self::Off => "off",
            Self::Connected => "connected",
        }
    }

    /// Whether the switch is on
    pub fn is_on(self) -> bool {
        matches!(
            self,
            Self::Connecting | Self::Connected | Self::NeedsApproval
        )
    }

    /// Whether switching on and off makes sense
    pub fn can_toggle(self) -> bool {
        self.is_on() || self == Self::Off
    }
}

/// Names of devices end with a dot in DNS notation.
fn full_name(device: &Device) -> &str {
    device.dns_name.trim_end_matches('.')
}

/// The name in the network, which is unique. The name that the device has given itself often is not.
pub fn device_name(device: &Device) -> &str {
    match full_name(device).split('.').next() {
        Some(name) if !name.is_empty() => name,
        _ => &device.host_name,
    }
}

pub fn is_mullvad(device: &Device) -> bool {
    full_name(device).ends_with(".mullvad.ts.net")
}

pub fn can_receive_files(device: &Device) -> bool {
    device.taildrop_target == TAILDROP_AVAILABLE
}

/// An icon of the freedesktop naming scheme or of COSMIC
pub fn device_icon(device: &Device) -> &'static str {
    let name = device.host_name.to_lowercase();
    match device.os.to_lowercase().as_str() {
        "ios" | "ipados" if name.contains("ipad") => "tablet-symbolic",
        "android" if name.contains("tab") => "tablet-symbolic",
        "ios" | "ipados" | "android" => "smartphone-symbolic",
        "tvos" => "tv-symbolic",
        "js" => "web-browser-symbolic",
        _ if !device.tags.is_empty() => "network-server-symbolic",
        "macos" => "laptop-symbolic",
        _ => "computer-symbolic",
    }
}

pub fn os_name(device: &Device) -> &str {
    match device.os.as_str() {
        "linux" => "Linux",
        "windows" => "Windows",
        "android" => "Android",
        "freebsd" => "FreeBSD",
        "openbsd" => "OpenBSD",
        "js" => "Web",
        other => other,
    }
}

/// When a device was seen for the last time, in words
pub fn last_seen(device: &Device, now: Timestamp) -> Option<String> {
    let seen: Timestamp = device.last_seen.parse().ok()?;
    // Go writes the year 1 for "never".
    if seen < Timestamp::UNIX_EPOCH {
        return None;
    }
    let minutes = ((now.as_second() - seen.as_second()) / 60).max(0);
    Some(match minutes {
        0..2 => fl!("seen-now"),
        2..120 => fl!("seen-minutes", count = minutes),
        120..2880 => fl!("seen-hours", count = (minutes / 60)),
        _ => fl!("seen-days", count = (minutes / 1440)),
    })
}

/// Only web pages may reach the browser. A server of one's own may use plain HTTP.
pub fn is_login_link(url: &str, control_url: &str) -> bool {
    let own = control_url.trim_end_matches('/');
    let secure = url.starts_with("https://");
    let own = own.starts_with("http://")
        && url
            .strip_prefix(own)
            .is_some_and(|rest| rest.starts_with('/'));
    (secure || own) && !url.contains(|c: char| c.is_whitespace() || c.is_control())
}

/// Exit nodes of one country, for the ones that belong to nobody in the network
pub struct Country<'a> {
    pub name: &'a str,
    /// The best one of each city
    pub cities: Vec<&'a Device>,
}

impl Snapshot {
    pub fn phase(&self) -> Phase {
        match (self.link, self.state) {
            (Link::Unknown, _) => Phase::Unknown,
            (Link::NotRunning, _) => Phase::NotRunning,
            (Link::Denied, _) => Phase::NoAccess,
            (Link::Up, State::None) if self.prefs.want_running => Phase::Connecting,
            (Link::Up, State::None | State::Stopped) => Phase::Off,
            (Link::Up, State::InUseByOther) => Phase::InUseByOther,
            (Link::Up, State::NeedsLogin) => Phase::NeedsLogin,
            (Link::Up, State::NeedsApproval) => Phase::NeedsApproval,
            (Link::Up, State::Starting) => Phase::Connecting,
            (Link::Up, State::Running) => Phase::Connected,
        }
    }

    pub fn tailnet(&self) -> &str {
        self.status
            .current_tailnet
            .as_ref()
            .map_or("", |tailnet| &tailnet.name)
    }

    /// Whether other devices can be reached by name
    pub fn has_names(&self) -> bool {
        let tailnet = self.status.current_tailnet.as_ref();
        self.prefs.magic_dns && tailnet.is_some_and(|tailnet| tailnet.magic_dns_enabled)
    }

    /// What to call a device in other programs: its full name if that works here, else its address
    pub fn target(&self, device: &Device) -> Option<String> {
        let name = full_name(device);
        // Names come from the network and end up in command lines.
        let is_plain = |name: &str| {
            name.starts_with(|c: char| c.is_ascii_alphanumeric())
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
        };
        if self.has_names() && is_plain(name) {
            return Some(name.to_owned());
        }
        let address = device.addresses.first()?;
        address
            .parse::<std::net::IpAddr>()
            .ok()
            .map(|address| address.to_string())
    }

    pub fn device(&self, id: &str) -> Option<&Device> {
        self.status.peer.values().find(|device| device.id == id)
    }

    pub fn owner(&self, device: &Device) -> Option<&str> {
        let user = self.status.user.get(&device.user_id.to_string())?;
        [&user.display_name, &user.login_name]
            .into_iter()
            .find(|name| !name.is_empty())
            .map(String::as_str)
    }

    /// The other devices that match a search, the ones that are online first
    pub fn devices(&self, search: &str) -> Vec<&Device> {
        let search = search.trim().to_lowercase();
        let matches = |device: &&Device| {
            !device.sharee_node
                && !is_mullvad(device)
                && (search.is_empty()
                    || device.dns_name.to_lowercase().contains(&search)
                    || device.host_name.to_lowercase().contains(&search)
                    || device.os.to_lowercase().contains(&search)
                    || device.addresses.iter().any(|x| x.contains(&search)))
        };
        let mut devices: Vec<_> = self.status.peer.values().filter(matches).collect();
        devices.sort_by_cached_key(|device| {
            (
                !device.online,
                device_name(device).to_lowercase(),
                device.id.clone(),
            )
        });
        devices
    }

    pub fn exit_node(&self) -> Option<&Device> {
        Some(self.prefs.exit_node_id.as_str())
            .filter(|id| !id.is_empty())
            .and_then(|id| self.device(id))
    }

    /// An exit node is chosen, but there is no device for it.
    pub fn lacks_exit_node(&self) -> bool {
        self.phase() == Phase::Connected
            && !self.outdated
            && !self.prefs.exit_node_id.is_empty()
            && self.exit_node().is_none()
    }

    /// Exit nodes in the network itself
    pub fn own_exit_nodes(&self) -> Vec<&Device> {
        let mut nodes = self.devices("");
        nodes.retain(|device| device.exit_node_option);
        nodes
    }

    pub fn mullvad(&self) -> Vec<Country<'_>> {
        let mut countries = BTreeMap::<&str, BTreeMap<&str, &Device>>::new();
        for device in self.status.peer.values() {
            let Some(place) = &device.location else {
                continue;
            };
            if !device.exit_node_option || !device.online || !is_mullvad(device) {
                continue;
            }
            // tailscaled gives the best one the highest priority.
            let rank = |device: &Device| {
                let place = device.location.as_ref();
                (
                    place.map(|place| place.priority),
                    Reverse(device.id.clone()),
                )
            };
            countries
                .entry(&place.country)
                .or_default()
                .entry(&place.city)
                .and_modify(|best| {
                    if rank(device) > rank(best) {
                        *best = device;
                    }
                })
                .or_insert(device);
        }
        countries
            .into_iter()
            .map(|(name, cities)| Country {
                name,
                cities: cities.into_values().collect(),
            })
            .collect()
    }

    /// Whether this user may change anything. tailscaled does not say it, but it names the operator.
    pub fn may_change(&self, user: &str, is_root: bool) -> bool {
        is_root || (!user.is_empty() && self.prefs.operator_user == user)
    }

    /// The state in one short line
    pub fn summary(&self) -> String {
        match self.phase() {
            Phase::Unknown => String::new(),
            Phase::NotRunning => fl!("not-running"),
            Phase::NoAccess => fl!("no-access"),
            Phase::InUseByOther => fl!("in-use"),
            Phase::NeedsLogin => fl!("needs-login"),
            Phase::NeedsApproval => fl!("needs-approval"),
            Phase::Off => fl!("off"),
            Phase::Connecting => fl!("connecting"),
            Phase::Connected => fl!("connected"),
        }
    }
}

/// The name of an exit node, or its place if it belongs to nobody in the network
pub fn exit_node_name(device: &Device) -> String {
    match &device.location {
        Some(place) if is_mullvad(device) => format!("{}, {}", place.city, place.country),
        _ => device_name(device).to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Status;
    use std::sync::Arc;

    fn snapshot(status: &str, prefs: &str) -> Snapshot {
        Snapshot {
            link: Link::Up,
            state: State::Running,
            status: Arc::new(serde_json::from_str::<Status>(status).unwrap()),
            prefs: Arc::new(serde_json::from_str(prefs).unwrap()),
            ..Snapshot::default()
        }
    }

    const PEERS: &str = r#"{"Self":null,"User":null,"CurrentTailnet":{"Name":"t","MagicDNSEnabled":true},"Peer":{
        "a":{"ID":"a","DNSName":"zebra.t.ts.net.","Online":true,"TailscaleIPs":["100.64.0.1"],"OS":"linux"},
        "b":{"ID":"b","DNSName":"ant.t.ts.net.","Online":false,"TailscaleIPs":null,"OS":"iOS"},
        "c":{"ID":"c","DNSName":"-oProxyCommand=x.t.ts.net.","Online":true,"TailscaleIPs":["100.64.0.3"]},
        "d":{"ID":"d","DNSName":"m1.mullvad.ts.net.","Online":true,"ExitNodeOption":true,"Location":{"Country":"Sweden","City":"Malmö","Priority":10}},
        "e":{"ID":"e","DNSName":"m2.mullvad.ts.net.","Online":true,"ExitNodeOption":true,"Location":{"Country":"Sweden","City":"Malmö","Priority":90}},
        "f":{"ID":"f","DNSName":"other.x.ts.net.","ShareeNode":true}}}"#;

    #[test]
    fn devices_are_sorted_and_searched() {
        let now = snapshot(PEERS, "{}");
        let ids =
            |search| -> Vec<_> { now.devices(search).iter().map(|x| x.id.as_str()).collect() };
        assert_eq!(ids(""), ["c", "a", "b"]);
        assert_eq!(ids(" ZEB"), ["a"]);
        assert_eq!(ids("100.64.0.3"), ["c"]);
    }

    #[test]
    fn a_city_shows_its_best_exit_node() {
        let now = snapshot(PEERS, "{}");
        let countries = now.mullvad();
        assert_eq!(countries.len(), 1);
        assert_eq!(countries[0].cities.len(), 1);
        assert_eq!(countries[0].cities[0].id, "e");
        assert_eq!(exit_node_name(countries[0].cities[0]), "Malmö, Sweden");
    }

    #[test]
    fn targets_are_safe_in_a_command_line() {
        let now = snapshot(PEERS, r#"{"CorpDNS":true}"#);
        let target = |id| now.target(now.device(id).unwrap());
        assert_eq!(target("a").as_deref(), Some("zebra.t.ts.net"));
        assert_eq!(target("c").as_deref(), Some("100.64.0.3"));
        let now = snapshot(PEERS, r#"{"CorpDNS":false}"#);
        assert_eq!(
            now.target(now.device("a").unwrap()).as_deref(),
            Some("100.64.0.1")
        );
        assert_eq!(now.target(now.device("b").unwrap()), None);
    }

    #[test]
    fn login_links() {
        assert!(is_login_link("https://login.tailscale.com/a/1", ""));
        assert!(!is_login_link("http://login.tailscale.com/a/1", ""));
        assert!(!is_login_link("file:///etc/passwd", ""));
        assert!(!is_login_link("https://x/ y", ""));
        assert!(is_login_link(
            "http://nas:8080/register/1",
            "http://nas:8080"
        ));
        assert!(!is_login_link(
            "http://nas:80801/register/1",
            "http://nas:8080"
        ));
    }

    #[test]
    fn last_seen_in_words() {
        crate::localize::localize();
        let now: Timestamp = "2026-12-23T12:00:00Z".parse().unwrap();
        let seen = |text: &str| {
            let device = Device {
                last_seen: text.into(),
                ..Device::default()
            };
            last_seen(&device, now)
        };
        assert_eq!(seen("0001-01-01T00:00:00Z"), None);
        assert_eq!(seen(""), None);
        assert!(seen("2026-12-23T11:00:00Z").unwrap().contains("60"));
        assert!(seen("2026-12-20T11:00:00.123Z").unwrap().contains('3'));
    }

    #[test]
    fn only_the_operator_may_change() {
        let now = snapshot("{}", r#"{"OperatorUser":"sam"}"#);
        assert!(now.may_change("sam", false));
        assert!(!now.may_change("eve", false));
        assert!(now.may_change("eve", true));
        assert!(!snapshot("{}", "{}").may_change("", false));
    }
}
