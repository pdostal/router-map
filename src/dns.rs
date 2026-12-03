use std::collections::HashMap;
use std::net::IpAddr;
use std::time::Duration;

use tokio::task::spawn_blocking;

#[derive(Default)]
pub struct Resolver {
    enabled: bool,
    forward: HashMap<String, Vec<IpAddr>>,
    reverse: HashMap<IpAddr, Option<String>>,
}

impl Resolver {
    pub async fn new(enabled: bool, hosts: impl IntoIterator<Item = String>) -> Self {
        let mut r = Self {
            enabled,
            ..Default::default()
        };
        if enabled {
            for host in hosts {
                r.forward_host(&host).await;
            }
        }
        r
    }

    pub async fn forward_host(&mut self, host: &str) -> Vec<IpAddr> {
        if !self.enabled {
            return vec![];
        }
        if let Some(ips) = self.forward.get(host) {
            return ips.clone();
        }
        let h = host.to_string();
        let ips = match tokio::time::timeout(
            Duration::from_secs(2),
            spawn_blocking(move || dns_lookup::lookup_host(&h)),
        )
        .await
        {
            Ok(Ok(Ok(ips))) => ips.collect(),
            _ => vec![],
        };
        self.forward.insert(host.to_string(), ips.clone());
        ips
    }

    pub async fn reverse(&mut self, addr: &str) -> Option<String> {
        if !self.enabled {
            return None;
        }
        let ip: IpAddr = addr.parse().ok()?;
        if let Some(name) = self.reverse.get(&ip) {
            return name.clone();
        }
        let name = match tokio::time::timeout(
            Duration::from_secs(2),
            spawn_blocking(move || dns_lookup::lookup_addr(&ip)),
        )
        .await
        {
            Ok(Ok(Ok(name))) => Some(name.trim_end_matches('.').to_string()),
            _ => None,
        };
        self.reverse.insert(ip, name.clone());
        name
    }
}
