use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::config::Config;
use crate::model::{Change, Counts, Directional, Graph, Link, Node, Run};

type LinkKey = (String, String, String, String, String, u8);

pub fn diff(
    _cfg: &Config,
    previous: Option<&Graph>,
    current: &Graph,
    warnings: &[String],
    failed_routers: Vec<String>,
) -> Run {
    let id = current.generated_at.clone();
    let partial = !failed_routers.is_empty();
    let baseline = previous.is_none();
    let mut changes = vec![];

    if let Some(old) = previous {
        diff_graph(old, current, &mut changes);
    }

    if partial {
        let failed: std::collections::HashSet<&str> =
            failed_routers.iter().map(String::as_str).collect();
        changes.retain(|c| !noise_change(c, &failed));
    }

    let mut counts = Counts::default();
    for (i, c) in changes.iter_mut().enumerate() {
        c.id = format!("{id}:{}", i + 1);
        if c.kind.ends_with("_added") {
            counts.added += 1;
        } else if c.kind.ends_with("_removed") {
            counts.removed += 1;
        } else {
            counts.changed += 1;
        }
    }

    Run {
        id: id.clone(),
        at: id,
        baseline,
        partial,
        failed_routers,
        counts,
        warnings: warnings.to_vec(),
        changes,
    }
}

pub fn append(history: &mut crate::model::History, run: Run, limit: usize) {
    history.version = 1;
    history.runs.push(run);
    if history.runs.len() > limit {
        let drop = history.runs.len() - limit;
        history.runs.drain(0..drop);
    }
}

fn noise_change(c: &Change, failed: &std::collections::HashSet<&str>) -> bool {
    if let Some(node) = &c.node
        && failed.contains(node.as_str())
    {
        return true;
    }
    match c.kind.as_str() {
        "node_removed"
        | "link_removed"
        | "direction_removed"
        | "local_network_removed"
        | "external_network_removed" => true,
        "reachability_changed" => c.new.as_ref().and_then(Value::as_str) == Some("unreachable"),
        "neighbor_state_changed" => c.new.as_ref().and_then(Value::as_str) != Some("Full"),
        _ => false,
    }
}

fn diff_graph(old: &Graph, new: &Graph, out: &mut Vec<Change>) {
    let old_nodes: BTreeMap<&str, &Node> = old.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let new_nodes: BTreeMap<&str, &Node> = new.nodes.iter().map(|n| (n.id.as_str(), n)).collect();

    for (id, node) in &new_nodes {
        if !old_nodes.contains_key(id) {
            out.push(Change {
                kind: "node_added".into(),
                node: Some((*id).to_string()),
                name: Some(node.name.clone()),
                context: Some(node_context(node)),
                ..Default::default()
            });
        }
    }
    for (id, node) in &old_nodes {
        if !new_nodes.contains_key(id) {
            out.push(Change {
                kind: "node_removed".into(),
                node: Some((*id).to_string()),
                name: Some(node.name.clone()),
                context: Some(node_context(node)),
                ..Default::default()
            });
        }
    }
    for (id, node) in &new_nodes {
        let Some(prev) = old_nodes.get(id) else {
            continue;
        };
        diff_node(prev, node, out);
    }

    let old_links = link_map(old);
    let new_links = link_map(new);
    for (key, link) in &new_links {
        if !old_links.contains_key(key) {
            out.push(Change {
                kind: "link_added".into(),
                a: Some(link.a.clone()),
                b: Some(link.b.clone()),
                area: Some(link.area.clone()),
                area_id: Some(link.area_id.clone()),
                instance: Some(link.instance.clone()),
                version: Some(link.version),
                context: Some(link_context(link, new)),
                ..Default::default()
            });
        }
    }
    for (key, link) in &old_links {
        if !new_links.contains_key(key) {
            out.push(Change {
                kind: "link_removed".into(),
                a: Some(link.a.clone()),
                b: Some(link.b.clone()),
                area: Some(link.area.clone()),
                area_id: Some(link.area_id.clone()),
                instance: Some(link.instance.clone()),
                version: Some(link.version),
                context: Some(link_context(link, old)),
                ..Default::default()
            });
        }
    }
    for (key, link) in &new_links {
        let Some(prev) = old_links.get(key) else {
            continue;
        };
        diff_link(prev, link, out);
    }
}

fn diff_node(old: &Node, new: &Node, out: &mut Vec<Change>) {
    if old.name != new.name {
        out.push(Change {
            kind: "display_name_changed".into(),
            node: Some(new.id.clone()),
            old: Some(json!(old.name)),
            new: Some(json!(new.name)),
            ..Default::default()
        });
    }
    if old.status.state != new.status.state {
        out.push(Change {
            kind: "reachability_changed".into(),
            node: Some(new.id.clone()),
            old: Some(json!(old.status.state)),
            new: Some(json!(new.status.state)),
            ..Default::default()
        });
    }
    for (field, a, b) in [
        ("desc", json!(old.desc), json!(new.desc)),
        ("tags", json!(old.tags), json!(new.tags)),
        ("icon", json!(old.icon), json!(new.icon)),
        ("icon_size", json!(old.icon_size), json!(new.icon_size)),
        ("position", json!(old.position), json!(new.position)),
        ("kind", json!(old.kind), json!(new.kind)),
    ] {
        if field == "position" && (old.auto_placed || new.auto_placed) {
            continue;
        }
        if a != b {
            out.push(Change {
                kind: "metadata_changed".into(),
                node: Some(new.id.clone()),
                field: Some(field.into()),
                old: Some(a),
                new: Some(b),
                ..Default::default()
            });
        }
    }
    let old_instances = instance_names(old);
    let new_instances = instance_names(new);
    if old_instances != new_instances {
        out.push(Change {
            kind: "instance_area_changed".into(),
            node: Some(new.id.clone()),
            field: Some("instances".into()),
            old: Some(json!(old_instances)),
            new: Some(json!(new_instances)),
            ..Default::default()
        });
    }
    let old_areas = area_names(old);
    let new_areas = area_names(new);
    if old_areas != new_areas {
        out.push(Change {
            kind: "instance_area_changed".into(),
            node: Some(new.id.clone()),
            field: Some("areas".into()),
            old: Some(json!(old_areas)),
            new: Some(json!(new_areas)),
            ..Default::default()
        });
    }
    set_diff(
        &new.id,
        "local_network",
        old.ospf.local_networks.iter().cloned().collect(),
        new.ospf.local_networks.iter().cloned().collect(),
        out,
    );
    set_diff(
        &new.id,
        "external_network",
        old.ospf.external_networks.iter().cloned().collect(),
        new.ospf.external_networks.iter().cloned().collect(),
        out,
    );
}

fn set_diff(
    node: &str,
    kind: &str,
    old: BTreeSet<String>,
    new: BTreeSet<String>,
    out: &mut Vec<Change>,
) {
    for value in new.difference(&old) {
        out.push(Change {
            kind: format!("{kind}_added"),
            node: Some(node.into()),
            value: Some(json!(value)),
            ..Default::default()
        });
    }
    for value in old.difference(&new) {
        out.push(Change {
            kind: format!("{kind}_removed"),
            node: Some(node.into()),
            value: Some(json!(value)),
            ..Default::default()
        });
    }
}

fn diff_link(old: &Link, new: &Link, out: &mut Vec<Change>) {
    let old_dirs: BTreeMap<(&str, &str), &Directional> = old
        .directions
        .iter()
        .map(|d| ((d.from.as_str(), d.iface.as_deref().unwrap_or("")), d))
        .collect();
    let new_dirs: BTreeMap<(&str, &str), &Directional> = new
        .directions
        .iter()
        .map(|d| ((d.from.as_str(), d.iface.as_deref().unwrap_or("")), d))
        .collect();
    for key in new_dirs.keys() {
        if !old_dirs.contains_key(key) {
            out.push(link_change(new, "direction_added", Some(key.0), None, None));
        }
    }
    for key in old_dirs.keys() {
        if !new_dirs.contains_key(key) {
            out.push(link_change(
                old,
                "direction_removed",
                Some(key.0),
                None,
                None,
            ));
        }
    }
    for (key, dir) in &new_dirs {
        let Some(prev) = old_dirs.get(key) else {
            continue;
        };
        if prev.state != dir.state {
            out.push(link_change(
                new,
                "neighbor_state_changed",
                Some(dir.from.as_str()),
                Some(json!(prev.state)),
                Some(json!(dir.state)),
            ));
        }
        if prev.cost != dir.cost {
            out.push(link_change(
                new,
                "cost_changed",
                Some(dir.from.as_str()),
                Some(json!(prev.cost)),
                Some(json!(dir.cost)),
            ));
        }
        if prev.to_addr != dir.to_addr {
            out.push(link_change(
                new,
                "metadata_changed",
                Some(dir.from.as_str()),
                Some(json!(prev.to_addr)),
                Some(json!(dir.to_addr)),
            ));
        }
    }
}

fn link_change(
    link: &Link,
    kind: &str,
    from: Option<&str>,
    old: Option<Value>,
    new: Option<Value>,
) -> Change {
    Change {
        kind: kind.into(),
        a: Some(link.a.clone()),
        b: Some(link.b.clone()),
        from: from.map(str::to_string),
        old,
        new,
        area: Some(link.area.clone()),
        area_id: Some(link.area_id.clone()),
        instance: Some(link.instance.clone()),
        version: Some(link.version),
        ..Default::default()
    }
}

fn link_map(graph: &Graph) -> BTreeMap<LinkKey, &Link> {
    graph
        .links
        .iter()
        .map(|l| {
            let (a, b) = if l.a <= l.b {
                (l.a.clone(), l.b.clone())
            } else {
                (l.b.clone(), l.a.clone())
            };
            (
                (
                    a,
                    b,
                    l.area.clone(),
                    l.area_id.clone(),
                    l.instance.clone(),
                    l.version,
                ),
                l,
            )
        })
        .collect()
}

fn node_context(n: &Node) -> Value {
    json!({
        "name": n.name,
        "position": n.position,
        "icon": n.icon,
        "icon_size": n.icon_size,
        "kind": n.kind,
    })
}

fn link_context(link: &Link, graph: &Graph) -> Value {
    let nodes: BTreeMap<&str, &Node> = graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let a = nodes.get(link.a.as_str());
    let b = nodes.get(link.b.as_str());
    json!({
        "a_name": a.map(|n| n.name.clone()).unwrap_or_else(|| link.a.clone()),
        "b_name": b.map(|n| n.name.clone()).unwrap_or_else(|| link.b.clone()),
        "a_position": a.and_then(|n| n.position),
        "b_position": b.and_then(|n| n.position),
        "a_icon": a.map(|n| n.icon.clone()).unwrap_or_default(),
        "b_icon": b.map(|n| n.icon.clone()).unwrap_or_default(),
    })
}

fn instance_names(n: &Node) -> Vec<String> {
    let mut v: Vec<String> = n.ospf.instances.iter().map(|i| i.name.clone()).collect();
    v.sort();
    v
}

fn area_names(n: &Node) -> Vec<String> {
    let mut v: Vec<String> = n
        .ospf
        .areas
        .iter()
        .map(|a| format!("{}:{}", a.instance, a.name))
        .collect();
    v.sort();
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, Global};
    use crate::model::{Counts, Directional, Graph, Link, Node};

    fn cfg() -> Config {
        Config {
            global: Global::default(),
            routers: vec![],
            devices: vec![],
            config_dir: std::path::PathBuf::new(),
        }
    }

    fn graph(nodes: Vec<Node>, links: Vec<Link>) -> Graph {
        Graph {
            version: 1,
            generated_at: "2026-01-01T00:00:00Z".into(),
            nodes,
            links,
            ..Default::default()
        }
    }

    fn node(id: &str) -> Node {
        Node {
            id: id.into(),
            name: id.into(),
            ..Default::default()
        }
    }

    fn link(a: &str, b: &str, cost: Option<u32>) -> Link {
        Link {
            a: a.into(),
            b: b.into(),
            area: "0".into(),
            area_id: "0.0.0.0".into(),
            instance: "ngn-v2".into(),
            version: 2,
            directions: vec![Directional {
                from: a.into(),
                cost,
                state: "Full".into(),
                ..Default::default()
            }],
        }
    }

    #[test]
    fn baseline_has_no_changes() {
        let g = graph(vec![node("r1")], vec![]);
        let run = diff(&cfg(), None, &g, &[], vec![]);
        assert!(run.baseline);
        assert!(run.changes.is_empty());
        assert_eq!(run.counts.added, 0);
    }

    #[test]
    fn detects_added_and_cost_change() {
        let old = graph(vec![node("r1")], vec![link("r1", "r2", Some(10))]);
        let mut new = graph(
            vec![node("r1"), node("r2")],
            vec![link("r1", "r2", Some(20))],
        );
        new.generated_at = "2026-01-01T00:01:00Z".into();
        let run = diff(&cfg(), Some(&old), &new, &[], vec![]);
        let kinds: Vec<&str> = run.changes.iter().map(|c| c.kind.as_str()).collect();
        assert!(kinds.contains(&"node_added"));
        assert!(kinds.contains(&"cost_changed"));
        assert!(
            run.changes
                .iter()
                .all(|c| c.id.starts_with("2026-01-01T00:01:00Z:"))
        );
    }

    #[test]
    fn partial_suppresses_removals() {
        let old = graph(vec![node("r1"), node("r2")], vec![]);
        let new = graph(vec![node("r1")], vec![]);
        let run = diff(&cfg(), Some(&old), &new, &[], vec!["r2".into()]);
        assert!(run.partial);
        assert!(!run.changes.iter().any(|c| c.kind == "node_removed"));
        assert_eq!(run.counts, Counts::default());
    }
}
