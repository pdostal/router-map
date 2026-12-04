use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Graph {
    pub version: u32,
    pub generated_at: String,
    pub title: String,
    pub canvas: [u32; 2],
    pub background_light: Option<String>,
    pub background_dark: Option<String>,
    pub veil_light: f64,
    pub veil_dark: f64,
    pub link_cost_breaks: Vec<u32>,
    pub redact: Vec<String>,
    pub changes_available: bool,
    pub nodes: Vec<Node>,
    pub links: Vec<Link>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Node {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub desc: Option<String>,
    pub tags: Vec<String>,
    pub icon: String,
    pub icon_size: u32,
    pub position: Option<[f64; 2]>,
    pub auto_placed: bool,
    pub addresses: Vec<String>,
    pub router_id: Option<String>,
    pub transport: Option<TransportInfo>,
    pub status: Status,
    pub sys: Option<SysInfo>,
    pub ospf: OspfInfo,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub state: String,
    pub error: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TransportInfo {
    pub host: String,
    pub port: u16,
    pub protocol: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SysInfo {
    pub model: Option<String>,
    pub version: Option<String>,
    pub uptime: Option<String>,
    pub board: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OspfInfo {
    pub instances: Vec<InstanceInfo>,
    pub areas: Vec<AreaInfo>,
    pub neighbors: Vec<NeighborInfo>,
    pub local_networks: Vec<String>,
    pub external_networks: Vec<String>,
    pub shared_networks: Vec<String>,
    pub lsa_counts: BTreeMap<String, usize>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct InstanceInfo {
    pub name: String,
    pub version: u8,
    pub router_id: String,
    pub vrf: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AreaInfo {
    pub name: String,
    pub area_id: String,
    pub area_type: String,
    pub instance: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NeighborInfo {
    pub instance: String,
    pub area: String,
    pub interface: Option<String>,
    pub address: String,
    pub router_id: String,
    pub state: String,
    pub adjacency: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Link {
    pub a: String,
    pub b: String,
    pub area: String,
    pub area_id: String,
    pub instance: String,
    pub version: u8,
    pub directions: Vec<Directional>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Directional {
    pub from: String,
    pub to_addr: Option<String>,
    pub iface: Option<String>,
    pub cost: Option<u32>,
    pub state: String,
    pub adjacency: Option<String>,
    pub last_seen: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub paths: Vec<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    pub version: u32,
    pub generated_at: String,
    pub map_url: String,
    pub focus_map: bool,
    pub runs: Vec<Run>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Run {
    pub id: String,
    pub at: String,
    pub baseline: bool,
    pub partial: bool,
    pub failed_routers: Vec<String>,
    pub counts: Counts,
    pub warnings: Vec<String>,
    pub changes: Vec<Change>,
}

#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct Counts {
    pub added: usize,
    pub removed: usize,
    pub changed: usize,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Change {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub a: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub b: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub area: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub area_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<Value>,
}
