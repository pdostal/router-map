use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use mikrotik_api::{Authenticated, MikrotikAPI, TlsConfig};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use tokio::task::JoinSet;
use tracing::warn;

use crate::config::{Config, RouterConfig, Transport};
use crate::model::{AreaInfo, InstanceInfo, NeighborInfo, SysInfo};

#[derive(Clone, Default)]
pub struct PolledRouter {
    pub name: String,
    pub identity: Option<String>,
    pub sys: Option<SysInfo>,
    pub instances: Vec<InstanceInfo>,
    pub areas: Vec<AreaInfo>,
    pub interfaces: Vec<RowInterface>,
    pub neighbors: Vec<NeighborInfo>,
    pub ip_addresses: Vec<RowIpAddress>,
    pub ipv6_addresses: Vec<RowIpAddress>,
    pub lsa_rows: Vec<RowLsa>,
    pub external_networks: Vec<String>,
    pub lsa_counts: BTreeMap<String, usize>,
    pub error: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Default, Deserialize, Debug)]
pub struct RowIdentity {
    pub name: String,
}

#[derive(Clone, Default, Deserialize, Debug)]
pub struct RowResource {
    pub version: Option<String>,
    pub uptime: Option<String>,
    pub board_name: Option<String>,
}

#[derive(Clone, Default, Deserialize, Debug)]
pub struct RowRouterboard {
    pub model: Option<String>,
}

#[derive(Clone, Default, Deserialize, Debug)]
pub struct RowInstance {
    pub name: String,
    #[serde(default)]
    pub version: u8,
    #[serde(rename = "router-id", default)]
    pub router_id: String,
    #[serde(default)]
    pub vrf: String,
    #[serde(default)]
    pub disabled: bool,
}

#[derive(Clone, Default, Deserialize, Debug)]
pub struct RowArea {
    pub name: String,
    #[serde(rename = "area-id", default)]
    pub area_id: String,
    #[serde(rename = "type", default)]
    pub area_type: String,
    #[serde(default)]
    pub instance: String,
    #[serde(default)]
    pub disabled: bool,
}

#[derive(Clone, Default, Deserialize, Debug)]
pub struct RowInterface {
    pub interface: String,
    #[serde(default)]
    pub area: String,
    #[serde(default)]
    pub cost: Option<u32>,
}

#[derive(Clone, Default, Deserialize, Debug)]
pub struct RowNeighbor {
    pub instance: String,
    #[serde(default)]
    pub area: String,
    #[serde(default)]
    pub interface: Option<String>,
    #[serde(default)]
    pub address: String,
    #[serde(rename = "router-id", default)]
    pub router_id: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub adjacency: Option<String>,
}

#[derive(Clone, Default, Deserialize, Debug)]
pub struct RowIpAddress {
    pub address: String,
    #[serde(default)]
    pub interface: String,
}

#[derive(Clone, Default, Deserialize, Debug)]
pub struct RowLsa {
    #[serde(default)]
    pub instance: String,
    #[serde(rename = "type", default)]
    pub lsa_type: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub area: String,
    #[serde(default)]
    pub originator: String,
    #[serde(default)]
    pub body: String,
}

pub async fn poll_all(cfg: &Config) -> Vec<PolledRouter> {
    let mut set = JoinSet::new();
    for (idx, router) in cfg.routers.iter().cloned().enumerate() {
        let cfg = cfg.clone();
        set.spawn(async move { (idx, poll_one(&cfg, &router).await) });
    }
    let mut out = Vec::new();
    while let Some(res) = set.join_next().await {
        match res {
            Ok((_, router)) => out.push(router),
            Err(e) => warn!("poll task failed: {e}"),
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

async fn poll_one(cfg: &Config, router: &RouterConfig) -> PolledRouter {
    let mut out = PolledRouter {
        name: router.name.clone(),
        ..Default::default()
    };
    let total = Duration::from_secs(cfg.global.total_timeout.max(1));
    match tokio::time::timeout(total, poll_inner(cfg, router, &mut out)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            out.error = Some(e.to_string());
            warn!("{}: {e:#}", router.name);
        }
        Err(_) => {
            out.error = Some(format!("timed out after {}s", total.as_secs()));
            warn!("{}: timed out", router.name);
        }
    }
    out
}

async fn poll_inner(cfg: &Config, router: &RouterConfig, out: &mut PolledRouter) -> Result<()> {
    let port = cfg.port(router);
    let addr = (router.host.as_str(), port);
    let disconnected = match router.transport {
        Transport::Plain => mikrotik_api::connect(addr).await?,
        Transport::Tls => {
            let tls = TlsConfig {
                danger_accept_invalid_certs: router.insecure,
                ..Default::default()
            };
            mikrotik_api::connect_tls_with_config(addr, &router.host, tls).await?
        }
    };
    let api = disconnected
        .authenticate(&router.user, &router.secret)
        .await
        .context("authenticating")?;

    let identity: Vec<RowIdentity> = call(cfg, &api, "/system/identity/print", None)
        .await
        .context("reading identity")?;
    out.identity = identity.first().map(|r| r.name.clone());

    let resource: Vec<RowResource> = match call(cfg, &api, "/system/resource/print", None).await {
        Ok(rows) => rows,
        Err(e) => {
            warn!("{}: resource table: {e}", router.name);
            vec![]
        }
    };
    let board: Vec<RowRouterboard> = call(cfg, &api, "/system/routerboard/print", None)
        .await
        .unwrap_or_default();
    out.sys = resource.first().map(|r| SysInfo {
        model: board
            .first()
            .and_then(|b| b.model.clone())
            .or_else(|| r.board_name.clone()),
        version: r.version.clone(),
        uptime: r.uptime.clone(),
        board: r.board_name.clone(),
    });

    let instances: Vec<RowInstance> = call(cfg, &api, "/routing/ospf/instance/print", None)
        .await
        .context("reading OSPF instances")?;
    out.instances = instances
        .into_iter()
        .filter(|i| !i.disabled)
        .filter(|i| router.versions.is_empty() || router.versions.contains(&i.version))
        .filter(|i| router.instances.is_empty() || router.instances.contains(&i.name))
        .map(|i| InstanceInfo {
            name: i.name,
            version: i.version,
            router_id: i.router_id,
            vrf: i.vrf,
        })
        .collect();
    let allowed_instances: std::collections::HashSet<String> =
        out.instances.iter().map(|i| i.name.clone()).collect();

    let areas: Vec<RowArea> = call(cfg, &api, "/routing/ospf/area/print", None)
        .await
        .context("reading OSPF areas")?;
    out.areas = areas
        .into_iter()
        .filter(|a| !a.disabled && allowed_instances.contains(&a.instance))
        .map(|a| AreaInfo {
            name: a.name,
            area_id: a.area_id,
            area_type: a.area_type,
            instance: a.instance,
        })
        .collect();

    out.interfaces = call(cfg, &api, "/routing/ospf/interface/print", None)
        .await
        .context("reading OSPF interfaces")?;

    let neighbors: Vec<RowNeighbor> = call(cfg, &api, "/routing/ospf/neighbor/print", None)
        .await
        .context("reading OSPF neighbors")?;
    out.neighbors = neighbors
        .into_iter()
        .filter(|n| allowed_instances.contains(&n.instance))
        .map(|n| NeighborInfo {
            instance: n.instance,
            area: n.area,
            interface: n.interface,
            address: n.address,
            router_id: n.router_id,
            state: n.state,
            adjacency: n.adjacency,
        })
        .collect();

    out.ip_addresses = match call(cfg, &api, "/ip/address/print", None).await {
        Ok(rows) => rows,
        Err(e) => {
            out.warnings.push(format!("ip address table: {e}"));
            vec![]
        }
    };
    out.ipv6_addresses = call(cfg, &api, "/ipv6/address/print", None)
        .await
        .unwrap_or_default();

    let lsas: Vec<RowLsa> = match call(
        cfg,
        &api,
        "/routing/ospf/lsa/print",
        Some(&[(".proplist", "instance,area,type,id,originator,body")]),
    )
    .await
    {
        Ok(rows) => rows,
        Err(e) => {
            out.warnings.push(format!("LSA table: {e}"));
            vec![]
        }
    };
    for lsa in lsas {
        if !allowed_instances.contains(&lsa.instance) {
            continue;
        }
        *out.lsa_counts.entry(lsa.lsa_type.clone()).or_insert(0) += 1;
        if matches!(
            lsa.lsa_type.as_str(),
            "external" | "summary" | "nssa" | "asbr-summary"
        ) && !lsa.id.is_empty()
            && lsa.id != "0.0.0.0"
            && lsa.id != "::"
        {
            out.external_networks.push(lsa.id.clone());
        }
        out.lsa_rows.push(lsa);
    }
    out.external_networks.sort();
    out.external_networks.dedup();
    Ok(())
}

async fn call<T>(
    cfg: &Config,
    api: &MikrotikAPI<Authenticated>,
    command: &str,
    props: Option<&[(&str, &str)]>,
) -> Result<Vec<T>>
where
    T: DeserializeOwned + std::fmt::Debug + Send + Sync + 'static,
{
    let mut last = None;
    for _ in 0..=cfg.global.retries {
        let fut = api.generic_array_call::<T>(command, props);
        match tokio::time::timeout(Duration::from_secs(cfg.global.timeout.max(1)), fut).await {
            Ok(Ok(rows)) => return Ok(rows),
            Ok(Err(e)) => last = Some(anyhow!("{e}")),
            Err(_) => last = Some(anyhow!("timed out after {}s", cfg.global.timeout)),
        }
    }
    Err(last.unwrap_or_else(|| anyhow!("call failed")))
}
