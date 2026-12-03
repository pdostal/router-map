use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RedactKey {
    Address,
    Sysinfo,
    Tags,
    Ospf,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    #[default]
    Plain,
    Tls,
}

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Global {
    pub title: String,
    pub background_light: Option<PathBuf>,
    pub background_dark: Option<PathBuf>,
    pub veil_light: f64,
    pub veil_dark: f64,
    pub canvas: [u32; 2],
    pub output: PathBuf,
    pub changes_output: Option<PathBuf>,
    pub changes: bool,
    pub map_url: String,
    pub watch: u64,
    pub timeout: u64,
    pub total_timeout: u64,
    pub retries: u32,
    pub resolve: bool,
    pub link_cost_breaks: Vec<u32>,
    pub history_runs: usize,
    pub redact: Vec<RedactKey>,
}

impl Default for Global {
    fn default() -> Self {
        Self {
            title: "Router map".into(),
            background_light: None,
            background_dark: None,
            veil_light: 0.10,
            veil_dark: 0.30,
            canvas: [1600, 1000],
            output: PathBuf::from("out"),
            changes_output: None,
            changes: true,
            map_url: String::new(),
            watch: 300,
            timeout: 10,
            total_timeout: 30,
            retries: 0,
            resolve: true,
            link_cost_breaks: vec![10, 20, 45, 60, 100],
            history_runs: 200,
            redact: vec![RedactKey::Address, RedactKey::Sysinfo],
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouterConfig {
    pub name: String,
    #[serde(rename = "type", default = "router_type")]
    pub kind: String,
    pub host: String,
    pub port: Option<u16>,
    #[serde(default)]
    pub transport: Transport,
    #[serde(default)]
    pub insecure: bool,
    pub user: String,
    #[serde(rename = "password")]
    pub secret: String,
    #[serde(default)]
    pub addresses: Vec<String>,
    pub router_id: Option<String>,
    #[serde(default)]
    pub versions: Vec<u8>,
    #[serde(default)]
    pub instances: Vec<String>,
    pub desc: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub icon: Option<PathBuf>,
    #[serde(default = "default_icon_size")]
    pub icon_size: u32,
    pub position: Option<[f64; 2]>,
}

fn router_type() -> String {
    "routeros".into()
}

fn default_icon_size() -> u32 {
    32
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceConfig {
    pub name: String,
    pub desc: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub icon: Option<PathBuf>,
    #[serde(default = "default_icon_size")]
    pub icon_size: u32,
    pub position: Option<[f64; 2]>,
    #[serde(default)]
    pub addresses: Vec<String>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub global: Global,
    #[serde(default, rename = "router")]
    pub routers: Vec<RouterConfig>,
    #[serde(default, rename = "device")]
    pub devices: Vec<DeviceConfig>,
    #[serde(skip)]
    pub config_dir: PathBuf,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading config {}", path.display()))?;
        let mut cfg: Self =
            toml::from_str(&text).with_context(|| format!("parsing config {}", path.display()))?;
        cfg.config_dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .to_path_buf();
        cfg.resolve_paths();
        cfg.validate()?;
        Ok(cfg)
    }

    fn resolve_paths(&mut self) {
        let dir = self.config_dir.clone();
        let resolve = |p: &mut PathBuf| {
            if p.is_relative() {
                *p = dir.join(&*p);
            }
        };
        resolve(&mut self.global.output);
        if let Some(p) = &mut self.global.changes_output {
            resolve(p);
        }
        if let Some(p) = &mut self.global.background_light {
            resolve(p);
        }
        if let Some(p) = &mut self.global.background_dark {
            resolve(p);
        }
        for r in &mut self.routers {
            if let Some(p) = &mut r.icon {
                resolve(p);
            }
        }
        for d in &mut self.devices {
            if let Some(p) = &mut d.icon {
                resolve(p);
            }
        }
    }

    fn validate(&mut self) -> Result<()> {
        if self.global.history_runs == 0 || self.global.history_runs > 10_000 {
            bail!("history_runs must be between 1 and 10000");
        }
        if !(0.0..=1.0).contains(&self.global.veil_light)
            || !(0.0..=1.0).contains(&self.global.veil_dark)
        {
            bail!("veil_light and veil_dark must be between 0.0 and 1.0");
        }
        if self.global.canvas[0] == 0 || self.global.canvas[1] == 0 {
            bail!("canvas dimensions must be positive");
        }
        let mut names = HashSet::new();
        for r in &self.routers {
            if !names.insert(r.name.clone()) {
                bail!("duplicate name: {}", r.name);
            }
            if r.kind != "routeros" {
                bail!("unsupported router type '{}' for {}", r.kind, r.name);
            }
            if r.host.is_empty() || r.user.is_empty() {
                bail!("router {} needs host and user", r.name);
            }
            if r.transport == Transport::Tls && r.port == Some(8728) {
                bail!("router {} uses TLS on port 8728", r.name);
            }
        }
        for d in &self.devices {
            if !names.insert(d.name.clone()) {
                bail!("duplicate name: {}", d.name);
            }
        }
        Ok(())
    }

    pub fn output_dir(&self) -> PathBuf {
        self.global.output.clone()
    }

    pub fn changes_dir(&self) -> PathBuf {
        self.global
            .changes_output
            .clone()
            .unwrap_or_else(|| self.output_dir())
    }

    pub fn same_output(&self) -> bool {
        self.output_dir() == self.changes_dir()
    }

    pub fn port(&self, r: &RouterConfig) -> u16 {
        r.port.unwrap_or(match r.transport {
            Transport::Plain => 8728,
            Transport::Tls => 8729,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(name: &str, body: &str) -> PathBuf {
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, body).unwrap();
        path
    }

    #[test]
    fn defaults_and_relative_paths() {
        let path = write(
            "router-map-config-defaults.toml",
            r#"
[[router]]
name = "r1"
host = "router.example"
user = "service"
password = "x"
"#,
        );
        let cfg = Config::load(&path).unwrap();
        assert_eq!(cfg.port(&cfg.routers[0]), 8728);
        assert_eq!(cfg.global.history_runs, 200);
        assert_eq!(cfg.global.output, std::env::temp_dir().join("out"));
        assert_eq!(cfg.changes_dir(), cfg.output_dir());
        assert_eq!(
            cfg.global.redact,
            vec![RedactKey::Address, RedactKey::Sysinfo]
        );
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn rejects_duplicate_names() {
        let path = write(
            "router-map-config-duplicate.toml",
            r#"
[[router]]
name = "r1"
host = "router.example"
user = "service"
password = "x"

[[device]]
name = "r1"
"#,
        );
        let err = Config::load(&path).err().unwrap().to_string();
        assert!(err.contains("duplicate name"));
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn parses_filters_and_redaction() {
        let path = write(
            "router-map-config-filters.toml",
            r#"
[global]
redact = ["address", "tags", "ospf"]

[[router]]
name = "r1"
host = "router.example"
user = "service"
password = "x"
versions = [2, 3]
instances = ["ngn-v2"]
"#,
        );
        let cfg = Config::load(&path).unwrap();
        assert_eq!(cfg.global.redact.len(), 3);
        assert_eq!(cfg.routers[0].versions, vec![2, 3]);
        assert_eq!(cfg.routers[0].instances, vec!["ngn-v2"]);
        std::fs::remove_file(path).ok();
    }
}
