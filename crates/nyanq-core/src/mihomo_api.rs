use crate::types::{
    ConnectionItem, ConnectionsSnapshot, ProxyGroup, ProxyNode, RuleItem, TrafficSample,
};
use chrono::DateTime;
use futures_util::StreamExt;
use reqwest::header::{ACCEPT, AUTHORIZATION, HeaderMap, HeaderValue};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Semaphore, watch};

/// Client for Mihomo local RESTful API (always NoProxy -> 127.0.0.1:<controllerPort>).
#[derive(Clone)]
pub struct MihomoApi {
    client: reqwest::Client,
    stream_client: reqwest::Client,
    base_url: String,
    secret: String,
    delay_semaphore: Arc<Semaphore>,
}

impl MihomoApi {
    pub fn new(controller_port: u16, secret: impl Into<String>) -> Self {
        let secret = secret.into();
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .expect("build mihomo REST client");
        let stream_client = reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("build mihomo stream client");
        Self {
            client,
            stream_client,
            base_url: format!("http://127.0.0.1:{controller_port}"),
            secret,
            delay_semaphore: Arc::new(Semaphore::new(8)),
        }
    }

    fn auth_headers(&self) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        if !self.secret.is_empty()
            && let Ok(val) = HeaderValue::from_str(&format!("Bearer {}", self.secret))
        {
            headers.insert(AUTHORIZATION, val);
        }
        headers
    }

    pub async fn get_version(&self) -> Result<(String, bool), String> {
        let url = format!("{}/version", self.base_url);
        let resp = self
            .client
            .get(url)
            .headers(self.auth_headers())
            .send()
            .await
            .map_err(|e| format!("无法连接 Mihomo 控制器：{e}"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "Mihomo /version 返回 HTTP {}",
                resp.status().as_u16()
            ));
        }
        let val: Value = resp
            .json()
            .await
            .map_err(|e| format!("解析 /version 失败：{e}"))?;
        let version = val
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if version.is_empty() {
            return Err("Mihomo /version 返回空版本号".to_string());
        }
        let meta = val.get("meta").and_then(Value::as_bool).unwrap_or(false);
        Ok((version, meta))
    }

    pub async fn get_configs(&self) -> Result<Value, String> {
        let url = format!("{}/configs", self.base_url);
        let resp = self
            .client
            .get(url)
            .headers(self.auth_headers())
            .send()
            .await
            .map_err(|e| format!("读取 /configs 失败：{e}"))?;
        if !resp.status().is_success() {
            return Err(format!("/configs 返回 HTTP {}", resp.status().as_u16()));
        }
        resp.json::<Value>()
            .await
            .map_err(|e| format!("解析 /configs 失败：{e}"))
    }

    pub async fn reload_config(&self, config_path: &Path) -> Result<(), String> {
        let url = format!("{}/configs?force=true", self.base_url);
        let body = serde_json::json!({
            "path": config_path.to_string_lossy()
        });
        let resp = self
            .client
            .put(url)
            .timeout(Duration::from_secs(30))
            .headers(self.auth_headers())
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("热重载配置请求失败：{e}"))?;
        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            return Err(format!(
                "热重载配置被拒绝（HTTP {status}）：{}",
                text.trim()
            ));
        }
        Ok(())
    }

    pub async fn patch_mode(&self, mode: &str) -> Result<(), String> {
        let url = format!("{}/configs", self.base_url);
        let body = serde_json::json!({ "mode": mode });
        let resp = self
            .client
            .patch(url)
            .headers(self.auth_headers())
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("切换代理模式失败：{e}"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "切换代理模式失败（HTTP {}）",
                resp.status().as_u16()
            ));
        }
        Ok(())
    }

    pub async fn get_proxies(&self) -> Result<Vec<ProxyGroup>, String> {
        let url = format!("{}/proxies", self.base_url);
        let resp = self
            .client
            .get(url)
            .headers(self.auth_headers())
            .send()
            .await
            .map_err(|e| format!("获取代理列表失败：{e}"))?;
        if !resp.status().is_success() {
            return Err(format!("/proxies 返回 HTTP {}", resp.status().as_u16()));
        }
        let val: Value = resp
            .json()
            .await
            .map_err(|e| format!("解析 /proxies 失败：{e}"))?;
        Ok(parse_proxy_groups(&val))
    }

    pub async fn select_proxy(&self, group: &str, proxy: &str) -> Result<(), String> {
        let encoded_group = encode_path_segment(group);
        let url = format!("{}/proxies/{encoded_group}", self.base_url);
        let body = serde_json::json!({ "name": proxy });
        let resp = self
            .client
            .put(url)
            .headers(self.auth_headers())
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("切换节点失败：{e}"))?;
        if !resp.status().is_success() {
            return Err(format!("切换节点失败（HTTP {}）", resp.status().as_u16()));
        }
        Ok(())
    }

    /// Tests a single node's delay (bounded to 8 concurrent requests).
    /// Returns `> 0` ms on success, `0` on timeout, `-1` on other failure.
    pub async fn test_delay(&self, node_name: &str, test_url: &str) -> i32 {
        let Ok(_permit) = self.delay_semaphore.acquire().await else {
            return -1;
        };
        let encoded_node = encode_path_segment(node_name);
        let raw_url = format!("{}/proxies/{encoded_node}/delay", self.base_url);
        let Ok(url) =
            url::Url::parse_with_params(&raw_url, &[("timeout", "5000"), ("url", test_url)])
        else {
            return -1;
        };
        let resp = self
            .client
            .get(url)
            .headers(self.auth_headers())
            .send()
            .await;
        match resp {
            Ok(r) => {
                let status = r.status().as_u16();
                let body = r.text().await.unwrap_or_default();
                if status == 504 || body.to_ascii_lowercase().contains("timeout") {
                    return 0;
                }
                if (200..300).contains(&status)
                    && let Ok(v) = serde_json::from_str::<Value>(&body)
                    && let Some(d) = v.get("delay").and_then(Value::as_i64)
                {
                    return d.clamp(0, 99999) as i32;
                }
                if status >= 400 { 0 } else { -1 }
            }
            Err(e) => {
                if e.is_timeout() {
                    0
                } else {
                    -1
                }
            }
        }
    }

    pub async fn get_connections(&self) -> Result<ConnectionsSnapshot, String> {
        let url = format!("{}/connections", self.base_url);
        let resp = self
            .client
            .get(url)
            .headers(self.auth_headers())
            .send()
            .await
            .map_err(|e| format!("获取连接列表失败：{e}"))?;
        if !resp.status().is_success() {
            return Err(format!("/connections 返回 HTTP {}", resp.status().as_u16()));
        }
        let val: Value = resp
            .json()
            .await
            .map_err(|e| format!("解析 /connections 失败：{e}"))?;
        Ok(parse_connections(&val))
    }

    pub async fn close_connection(&self, id: &str) -> Result<(), String> {
        let encoded_id = encode_path_segment(id);
        let url = format!("{}/connections/{encoded_id}", self.base_url);
        let resp = self
            .client
            .delete(url)
            .headers(self.auth_headers())
            .send()
            .await
            .map_err(|e| format!("断开连接失败：{e}"))?;
        if !resp.status().is_success() {
            return Err(format!("断开连接失败（HTTP {}）", resp.status().as_u16()));
        }
        Ok(())
    }

    pub async fn close_all_connections(&self) -> Result<(), String> {
        let url = format!("{}/connections", self.base_url);
        let resp = self
            .client
            .delete(url)
            .headers(self.auth_headers())
            .send()
            .await
            .map_err(|e| format!("断开全部连接失败：{e}"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "断开全部连接失败（HTTP {}）",
                resp.status().as_u16()
            ));
        }
        Ok(())
    }

    pub async fn get_rules(&self) -> Result<Vec<RuleItem>, String> {
        let url = format!("{}/rules", self.base_url);
        let resp = self
            .client
            .get(url)
            .headers(self.auth_headers())
            .send()
            .await
            .map_err(|e| format!("获取规则列表失败：{e}"))?;
        if !resp.status().is_success() {
            return Err(format!("/rules 返回 HTTP {}", resp.status().as_u16()));
        }
        let val: Value = resp
            .json()
            .await
            .map_err(|e| format!("解析 /rules 失败：{e}"))?;
        Ok(parse_rules(&val))
    }

    /// Streams `GET /traffic` indefinitely with 1200ms auto-reconnect until `shutdown` fires.
    pub async fn run_traffic_stream<F>(&self, mut shutdown: watch::Receiver<bool>, mut on_sample: F)
    where
        F: FnMut(TrafficSample) + Send + 'static,
    {
        let url = format!("{}/traffic", self.base_url);
        loop {
            if *shutdown.borrow() {
                break;
            }
            let req = self
                .stream_client
                .get(&url)
                .headers(self.auth_headers())
                .send();
            let resp = tokio::select! {
                _ = shutdown.changed() => break,
                r = req => r,
            };

            if let Ok(resp) = resp
                && resp.status().is_success()
            {
                let mut stream = resp.bytes_stream();
                let mut buffer = String::new();
                loop {
                    let next = tokio::select! {
                        _ = shutdown.changed() => None,
                        chunk = stream.next() => chunk,
                    };
                    let Some(Ok(chunk)) = next else {
                        break;
                    };
                    if let Ok(text) = std::str::from_utf8(&chunk) {
                        buffer.push_str(text);
                        while let Some(sample) = take_next_traffic_json(&mut buffer) {
                            on_sample(sample);
                        }
                    }
                }
            }

            tokio::select! {
                _ = shutdown.changed() => break,
                _ = tokio::time::sleep(Duration::from_millis(1200)) => {}
            }
        }
    }
}

fn take_next_traffic_json(buf: &mut String) -> Option<TrafficSample> {
    let end = if let Some(nl) = buf.find('\n') {
        nl + 1
    } else if buf.trim_end().ends_with('}') {
        buf.len()
    } else {
        return None;
    };
    let slice: String = buf.drain(..end).collect();
    let trimmed = slice.trim();
    if trimmed.is_empty() {
        return None;
    }
    let val: Value = serde_json::from_str(trimmed).ok()?;
    let up = val.get("up").and_then(Value::as_u64).unwrap_or(0);
    let down = val.get("down").and_then(Value::as_u64).unwrap_or(0);
    Some(TrafficSample {
        down_bps: down,
        up_bps: up,
    })
}

pub fn encode_path_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.as_bytes() {
        let unreserved = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if unreserved {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{:02X}", byte));
        }
    }
    out
}

pub fn parse_proxy_groups(root: &Value) -> Vec<ProxyGroup> {
    let Some(proxies) = root.get("proxies").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut groups = Vec::new();
    for (name, obj) in proxies {
        if name == "GLOBAL" {
            continue;
        }
        if obj.get("hidden").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        let Some(all) = obj.get("all").and_then(Value::as_array) else {
            continue;
        };
        if all.is_empty() {
            continue;
        }
        let group_type = obj
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mut now = obj
            .get("now")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let group_delay = last_history_delay(obj);

        let mut nodes = Vec::with_capacity(all.len());
        for item in all {
            let Some(node_name) = item.as_str() else {
                continue;
            };
            let node_obj = proxies.get(node_name);
            let node_type = node_obj
                .and_then(|o| o.get("type"))
                .and_then(Value::as_str)
                .unwrap_or(if node_name == "DIRECT" {
                    "Direct"
                } else if node_name == "REJECT" {
                    "Reject"
                } else {
                    ""
                })
                .to_string();
            let udp = node_obj
                .and_then(|o| o.get("udp"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let alive = node_obj
                .and_then(|o| o.get("alive"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let delay = match node_obj {
                Some(o) => last_history_delay(o),
                None => group_delay,
            };
            nodes.push(ProxyNode {
                name: node_name.to_string(),
                node_type,
                delay,
                udp,
                alive,
            });
        }

        if now.is_empty()
            && group_type.eq_ignore_ascii_case("urltest")
            && let Some(first) = nodes.first()
        {
            now = first.name.clone();
        }

        groups.push(ProxyGroup {
            name: name.clone(),
            group_type,
            now,
            nodes,
        });
    }

    groups.sort_by(|a, b| {
        group_type_rank(&a.group_type)
            .cmp(&group_type_rank(&b.group_type))
            .then_with(|| a.name.cmp(&b.name))
    });
    groups
}

fn group_type_rank(ty: &str) -> u8 {
    match ty.trim().to_ascii_lowercase().as_str() {
        "selector" => 0,
        "urltest" => 1,
        "fallback" => 2,
        "loadbalance" => 3,
        "relay" => 4,
        _ => 5,
    }
}

fn last_history_delay(obj: &Value) -> i32 {
    obj.get("history")
        .and_then(Value::as_array)
        .and_then(|arr| arr.last())
        .and_then(|last| last.get("delay"))
        .and_then(Value::as_i64)
        .map(|d| d.clamp(-1, 99999) as i32)
        .unwrap_or(-1)
}

pub fn parse_connections(root: &Value) -> ConnectionsSnapshot {
    let upload_total = root.get("uploadTotal").and_then(Value::as_u64).unwrap_or(0);
    let download_total = root
        .get("downloadTotal")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let mut connections = Vec::new();
    if let Some(arr) = root.get("connections").and_then(Value::as_array) {
        connections.reserve(arr.len());
        for item in arr {
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let meta = item.get("metadata");
            let dest_ip = meta
                .and_then(|m| m.get("destinationIP"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let dns_mode = meta
                .and_then(|m| m.get("dnsMode"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let raw_host = meta
                .and_then(|m| m.get("host"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let dest_port = meta
                .and_then(|m| m.get("destinationPort"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let host_base = if !raw_host.is_empty() {
                raw_host
            } else {
                &dest_ip
            };
            let host = if host_base.is_empty() {
                "未知目标".to_string()
            } else if dest_port.is_empty() {
                host_base.to_string()
            } else {
                format!("{host_base}:{dest_port}")
            };

            let network = meta
                .and_then(|m| m.get("network"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_uppercase();
            let conn_type = meta
                .and_then(|m| m.get("type"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let process = meta
                .and_then(|m| m.get("process"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let rule = item
                .get("rule")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let upload = item.get("upload").and_then(Value::as_u64).unwrap_or(0);
            let download = item.get("download").and_then(Value::as_u64).unwrap_or(0);
            let started_at = item
                .get("start")
                .and_then(Value::as_str)
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.with_timezone(&chrono::Utc));
            let chain = item
                .get("chains")
                .and_then(Value::as_array)
                .map(|chains| {
                    chains
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" → ")
                })
                .unwrap_or_default();

            connections.push(ConnectionItem {
                id,
                host,
                destination_ip: dest_ip,
                dns_mode,
                network,
                conn_type,
                process,
                rule,
                chain,
                upload,
                download,
                started_at,
            });
        }
    }
    ConnectionsSnapshot {
        upload_total,
        download_total,
        connections,
    }
}

pub fn parse_rules(root: &Value) -> Vec<RuleItem> {
    let Some(arr) = root.get("rules").and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let rule_type = item.get("type").and_then(Value::as_str)?.trim();
            if rule_type.is_empty() {
                return None;
            }
            Some(RuleItem {
                rule_type: rule_type.to_string(),
                payload: item
                    .get("payload")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                proxy: item
                    .get("proxy")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            })
        })
        .collect()
}
