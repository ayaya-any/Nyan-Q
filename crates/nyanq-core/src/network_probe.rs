use crate::formatters::localized_country_name;
use crate::types::{ExitInfo, SiteDefinition, SiteLatency};
use chrono::Utc;
use reqwest::header::{ACCEPT, CACHE_CONTROL, HeaderMap, HeaderValue};
use serde_json::Value;
use std::time::{Duration, Instant};

pub const SITE_DEFINITIONS: &[SiteDefinition] = &[
    SiteDefinition {
        id: "github",
        name: "GitHub",
        short_code: "GH",
        url: "https://github.com/robots.txt",
    },
    SiteDefinition {
        id: "google",
        name: "Google",
        short_code: "GO",
        url: "https://www.google.com/generate_204",
    },
    SiteDefinition {
        id: "youtube",
        name: "YouTube",
        short_code: "YT",
        url: "https://www.youtube.com/generate_204",
    },
];

pub fn initial_site_latencies() -> Vec<SiteLatency> {
    SITE_DEFINITIONS
        .iter()
        .map(|s| SiteLatency {
            id: s.id.to_string(),
            name: s.name.to_string(),
            short_code: s.short_code.to_string(),
            url: s.url.to_string(),
            probing: false,
            ok: false,
            delay_ms: -1,
            updated_at: None,
        })
        .collect()
}

/// Reuse HTTP connections only while the proxy route is unchanged.
#[derive(Clone)]
pub struct NetworkProbe {
    proxy_port: Option<u16>,
    client: reqwest::Client,
}

impl NetworkProbe {
    pub fn new(proxy_port: Option<u16>) -> Result<Self, String> {
        Ok(Self {
            proxy_port,
            client: Self::build_client(proxy_port)?,
        })
    }

    pub fn proxy_port(&self) -> Option<u16> {
        self.proxy_port
    }

    fn build_client(proxy_port: Option<u16>) -> Result<reqwest::Client, String> {
        let mut builder = reqwest::Client::builder()
            .timeout(Duration::from_secs(7))
            .user_agent(format!("Nyan-Q/{}", crate::VERSION))
            .redirect(reqwest::redirect::Policy::limited(5));

        if let Some(port) = proxy_port.filter(|&p| p > 0) {
            let proxy = reqwest::Proxy::all(format!("http://127.0.0.1:{port}"))
                .map_err(|e| format!("配置探测代理失败：{e}"))?;
            builder = builder.proxy(proxy);
        } else {
            builder = builder.no_proxy();
        }
        builder
            .build()
            .map_err(|e| format!("构建网络探测客户端失败：{e}"))
    }

    pub async fn probe_exit_ip(proxy_port: Option<u16>) -> ExitInfo {
        let Ok(client) = Self::build_client(proxy_port) else {
            return ExitInfo {
                valid: false,
                probing: false,
                error: "无法初始化网络探测客户端".to_string(),
                updated_at: Some(Utc::now()),
                ..Default::default()
            };
        };

        // Primary: ipwho.is
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        if let Ok(resp) = client
            .get("https://ipwho.is/?lang=zh-CN")
            .headers(headers)
            .send()
            .await
            && resp.status().is_success()
            && let Ok(val) = resp.json::<Value>().await
            && val.get("success").and_then(Value::as_bool).unwrap_or(true)
            && let Some(ip) = val
                .get("ip")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        {
            let country_code = val
                .get("country_code")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_ascii_uppercase();
            let raw_country = val.get("country").and_then(Value::as_str).unwrap_or("");
            let country = localized_country_name(&country_code, raw_country);
            let region = val
                .get("region")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let city = val
                .get("city")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let isp = val
                .get("connection")
                .and_then(|c| c.get("isp"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let asn = val
                .get("connection")
                .and_then(|c| c.get("asn"))
                .and_then(|a| {
                    a.as_i64()
                        .map(|n| format!("AS{n}"))
                        .or_else(|| a.as_str().map(str::to_string))
                })
                .map(|s| {
                    if s.is_empty() || s.to_ascii_uppercase().starts_with("AS") {
                        s
                    } else {
                        format!("AS{s}")
                    }
                })
                .unwrap_or_default();
            let organization = match (isp.is_empty(), asn.is_empty()) {
                (false, false) => format!("{isp} · {asn}"),
                (false, true) => isp.to_string(),
                (true, false) => asn,
                (true, true) => String::new(),
            };
            return ExitInfo {
                valid: true,
                probing: false,
                ip: ip.to_string(),
                country_code,
                country,
                region,
                city,
                organization,
                error: String::new(),
                updated_at: Some(Utc::now()),
            };
        }

        // Fallback: cloudflare trace
        let mut trace_headers = HeaderMap::new();
        trace_headers.insert(ACCEPT, HeaderValue::from_static("text/plain"));
        trace_headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        if let Ok(resp) = client
            .get("https://www.cloudflare.com/cdn-cgi/trace")
            .headers(trace_headers)
            .send()
            .await
            && resp.status().is_success()
            && let Ok(text) = resp.text().await
        {
            let mut ip = String::new();
            let mut loc = String::new();
            for line in text.lines() {
                if let Some((k, v)) = line.split_once('=') {
                    match k.trim() {
                        "ip" => ip = v.trim().to_string(),
                        "loc" => loc = v.trim().to_ascii_uppercase(),
                        _ => {}
                    }
                }
            }
            if !ip.is_empty() {
                let country = localized_country_name(&loc, "");
                return ExitInfo {
                    valid: true,
                    probing: false,
                    ip,
                    country_code: loc,
                    country,
                    region: String::new(),
                    city: String::new(),
                    organization: "Cloudflare trace".to_string(),
                    error: String::new(),
                    updated_at: Some(Utc::now()),
                };
            }
        }

        ExitInfo {
            valid: false,
            probing: false,
            error: "无法获取出口 IP，请检查节点连通性".to_string(),
            updated_at: Some(Utc::now()),
            ..Default::default()
        }
    }

    pub async fn probe_site(&self, def: &SiteDefinition) -> SiteLatency {
        let mut entry = SiteLatency {
            id: def.id.to_string(),
            name: def.name.to_string(),
            short_code: def.short_code.to_string(),
            url: def.url.to_string(),
            probing: false,
            ok: false,
            delay_ms: -1,
            updated_at: Some(Utc::now()),
        };

        let started = Instant::now();
        let resp = self
            .client
            .head(def.url)
            .header(ACCEPT, "text/html,application/json;q=0.9,*/*;q=0.8")
            .header(CACHE_CONTROL, "no-cache")
            .send()
            .await;

        if let Ok(r) = resp {
            let status = r.status().as_u16();
            if (200..400).contains(&status) {
                let ms = started.elapsed().as_millis().clamp(1, 99999) as i32;
                entry.ok = true;
                entry.delay_ms = ms;
            }
        }
        entry.updated_at = Some(Utc::now());
        entry
    }

    pub async fn probe_all_sites(&self) -> Vec<SiteLatency> {
        let mut tasks = Vec::with_capacity(SITE_DEFINITIONS.len());
        for def in SITE_DEFINITIONS {
            tasks.push(self.probe_site(def));
        }
        futures_util::future::join_all(tasks).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn repeated_site_checks_send_fresh_requests_over_one_connection() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = Some(listener.local_addr().unwrap().port());
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let server = tokio::spawn(async move {
            loop {
                let (socket, peer) = listener.accept().await.unwrap();
                let tx = tx.clone();
                tokio::spawn(async move {
                    let mut socket = BufReader::new(socket);
                    let mut line = String::new();
                    while socket.read_line(&mut line).await.unwrap_or(0) > 0 {
                        if line == "\r\n" {
                            tx.send(peer).unwrap();
                            socket
                                .write_all(b"HTTP/1.1 204 No Content\r\n\r\n")
                                .await
                                .unwrap();
                        }
                        line.clear();
                    }
                });
            }
        });
        let site = SiteDefinition {
            id: "test",
            name: "Test",
            short_code: "T",
            url: "http://site.invalid/check",
        };
        let probe = NetworkProbe::new(port).unwrap();
        for _ in 0..2 {
            let result = probe.clone().probe_site(&site).await;
            assert!(result.ok && result.delay_ms > 0);
        }
        server.abort();
        assert_eq!(rx.try_recv().unwrap(), rx.try_recv().unwrap());
    }
}
