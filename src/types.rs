// SPDX-License-Identifier: GPL-3.0-only

//! The parts of tailscaled's JSON that this program uses. All fields are optional: tailscaled adds, removes and leaves
//! out fields between versions, and writes `null` for empty lists.

use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer};
use std::collections::HashMap;

fn nullable<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Option::deserialize(deserializer).map(Option::unwrap_or_default)
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Status {
    pub backend_state: String,
    #[serde(rename = "AuthURL")]
    pub auth_url: String,
    #[serde(rename = "Self", deserialize_with = "nullable")]
    pub this: Device,
    pub current_tailnet: Option<Tailnet>,
    #[serde(deserialize_with = "nullable")]
    pub peer: HashMap<String, Device>,
    #[serde(deserialize_with = "nullable")]
    pub user: HashMap<String, User>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Tailnet {
    pub name: String,
    #[serde(rename = "MagicDNSEnabled")]
    pub magic_dns_enabled: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct User {
    pub login_name: String,
    pub display_name: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Device {
    /// The stable id, for preferences and files
    #[serde(rename = "ID")]
    pub id: String,
    /// The id in messages about changes
    #[serde(rename = "NodeID")]
    pub node_id: i64,
    pub host_name: String,
    #[serde(rename = "DNSName")]
    pub dns_name: String,
    #[serde(rename = "OS")]
    pub os: String,
    #[serde(rename = "UserID")]
    pub user_id: i64,
    #[serde(rename = "TailscaleIPs", deserialize_with = "nullable")]
    pub addresses: Vec<String>,
    #[serde(deserialize_with = "nullable")]
    pub tags: Vec<String>,
    pub online: bool,
    pub last_seen: String,
    pub exit_node_option: bool,
    pub taildrop_target: i64,
    /// A device of somebody else that only received something shared
    pub sharee_node: bool,
    pub expired: bool,
    pub location: Option<Location>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Location {
    pub country: String,
    pub country_code: String,
    pub city: String,
    pub priority: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Prefs {
    #[serde(rename = "ControlURL")]
    pub control_url: String,
    pub route_all: bool,
    #[serde(rename = "ExitNodeID")]
    pub exit_node_id: String,
    #[serde(rename = "ExitNodeAllowLANAccess")]
    pub lan_access: bool,
    #[serde(rename = "CorpDNS")]
    pub magic_dns: bool,
    pub want_running: bool,
    pub shields_up: bool,
    pub operator_user: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Notify {
    pub err_message: Option<String>,
    pub state: Option<i64>,
    pub prefs: Option<Prefs>,
    #[serde(rename = "BrowseToURL")]
    pub browse_to_url: Option<String>,
    pub self_change: Option<IgnoredAny>,
    pub peers_changed: Option<IgnoredAny>,
    pub peers_removed: Option<IgnoredAny>,
    #[serde(deserialize_with = "nullable")]
    pub peer_changed_patch: Vec<DevicePatch>,
    pub files_waiting: Option<IgnoredAny>,
    pub incoming_files: Option<IgnoredAny>,
    pub health: Option<Health>,
    pub suggested_exit_node: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct DevicePatch {
    #[serde(rename = "NodeID")]
    pub node_id: i64,
    pub online: Option<bool>,
    pub last_seen: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Health {
    #[serde(deserialize_with = "nullable")]
    pub warnings: HashMap<String, Warning>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Warning {
    pub title: String,
    pub impacts_connectivity: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Ping {
    pub err: String,
    pub latency_seconds: f64,
    /// The address of the other device, if there is a direct way
    pub endpoint: String,
    pub peer_relay: String,
    #[serde(rename = "DERPRegionCode")]
    pub region: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct ExitNodeSuggestion {
    #[serde(rename = "ID")]
    pub id: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Profile {
    #[serde(rename = "ID")]
    pub id: String,
    pub name: String,
    #[serde(deserialize_with = "nullable")]
    pub network_profile: NetworkProfile,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct NetworkProfile {
    pub domain_name: String,
    pub display_name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct WaitingFile {
    pub name: String,
    pub size: u64,
}
