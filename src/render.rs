use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Serialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tracing::warn;

use crate::config::{Config, RedactKey};
use crate::model::{Graph, History};

const INDEX_HTML: &str = include_str!("../web/index.html");
const CHANGES_HTML: &str = include_str!("../web/changes.html");
const COMMON_JS: &str = include_str!("../web/common.js");
const MAP_JS: &str = include_str!("../web/map.js");
const CHANGES_JS: &str = include_str!("../web/changes.js");
const STYLE_CSS: &str = include_str!("../web/style.css");
const FAVICON: &str = include_str!("../web/favicon.svg");

pub fn read_graph(path: &Path) -> Result<Option<Graph>> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    match serde_json::from_str::<Graph>(&text) {
        Ok(g) if g.version == 1 => Ok(Some(g)),
        Ok(_) => {
            warn!("{}: unsupported version, starting baseline", path.display());
            Ok(None)
        }
        Err(e) => {
            warn!("{}: invalid JSON ({e}), starting baseline", path.display());
            Ok(None)
        }
    }
}

pub fn read_history(path: &Path) -> Result<History> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(History {
                version: 1,
                ..Default::default()
            });
        }
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    match serde_json::from_str::<History>(&text) {
        Ok(h) if h.version == 1 => Ok(h),
        Ok(_) => {
            warn!("{}: unsupported version, starting fresh", path.display());
            Ok(History {
                version: 1,
                ..Default::default()
            })
        }
        Err(e) => {
            warn!("{}: invalid JSON ({e}), starting fresh", path.display());
            Ok(History {
                version: 1,
                ..Default::default()
            })
        }
    }
}

pub fn write_history(dir: &Path, history: &mut History, cfg: &Config) -> Result<()> {
    history.generated_at = now();
    history.map_url = if cfg.same_output() {
        "index.html".into()
    } else {
        cfg.global.map_url.clone()
    };
    history.focus_map = cfg.same_output();
    write_json(&dir.join("changes.json"), history)
}

pub fn redact(graph: &mut Graph, cfg: &Config) {
    for key in &cfg.global.redact {
        match key {
            RedactKey::Address => {
                for n in &mut graph.nodes {
                    n.transport = None;
                    n.addresses.clear();
                    for nb in &mut n.ospf.neighbors {
                        nb.address.clear();
                    }
                }
                for l in &mut graph.links {
                    for d in &mut l.directions {
                        d.to_addr = None;
                    }
                }
            }
            RedactKey::Sysinfo => {
                for n in &mut graph.nodes {
                    n.sys = None;
                }
            }
            RedactKey::Tags => {
                for n in &mut graph.nodes {
                    n.tags.clear();
                }
            }
            RedactKey::Ospf => {
                for n in &mut graph.nodes {
                    n.router_id = None;
                    n.ospf = Default::default();
                }
                for l in &mut graph.links {
                    l.area.clear();
                    l.area_id.clear();
                    l.instance.clear();
                    l.version = 0;
                }
            }
        }
    }
}

pub fn write_site(cfg: &Config, graph: &Graph, changes_enabled: bool) -> Result<()> {
    let out = cfg.output_dir();
    let changes = cfg.changes_dir();
    let mut current = graph.clone();
    current.changes_available = changes_enabled && cfg.same_output();

    write_json(&out.join("data.json"), &current)?;
    write_if_changed(&out.join("index.html"), INDEX_HTML.as_bytes())?;
    write_if_changed(&out.join("assets/common.js"), COMMON_JS.as_bytes())?;
    write_if_changed(&out.join("assets/map.js"), MAP_JS.as_bytes())?;
    write_if_changed(&out.join("assets/style.css"), STYLE_CSS.as_bytes())?;
    write_if_changed(&out.join("assets/favicon.svg"), FAVICON.as_bytes())?;

    if changes_enabled {
        write_if_changed(&changes.join("changes.html"), CHANGES_HTML.as_bytes())?;
        write_if_changed(&changes.join("assets/common.js"), COMMON_JS.as_bytes())?;
        write_if_changed(&changes.join("assets/changes.js"), CHANGES_JS.as_bytes())?;
        write_if_changed(&changes.join("assets/style.css"), STYLE_CSS.as_bytes())?;
        write_if_changed(&changes.join("assets/favicon.svg"), FAVICON.as_bytes())?;
    }
    Ok(())
}

pub fn now() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_default()
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let text = serde_json::to_string_pretty(value)?;
    write_if_changed(path, text.as_bytes()).with_context(|| format!("writing {}", path.display()))
}

fn write_if_changed(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Ok(old) = std::fs::read(path)
        && old == bytes
    {
        return Ok(());
    }
    let parent: PathBuf = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    std::fs::create_dir_all(&parent)?;
    let tmp = path.with_extension(format!(
        "{}.tmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or("")
    ));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}
