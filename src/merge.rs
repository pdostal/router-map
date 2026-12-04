use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::net::IpAddr;

use crate::config::{Config, DeviceConfig, RouterConfig};
use crate::dns::Resolver;
use crate::model::{AreaInfo, Directional, Graph, Link, Node, OspfInfo, Status, TransportInfo};
use crate::source::PolledRouter;
use anyhow::Result;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

pub async fn build(
    cfg: &Config,
    polled: Vec<PolledRouter>,
    initial_warnings: Vec<String>,
) -> Result<(Graph, Vec<String>)> {
    let now = OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_default();
    let mut warnings = initial_warnings;
    let mut nodes: BTreeMap<String, Node> = BTreeMap::new();

    for r in &cfg.routers {
        nodes.insert(r.name.clone(), router_node(r));
    }
    for d in &cfg.devices {
        nodes.insert(d.name.clone(), device_node(d));
    }

    let mut resolver = Resolver::new(cfg.global.resolve, dns_names(cfg)).await;
    let lookup = build_lookup(cfg, &polled, &mut resolver).await;
    let mut links: BTreeMap<(String, String, String, u8), Link> = BTreeMap::new();

    for router in &polled {
        let node_id = router.name.clone();
        {
            let Some(node) = nodes.get_mut(&node_id) else {
                continue;
            };
            node.ospf = OspfInfo {
                instances: router.instances.clone(),
                areas: router.areas.clone(),
                neighbors: router.neighbors.clone(),
                local_networks: local_networks(router),
                external_networks: Vec::new(),
                shared_networks: Vec::new(),
                lsa_counts: router.lsa_counts.clone(),
            };
            node.sys = router.sys.clone();
            node.addresses = config_addresses(&cfg.routers, &router.name);
            node.router_id = node
                .router_id
                .clone()
                .or_else(|| router.instances.first().map(|i| i.router_id.clone()));
            match &router.error {
                Some(error) => {
                    node.status = Status {
                        state: "unreachable".into(),
                        error: Some(error.clone()),
                    };
                }
                None => {
                    node.status = Status {
                        state: "ok".into(),
                        error: None,
                    };
                }
            }
        }
        warnings.extend(
            router
                .warnings
                .iter()
                .map(|w| format!("{}: {w}", router.name)),
        );

        for n in &router.neighbors {
            let peer_key = if n.router_id.is_empty() {
                n.address.as_str()
            } else {
                n.router_id.as_str()
            };
            let peer_id = match lookup
                .get(&norm(&n.router_id))
                .or_else(|| lookup.get(&norm(&n.address)))
            {
                Some(id) => id.clone(),
                None => {
                    let id = auto_id(peer_key);
                    let name = resolver
                        .reverse(peer_key)
                        .await
                        .unwrap_or_else(|| peer_key.to_string());
                    warnings.push(format!("unmatched peer {} ({})", name, n.address));
                    nodes
                        .entry(id.clone())
                        .or_insert_with(|| auto_node(&id, &name, &n.address));
                    id
                }
            };
            if let Some(node) = nodes.get_mut(&peer_id)
                && !node.addresses.iter().any(|a| a == &n.address)
            {
                node.addresses.push(n.address.clone());
            }
            if !n.router_id.is_empty()
                && let Some(node) = nodes.get_mut(&peer_id)
            {
                node.kind = "router".into();
                node.router_id = Some(n.router_id.clone());
            }
            let instance = router
                .instances
                .iter()
                .find(|i| i.name == n.instance)
                .cloned()
                .unwrap_or_default();
            let area = area_for(router, &n.instance, &n.area);
            let version = instance.version;
            let (a, b) = if node_id <= peer_id {
                (node_id.clone(), peer_id.clone())
            } else {
                (peer_id.clone(), node_id.clone())
            };
            let area_key = if area.area_id.is_empty() {
                area.name.clone()
            } else {
                area.area_id.clone()
            };
            let key = (a.clone(), b.clone(), area_key, version);
            let link = links.entry(key.clone()).or_insert_with(|| Link {
                a,
                b,
                area: n.area.clone(),
                area_id: area.area_id.clone(),
                instance: n.instance.clone(),
                version,
                directions: vec![],
            });
            let cost = router
                .interfaces
                .iter()
                .find(|i| i.area == n.area && Some(&i.interface) == n.interface.as_ref())
                .and_then(|i| i.cost);
            let dir = Directional {
                from: node_id.clone(),
                to_addr: Some(n.address.clone()),
                iface: n.interface.clone(),
                cost,
                state: n.state.clone(),
                adjacency: n.adjacency.clone(),
                last_seen: now.clone(),
                source: "neighbor".into(),
                paths: vec![],
            };
            if !link
                .directions
                .iter()
                .any(|d| d.from == dir.from && d.iface == dir.iface && d.to_addr == dir.to_addr)
            {
                link.directions.push(dir);
            }
        }

        let topo = crate::lsa::parse(&router.lsa_rows, &router.instances);
        for rid in &topo.router_ids {
            ensure_router_node(&mut nodes, &lookup, &mut resolver, rid).await;
        }
        for (rid, versions) in &topo.versions {
            let id = node_id_for(&lookup, rid);
            if let Some(node) = nodes.get_mut(&id) {
                for (instance, version) in versions {
                    if !node.ospf.instances.iter().any(|i| &i.name == instance) {
                        node.ospf.instances.push(crate::model::InstanceInfo {
                            name: instance.clone(),
                            version: *version,
                            router_id: rid.clone(),
                            vrf: String::new(),
                        });
                    }
                }
            }
        }
        for (rid, areas) in &topo.areas {
            let id = node_id_for(&lookup, rid);
            if let Some(node) = nodes.get_mut(&id) {
                for (instance, area) in areas {
                    if !node
                        .ospf
                        .areas
                        .iter()
                        .any(|a| &a.instance == instance && &a.name == area)
                    {
                        node.ospf.areas.push(AreaInfo {
                            name: area.clone(),
                            area_id: area_id_for(router, instance, area),
                            area_type: String::new(),
                            instance: instance.clone(),
                        });
                    }
                }
            }
        }
        for (rid, networks) in &topo.networks {
            let id = node_id_for(&lookup, rid);
            if let Some(node) = nodes.get_mut(&id) {
                node.ospf.local_networks.extend(networks.iter().cloned());
            }
        }
        for (rid, networks) in &topo.external_networks {
            let id = node_id_for(&lookup, rid);
            if let Some(node) = nodes.get_mut(&id) {
                node.ospf.external_networks.extend(networks.iter().cloned());
            }
        }
        for edge in &topo.edges {
            let from = ensure_router_node(&mut nodes, &lookup, &mut resolver, &edge.from).await;
            let to = ensure_router_node(&mut nodes, &lookup, &mut resolver, &edge.to).await;
            if from == to {
                continue;
            }
            let (a, b) = if from <= to {
                (from.clone(), to.clone())
            } else {
                (to.clone(), from.clone())
            };
            let area_id = area_id_for(router, &edge.instance, &edge.area);
            let area_key = if area_id.is_empty() {
                edge.area.clone()
            } else {
                area_id.clone()
            };
            let key = (a.clone(), b.clone(), area_key, edge.version);
            let link = links.entry(key).or_insert_with(|| Link {
                a,
                b,
                area: edge.area.clone(),
                area_id,
                instance: edge.instance.clone(),
                version: edge.version,
                directions: vec![],
            });
            let path = match &edge.local {
                Some(local) => format!("{local} / {}", edge.metric),
                None => edge.metric.to_string(),
            };
            if let Some(dir) = link.directions.iter_mut().find(|d| d.from == from) {
                dir.cost = Some(dir.cost.map_or(edge.metric, |c| c.min(edge.metric)));
                if dir.source == "neighbor" {
                    dir.source = "neighbor+lsa".into();
                } else if dir.source.is_empty() {
                    dir.source = "lsa".into();
                }
                if !dir.paths.contains(&path) {
                    dir.paths.push(path);
                }
            } else {
                link.directions.push(Directional {
                    from,
                    to_addr: None,
                    iface: None,
                    cost: Some(edge.metric),
                    state: "Full".into(),
                    adjacency: None,
                    last_seen: now.clone(),
                    source: "lsa".into(),
                    paths: vec![path],
                });
            }
        }
    }

    for link in links.values_mut() {
        link.directions.sort_by(|x, y| x.from.cmp(&y.from));
        for dir in &mut link.directions {
            dir.paths.sort();
            dir.paths.dedup();
        }
    }
    for node in nodes.values_mut() {
        node.ospf.local_networks.sort();
        node.ospf.local_networks.dedup();
        node.ospf.external_networks.sort();
        node.ospf.external_networks.dedup();
        node.ospf.instances.sort_by(|a, b| a.name.cmp(&b.name));
        node.ospf
            .areas
            .sort_by(|a, b| (&a.instance, &a.name).cmp(&(&b.instance, &b.name)));
    }
    annotate_shared_networks(&mut nodes, &mut warnings);

    // Routers that were not part of the poll result (rare) stay unreachable.
    for r in &cfg.routers {
        if !polled.iter().any(|p| p.name == r.name)
            && let Some(n) = nodes.get_mut(&r.name)
        {
            n.status = Status {
                state: "unreachable".into(),
                error: Some("no poll result".into()),
            };
        }
    }

    let mut graph = Graph {
        version: 1,
        generated_at: now,
        title: cfg.global.title.clone(),
        canvas: cfg.global.canvas,
        background_light: None,
        background_dark: None,
        veil_light: cfg.global.veil_light,
        veil_dark: cfg.global.veil_dark,
        link_cost_breaks: cfg.global.link_cost_breaks.clone(),
        redact: cfg
            .global
            .redact
            .iter()
            .map(|r| format!("{r:?}").to_lowercase())
            .collect(),
        changes_available: cfg.global.changes && cfg.same_output(),
        nodes: nodes.into_values().collect(),
        links: links.into_values().collect(),
        warnings,
    };
    graph.links.sort_by(|a, b| {
        (&a.a, &a.b, &a.area, &a.instance, a.version).cmp(&(
            &b.a,
            &b.b,
            &b.area,
            &b.instance,
            b.version,
        ))
    });
    place_nodes(&mut graph);
    Ok((graph, Vec::new()))
}

fn router_node(r: &RouterConfig) -> Node {
    Node {
        id: r.name.clone(),
        name: r.name.clone(),
        kind: "router".into(),
        desc: r.desc.clone(),
        tags: r.tags.clone(),
        icon: r
            .icon
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        icon_size: r.icon_size,
        position: r.position,
        auto_placed: false,
        addresses: r.addresses.clone(),
        router_id: r.router_id.clone(),
        transport: Some(TransportInfo {
            host: r.host.clone(),
            port: r.port.unwrap_or(match r.transport {
                crate::config::Transport::Plain => 8728,
                crate::config::Transport::Tls => 8729,
            }),
            protocol: match r.transport {
                crate::config::Transport::Plain => "api",
                crate::config::Transport::Tls => "api-ssl",
            }
            .into(),
        }),
        status: Status {
            state: "unreachable".into(),
            error: Some("not polled".into()),
        },
        sys: None,
        ospf: OspfInfo::default(),
    }
}

fn device_node(d: &DeviceConfig) -> Node {
    Node {
        id: d.name.clone(),
        name: d.name.clone(),
        kind: "device".into(),
        desc: d.desc.clone(),
        tags: d.tags.clone(),
        icon: d
            .icon
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        icon_size: d.icon_size,
        position: d.position,
        auto_placed: false,
        addresses: d.addresses.clone(),
        router_id: None,
        transport: None,
        status: Status {
            state: "static".into(),
            error: None,
        },
        sys: None,
        ospf: OspfInfo::default(),
    }
}

fn auto_node(id: &str, name: &str, address: &str) -> Node {
    Node {
        id: id.to_string(),
        name: name.to_string(),
        kind: "discovered".into(),
        desc: None,
        tags: vec![],
        icon: String::new(),
        icon_size: 32,
        position: None,
        auto_placed: true,
        addresses: vec![address.to_string()],
        router_id: None,
        transport: None,
        status: Status {
            state: "ok".into(),
            error: None,
        },
        sys: None,
        ospf: OspfInfo::default(),
    }
}

fn node_id_for(lookup: &HashMap<String, String>, router_id: &str) -> String {
    lookup
        .get(&norm(router_id))
        .cloned()
        .unwrap_or_else(|| auto_id(router_id))
}

async fn ensure_router_node(
    nodes: &mut BTreeMap<String, Node>,
    lookup: &HashMap<String, String>,
    resolver: &mut Resolver,
    router_id: &str,
) -> String {
    let id = node_id_for(lookup, router_id);
    if let Some(node) = nodes.get_mut(&id) {
        node.router_id = Some(router_id.to_string());
        node.kind = "router".into();
        if node.status.state == "static" {
            node.status = Status {
                state: "ok".into(),
                error: None,
            };
        }
        if !node.addresses.iter().any(|a| a == router_id) {
            node.addresses.push(router_id.to_string());
        }
        return id;
    }
    let name = resolver
        .reverse(router_id)
        .await
        .unwrap_or_else(|| router_id.to_string());
    let mut node = auto_node(&id, &name, router_id);
    node.kind = "router".into();
    node.router_id = Some(router_id.to_string());
    nodes.insert(id.clone(), node);
    id
}

fn dns_names(cfg: &Config) -> Vec<String> {
    let mut names = vec![];
    for r in &cfg.routers {
        names.push(r.host.clone());
        for a in &r.addresses {
            if a.parse::<IpAddr>().is_err() {
                names.push(a.clone());
            }
        }
    }
    for d in &cfg.devices {
        for a in &d.addresses {
            if a.parse::<IpAddr>().is_err() {
                names.push(a.clone());
            }
        }
    }
    names
}

async fn build_lookup(
    cfg: &Config,
    polled: &[PolledRouter],
    resolver: &mut Resolver,
) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for p in polled {
        for i in &p.instances {
            if !i.router_id.is_empty() {
                map.insert(norm(&i.router_id), p.name.clone());
            }
        }
    }
    for r in &cfg.routers {
        map.insert(norm(&r.name), r.name.clone());
        map.insert(norm(&r.host), r.name.clone());
        if let Some(id) = &r.router_id {
            map.insert(norm(id), r.name.clone());
        }
        for a in &r.addresses {
            map.insert(norm(a), r.name.clone());
        }
        for ip in resolver.forward_host(&r.host).await {
            map.insert(norm(&ip.to_string()), r.name.clone());
        }
        for a in &r.addresses {
            for ip in resolver.forward_host(a).await {
                map.insert(norm(&ip.to_string()), r.name.clone());
            }
        }
    }
    for d in &cfg.devices {
        map.insert(norm(&d.name), d.name.clone());
        for a in &d.addresses {
            map.insert(norm(a), d.name.clone());
            for ip in resolver.forward_host(a).await {
                map.insert(norm(&ip.to_string()), d.name.clone());
            }
        }
    }
    map
}

fn config_addresses(routers: &[RouterConfig], name: &str) -> Vec<String> {
    routers
        .iter()
        .find(|r| r.name == name)
        .map(|r| r.addresses.clone())
        .unwrap_or_default()
}

fn area_for(router: &PolledRouter, instance: &str, area: &str) -> AreaInfo {
    router
        .areas
        .iter()
        .find(|a| a.instance == instance && a.name == area)
        .or_else(|| router.areas.iter().find(|a| a.name == area))
        .cloned()
        .unwrap_or_else(|| AreaInfo {
            name: area.into(),
            area_id: area.into(),
            ..Default::default()
        })
}

fn area_id_for(router: &PolledRouter, instance: &str, area: &str) -> String {
    area_for(router, instance, area).area_id
}

fn local_networks(router: &PolledRouter) -> Vec<String> {
    let ifaces: HashSet<&str> = router
        .interfaces
        .iter()
        .map(|i| i.interface.as_str())
        .collect();
    let mut nets: Vec<String> = router
        .ip_addresses
        .iter()
        .chain(router.ipv6_addresses.iter())
        .filter(|a| ifaces.contains(a.interface.as_str()))
        .map(|a| a.address.clone())
        .collect();
    nets.sort();
    nets.dedup();
    nets
}

fn annotate_shared_networks(nodes: &mut BTreeMap<String, Node>, warnings: &mut Vec<String>) {
    let mut owners: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for node in nodes.values() {
        for net in node
            .ospf
            .local_networks
            .iter()
            .chain(node.ospf.external_networks.iter())
        {
            if net == "fe00::/16" {
                continue;
            }
            owners
                .entry(net.clone())
                .or_default()
                .insert(node.name.clone());
        }
    }
    for (net, names) in owners {
        if names.len() < 2 {
            continue;
        }
        let list = names.iter().cloned().collect::<Vec<_>>().join(", ");
        warnings.push(format!("network {net} advertised by {list}"));
        for node in nodes.values_mut() {
            if names.contains(&node.name) {
                let others = names
                    .iter()
                    .filter(|n| **n != node.name)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                node.ospf
                    .shared_networks
                    .push(format!("{net} (also {others})"));
            }
        }
    }
    for node in nodes.values_mut() {
        node.ospf.shared_networks.sort();
        node.ospf.shared_networks.dedup();
    }
}

fn place_nodes(graph: &mut Graph) {
    let (w, h) = (graph.canvas[0] as f64, graph.canvas[1] as f64);
    let mut occupied: Vec<(f64, f64)> = graph
        .nodes
        .iter()
        .filter_map(|n| n.position.map(|p| (p[0], p[1])))
        .collect();
    let mut placed = 0usize;
    for node in &mut graph.nodes {
        if node.position.is_some() {
            continue;
        }
        let mut i = placed;
        let pos = loop {
            let angle = i as f64 * 2.399_963_229_728_653;
            let radius = 60.0 + 34.0 * (i as f64).sqrt();
            let p = (angle.cos() * radius, angle.sin() * radius);
            if !occupied.iter().any(|(x, y)| {
                let dx = x - p.0;
                let dy = y - p.1;
                dx * dx + dy * dy < 70.0 * 70.0
            }) {
                break p;
            }
            i += 1;
        };
        let p = [
            round1((w / 2.0 + pos.0).clamp(40.0, w - 40.0) - w / 2.0),
            round1((h / 2.0 + pos.1).clamp(40.0, h - 40.0) - h / 2.0),
        ];
        node.position = Some(p);
        node.auto_placed = true;
        occupied.push((p[0], p[1]));
        placed += 1;
    }
    let auto: Vec<String> = graph
        .nodes
        .iter()
        .filter(|n| n.auto_placed)
        .map(|n| n.name.clone())
        .collect();
    if !auto.is_empty() {
        graph
            .warnings
            .push(format!("auto-placed: {}", auto.join(", ")));
    }
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn norm(s: &str) -> String {
    s.trim()
        .trim_end_matches('.')
        .split('%')
        .next()
        .unwrap_or(s)
        .to_lowercase()
}

fn auto_id(address: &str) -> String {
    format!("auto:{:016x}", fnv1a64(norm(address).as_bytes()))
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_ids_are_stable_and_distinct() {
        assert_eq!(auto_id("192.0.2.1"), auto_id("192.0.2.1"));
        assert_ne!(auto_id("192.0.2.1"), auto_id("192.0.2.2"));
        assert!(auto_id("2001:db8::1").starts_with("auto:"));
    }

    #[test]
    fn normalizes_ips_and_interfaces() {
        assert_eq!(norm(" 192.0.2.1%eth0 "), "192.0.2.1");
        assert_eq!(norm("2001:DB8::1"), "2001:db8::1");
    }
}

#[cfg(test)]
mod shared_tests {
    use super::*;
    use crate::model::OspfInfo;

    fn node(name: &str, nets: &[&str]) -> Node {
        Node {
            name: name.into(),
            ospf: OspfInfo {
                local_networks: nets.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn finds_shared_networks_and_ignores_fe00() {
        let mut nodes = BTreeMap::from([
            ("a".into(), node("a", &["10.0.0.0/24", "fe00::/16"])),
            ("b".into(), node("b", &["10.0.0.0/24", "fe00::/16"])),
        ]);
        let mut warnings = vec![];
        annotate_shared_networks(&mut nodes, &mut warnings);
        assert_eq!(warnings, vec!["network 10.0.0.0/24 advertised by a, b"]);
        assert_eq!(
            nodes["a"].ospf.shared_networks,
            vec!["10.0.0.0/24 (also b)"]
        );
    }
}
