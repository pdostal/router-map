use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv4Addr;

use crate::model::InstanceInfo;
use crate::source::RowLsa;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LsaEdge {
    pub from: String,
    pub to: String,
    pub area: String,
    pub instance: String,
    pub version: u8,
    pub metric: u32,
    pub local: Option<String>,
    pub transit: bool,
}

#[derive(Default)]
pub struct LsaTopology {
    pub edges: Vec<LsaEdge>,
    pub router_ids: BTreeSet<String>,
    pub networks: BTreeMap<String, Vec<String>>,
    pub external_networks: BTreeMap<String, Vec<String>>,
    pub areas: BTreeMap<String, BTreeSet<(String, String)>>,
    pub versions: BTreeMap<String, BTreeSet<(String, u8)>>,
}

pub fn parse(rows: &[RowLsa], instances: &[InstanceInfo]) -> LsaTopology {
    let versions: BTreeMap<&str, u8> = instances
        .iter()
        .map(|i| (i.name.as_str(), i.version))
        .collect();
    let mut out = LsaTopology::default();
    let mut raw = Vec::new();
    let mut dr_owner: BTreeMap<(String, String, String), String> = BTreeMap::new();

    for row in rows {
        if row.lsa_type != "router" {
            if matches!(
                row.lsa_type.as_str(),
                "external" | "summary" | "nssa" | "asbr-summary"
            ) && let Some(net) = lsa_prefix(row)
            {
                out.external_networks
                    .entry(row.originator.clone())
                    .or_default()
                    .push(net);
            }
            continue;
        }
        let version = versions.get(row.instance.as_str()).copied().unwrap_or(0);
        let Some(mut body) = parse_body(&row.body, version) else {
            continue;
        };
        body.originator = row.originator.clone();
        out.router_ids.insert(body.originator.clone());
        out.areas
            .entry(body.originator.clone())
            .or_default()
            .insert((row.instance.clone(), row.area.clone()));
        out.versions
            .entry(body.originator.clone())
            .or_default()
            .insert((row.instance.clone(), version));

        for net in body.stubs {
            out.networks
                .entry(body.originator.clone())
                .or_default()
                .push(net);
        }
        for link in body.links {
            if link.metric == 0 || link.kind == "stub" {
                continue;
            }
            if link.kind == "network" {
                if let Some(data) = &link.data {
                    dr_owner.insert(
                        (row.instance.clone(), row.area.clone(), data.clone()),
                        body.originator.clone(),
                    );
                }
                raw.push(LsaEdge {
                    from: body.originator.clone(),
                    to: link.id.clone(),
                    area: row.area.clone(),
                    instance: row.instance.clone(),
                    version,
                    metric: link.metric,
                    local: link.data.clone(),
                    transit: true,
                });
            } else if let Some(to) = link.neighbor() {
                raw.push(LsaEdge {
                    from: body.originator.clone(),
                    to,
                    area: row.area.clone(),
                    instance: row.instance.clone(),
                    version,
                    metric: link.metric,
                    local: link.data.clone(),
                    transit: false,
                });
            }
        }
    }

    for mut edge in raw {
        if edge.transit {
            let key = (edge.instance.clone(), edge.area.clone(), edge.to.clone());
            let Some(owner) = dr_owner.get(&key) else {
                continue;
            };
            if *owner == edge.from {
                continue;
            }
            edge.to = owner.clone();
        }
        if edge.from == edge.to {
            continue;
        }
        out.router_ids.insert(edge.to.clone());
        out.edges.push(edge);
    }
    for v in out.networks.values_mut() {
        v.sort();
        v.dedup();
    }
    for v in out.external_networks.values_mut() {
        v.sort();
        v.dedup();
    }
    out
}

#[derive(Default)]
struct Body {
    originator: String,
    links: Vec<Link>,
    stubs: Vec<String>,
}

#[derive(Default)]
struct Link {
    kind: String,
    id: String,
    data: Option<String>,
    neighbor_router_id: Option<String>,
    metric: u32,
}

impl Link {
    fn neighbor(&self) -> Option<String> {
        self.neighbor_router_id
            .clone()
            .or_else(|| (self.kind == "p2p" || self.kind == "virtual").then(|| self.id.clone()))
            .filter(|s| !s.is_empty())
    }
}

fn parse_body(body: &str, version: u8) -> Option<Body> {
    let mut out = Body::default();
    for line in body.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("options=") {
            continue;
        }
        let mut kv = BTreeMap::new();
        for part in line.split_whitespace() {
            if let Some((k, v)) = part.split_once('=') {
                kv.insert(k, v);
            }
        }
        let kind = kv.get("type").copied().unwrap_or("");
        if kind == "stub" {
            if let Some(net) = stub_network(kv.get("id").copied(), kv.get("data").copied()) {
                out.stubs.push(net);
            }
            continue;
        }
        if kind.is_empty() {
            continue;
        }
        let metric = kv
            .get("metric")
            .and_then(|m| m.parse::<u32>().ok())
            .unwrap_or(0);
        let link = Link {
            kind: kind.to_string(),
            id: kv.get("id").copied().unwrap_or("").to_string(),
            data: kv.get("data").map(|s| s.to_string()),
            neighbor_router_id: kv.get("neighbor-router-id").map(|s| s.to_string()),
            metric,
        };
        // OSPFv3 router LSAs use neighbor-router-id; OSPFv2 uses id for p2p.
        if version == 3 && link.neighbor_router_id.is_none() {
            continue;
        }
        if version != 3 && link.id.is_empty() {
            continue;
        }
        out.links.push(link);
    }
    if out.links.is_empty() && out.stubs.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn stub_network(prefix: Option<&str>, mask: Option<&str>) -> Option<String> {
    let prefix = prefix?;
    let mask = mask?;
    let addr: Ipv4Addr = prefix.parse().ok()?;
    let m: Ipv4Addr = mask.parse().ok()?;
    if m.is_unspecified() {
        return Some(prefix.to_string());
    }
    let bits = u32::from(m).count_ones();
    let net = Ipv4Addr::from(u32::from(addr) & u32::from(m));
    Some(format!("{net}/{bits}"))
}

fn lsa_prefix(row: &RowLsa) -> Option<String> {
    let mut prefix = None;
    let mut netmask = None;
    for part in row.body.split_whitespace() {
        if let Some(v) = part.strip_prefix("prefix=") {
            prefix = Some(v);
        } else if let Some(v) = part.strip_prefix("netmask=") {
            netmask = Some(v);
        }
    }
    if let Some(prefix) = prefix {
        return Some(prefix.to_string());
    }
    if row.id.is_empty() || row.id == "0.0.0.0" || row.id == "::" {
        return None;
    }
    match netmask {
        Some(mask) => stub_network(Some(&row.id), Some(mask)),
        None => Some(row.id.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(instance: &str, area: &str, originator: &str, body: &str) -> RowLsa {
        RowLsa {
            instance: instance.into(),
            area: area.into(),
            originator: originator.into(),
            lsa_type: "router".into(),
            id: originator.into(),
            body: format!("options=E bits=E\n{body}"),
        }
    }

    fn inst(name: &str, version: u8) -> InstanceInfo {
        InstanceInfo {
            name: name.into(),
            version,
            router_id: String::new(),
            vrf: String::new(),
        }
    }

    #[test]
    fn parses_v2_p2p_and_stub() {
        let rows = vec![row(
            "ngn-v2",
            "ngn",
            "192.0.2.1",
            "    type=p2p id=192.0.2.2 data=10.0.0.1 metric=10\n    type=stub id=10.0.0.0 data=255.255.255.252 metric=10",
        )];
        let topo = parse(&rows, &[inst("ngn-v2", 2)]);
        assert_eq!(topo.edges.len(), 1);
        assert_eq!(topo.edges[0].from, "192.0.2.1");
        assert_eq!(topo.edges[0].to, "192.0.2.2");
        assert_eq!(topo.edges[0].metric, 10);
        assert_eq!(topo.networks["192.0.2.1"], vec!["10.0.0.0/30"]);
    }

    #[test]
    fn parses_v2_external_with_mask() {
        let rows = vec![RowLsa {
            instance: "ngn-v2".into(),
            originator: "192.168.219.1".into(),
            lsa_type: "external".into(),
            id: "192.168.219.0".into(),
            body: "options=E netmask=255.255.255.0 forwarding-address=0.0.0.0 metric=1 type-1"
                .into(),
            ..Default::default()
        }];
        let topo = parse(&rows, &[inst("ngn-v2", 2)]);
        assert_eq!(
            topo.external_networks["192.168.219.1"],
            vec!["192.168.219.0/24"]
        );
    }

    #[test]
    fn normalizes_v2_external_network_address() {
        let rows = vec![RowLsa {
            instance: "ngn-v2".into(),
            originator: "192.0.2.1".into(),
            lsa_type: "external".into(),
            id: "172.25.27.41".into(),
            body: "options=E netmask=255.255.255.254 metric=1 type-1".into(),
            ..Default::default()
        }];
        let topo = parse(&rows, &[inst("ngn-v2", 2)]);
        assert_eq!(topo.external_networks["192.0.2.1"], vec!["172.25.27.40/31"]);
    }

    #[test]
    fn parses_v3_external_prefix() {
        let rows = vec![RowLsa {
            instance: "ngn-v3".into(),
            originator: "192.0.2.1".into(),
            lsa_type: "external".into(),
            id: "0.0.0.0".into(),
            body: "prefix=2a04:7bc1:1001:cafe::/64 metric=1 type-1 tag=0".into(),
            ..Default::default()
        }];
        let topo = parse(&rows, &[inst("ngn-v3", 3)]);
        assert_eq!(
            topo.external_networks["192.0.2.1"],
            vec!["2a04:7bc1:1001:cafe::/64"]
        );
    }

    #[test]
    fn parses_v3_p2p() {
        let rows = vec![row(
            "ngn-v3",
            "ngn-v6",
            "192.0.2.1",
            "    type=p2p iface-id=7 neighbor-iface-if=42 neighbor-router-id=192.0.2.2 metric=25",
        )];
        let topo = parse(&rows, &[inst("ngn-v3", 3)]);
        assert_eq!(topo.edges.len(), 1);
        assert_eq!(topo.edges[0].to, "192.0.2.2");
        assert_eq!(topo.edges[0].version, 3);
    }

    #[test]
    fn resolves_transit_to_dr() {
        let rows = vec![
            row(
                "ngn-v2",
                "ngn",
                "192.0.2.1",
                "    type=network id=10.0.0.9 data=10.0.0.1 metric=1",
            ),
            row(
                "ngn-v2",
                "ngn",
                "192.0.2.9",
                "    type=network id=10.0.0.9 data=10.0.0.9 metric=1",
            ),
        ];
        let topo = parse(&rows, &[inst("ngn-v2", 2)]);
        assert_eq!(topo.edges.len(), 1);
        assert_eq!(topo.edges[0].from, "192.0.2.1");
        assert_eq!(topo.edges[0].to, "192.0.2.9");
    }
}
