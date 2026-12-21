//! Docker enrichment (FR-PP-004): `docker ps` with a fixed argument vector
//! and a 3-second limit. Docker not being installed or not running is a
//! normal state, not an error.

use crate::Proto;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    pub container_id: String,
    pub container: String,
    pub image: String,
    pub compose_project: Option<String>,
    pub compose_service: Option<String>,
    pub host_ip: String,
    pub host_port: u16,
    pub container_port: u16,
    pub proto: Proto,
}

impl Published {
    pub fn mapping(&self) -> String {
        format!(
            "{}:{} → {}/{}",
            self.host_ip,
            self.host_port,
            self.container_port,
            self.proto.as_str().to_lowercase()
        )
    }
}

fn labels(v: &serde_json::Value) -> Vec<(String, String)> {
    match v {
        serde_json::Value::String(s) => s
            .split(',')
            .filter_map(|kv| {
                let (k, v) = kv.split_once('=')?;
                Some((k.trim().to_string(), v.trim().to_string()))
            })
            .collect(),
        serde_json::Value::Object(m) => m
            .iter()
            .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
            .collect(),
        _ => Vec::new(),
    }
}

fn range(s: &str) -> Option<(u16, u16)> {
    match s.split_once('-') {
        Some((a, b)) => Some((a.parse().ok()?, b.parse().ok()?)),
        None => {
            let p = s.parse().ok()?;
            Some((p, p))
        }
    }
}

/// One `Ports` entry: `0.0.0.0:8000-8001->8000-8001/tcp`, `:::80->80/tcp`,
/// `[::]:80->80/tcp` or an unpublished `6379/tcp` (ignored).
fn parse_port(entry: &str) -> Vec<(String, u16, u16, Proto)> {
    let entry = entry.trim();
    let Some((host, container)) = entry.split_once("->") else {
        return Vec::new();
    };
    let Some((cports, proto)) = container.split_once('/') else {
        return Vec::new();
    };
    let proto = match proto.trim() {
        "tcp" => Proto::Tcp,
        "udp" => Proto::Udp,
        _ => return Vec::new(),
    };
    let Some(colon) = host.rfind(':') else {
        return Vec::new();
    };
    let ip = host[..colon].trim_matches(|c| c == '[' || c == ']');
    let ip = if ip.is_empty() || ip == "::" {
        "::".to_string()
    } else {
        ip.to_string()
    };
    let (Some((h0, h1)), Some((c0, _))) = (range(&host[colon + 1..]), range(cports)) else {
        return Vec::new();
    };
    if h1 < h0 || h1 - h0 > 1000 {
        return Vec::new();
    }
    (h0..=h1)
        .map(|h| (ip.clone(), h, c0.saturating_add(h - h0), proto))
        .collect()
}

/// Parses `docker ps --format "{{json .}}"` output, one JSON object a line.
pub fn parse_ps(output: &str) -> Vec<Published> {
    let mut out = Vec::new();
    for line in output.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
            continue;
        };
        let s = |k: &str| {
            v.get(k)
                .and_then(|x| x.as_str())
                .unwrap_or_default()
                .to_string()
        };
        let labels = v.get("Labels").map(labels).unwrap_or_default();
        let label = |k: &str| {
            labels
                .iter()
                .find(|(lk, _)| lk == k)
                .map(|(_, lv)| lv.clone())
                .filter(|x| !x.is_empty())
        };
        let id: String = s("ID").chars().take(12).collect();
        for entry in s("Ports").split(',') {
            for (host_ip, host_port, container_port, proto) in parse_port(entry) {
                out.push(Published {
                    container_id: id.clone(),
                    container: s("Names"),
                    image: s("Image"),
                    compose_project: label("com.docker.compose.project"),
                    compose_service: label("com.docker.compose.service"),
                    host_ip,
                    host_port,
                    container_port,
                    proto,
                });
            }
        }
    }
    out
}

/// What Docker reported last, refreshed at most every 15 seconds (every
/// 60 seconds while Docker is unavailable).
#[derive(Default)]
pub struct DockerCache {
    last: Option<(Instant, Option<Vec<Published>>)>,
}

impl DockerCache {
    /// `None` when Docker is unavailable.
    pub fn get(&mut self, fetch: impl FnOnce() -> Option<Vec<Published>>) -> Option<&[Published]> {
        let stale = match &self.last {
            None => true,
            Some((at, Some(_))) => at.elapsed() >= Duration::from_secs(15),
            Some((at, None)) => at.elapsed() >= Duration::from_secs(60),
        };
        if stale {
            self.last = Some((Instant::now(), fetch()));
        }
        self.last.as_ref().and_then(|(_, v)| v.as_deref())
    }
}

/// Runs `docker ps`; `None` when Docker is missing, stopped or slow.
pub fn fetch() -> Option<Vec<Published>> {
    let dir = std::env::temp_dir();
    let spec = cooltools_core::process::Spec::new(
        "docker",
        &["ps", "--no-trunc", "--format", "{{json .}}"],
        &dir,
        Duration::from_secs(3),
    );
    let out = cooltools_core::process::run(&spec).ok()?;
    out.success().then(|| parse_ps(&out.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_published_ports() {
        let out = r#"{"ID":"0123456789abcdef","Image":"postgres:16","Labels":"com.docker.compose.project=shop,com.docker.compose.service=db","Names":"shop-db-1","Ports":"0.0.0.0:5432->5432/tcp, :::5432->5432/tcp, 6379/tcp"}
not json
{"ID":"ffff","Image":"nginx","Labels":"","Names":"web","Ports":"127.0.0.1:8000-8001->80-81/tcp, [::1]:5353->53/udp"}"#;
        let p = parse_ps(out);
        assert_eq!(p.len(), 5);
        assert_eq!(p[0].container_id, "0123456789ab");
        assert_eq!(p[0].host_ip, "0.0.0.0");
        assert_eq!(p[0].host_port, 5432);
        assert_eq!(p[0].compose_project.as_deref(), Some("shop"));
        assert_eq!(p[0].compose_service.as_deref(), Some("db"));
        assert_eq!(p[1].host_ip, "::");
        assert_eq!(p[2].host_port, 8000);
        assert_eq!(p[3].host_port, 8001);
        assert_eq!(p[3].container_port, 81);
        assert_eq!(p[3].compose_project, None);
        assert_eq!(p[4].proto, Proto::Udp);
        assert_eq!(p[4].host_ip, "::1");
        assert_eq!(p[0].mapping(), "0.0.0.0:5432 → 5432/tcp");
    }

    #[test]
    fn cache_refetches_only_when_stale() {
        let mut c = DockerCache::default();
        let mut calls = 0;
        assert!(
            c.get(|| {
                calls += 1;
                None
            })
            .is_none()
        );
        assert!(
            c.get(|| {
                calls += 1;
                Some(Vec::new())
            })
            .is_none()
        );
        assert_eq!(calls, 1);
    }
}
