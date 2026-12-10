use crate::formatters::write_file_atomic;
use crate::types::AppSettings;
use crate::yaml_doc::{ScalarType, YamlDocument, YamlNode};
use std::collections::HashSet;
use std::net::IpAddr;
use std::path::Path;

const MANAGED_TOP_KEYS: &[&str] = &[
    "mixed-port",
    "port",
    "socks-port",
    "redir-port",
    "tproxy-port",
    "allow-lan",
    "bind-address",
    "mode",
    "log-level",
    "ipv6",
    "external-controller",
    "external-controller-tls",
    "external-controller-unix",
    "external-controller-pipe",
    "external-controller-cors",
    "secret",
    "tun",
];

const TUN_INT_KEYS: &[&str] = &[
    "mtu",
    "gso-max-size",
    "udp-timeout",
    "icmp-timeout",
    "iproute2-table-index",
    "iproute2-rule-index",
    "file-descriptor",
    "auto-redirect-input-mark",
    "auto-redirect-output-mark",
    "auto-redirect-iproute2-fallback-rule-index",
];

const TUN_BOOL_KEYS: &[&str] = &[
    "strict-route",
    "gso",
    "auto-redirect",
    "endpoint-independent-nat",
    "disable-icmp-forwarding",
    "recvmsgx",
    "sendmsgx",
];

const TUN_STRING_KEYS: &[&str] = &["device", "congestion-controller"];

#[derive(Debug, Clone, Default)]
pub struct RuntimeConfigResult {
    pub yaml: String,
    pub warnings: Vec<String>,
}

pub struct RuntimeConfig;

impl RuntimeConfig {
    pub fn build(raw_yaml: &str, settings: &AppSettings) -> Result<RuntimeConfigResult, String> {
        let mut warnings = Vec::new();

        let stripped = raw_yaml.strip_prefix('\u{FEFF}').unwrap_or(raw_yaml);
        let normalized = stripped.replace("\r\n", "\n").replace('\r', "\n");
        let lines: Vec<String> = normalized.split('\n').map(str::to_string).collect();

        let mut cleaned = remove_managed_keys(&lines);
        strip_trailing_document_end(&mut cleaned);

        let mut out = cleaned.join("\n");
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        if !out.is_empty() {
            out.push('\n');
        }

        out.push_str("# ---- Nyan-Q managed runtime settings ----\n");
        out.push_str(&format!("mixed-port: {}\n", settings.mixed_port));
        out.push_str(&format!("allow-lan: {}\n", bool_str(settings.allow_lan)));
        out.push_str(&format!(
            "bind-address: {}\n",
            if settings.allow_lan {
                "\"*\""
            } else {
                "127.0.0.1"
            }
        ));
        out.push_str(&format!("mode: {}\n", settings.mode));
        out.push_str(&format!("log-level: {}\n", settings.log_level));
        out.push_str(&format!("ipv6: {}\n", bool_str(settings.ipv6)));
        out.push_str(&format!(
            "external-controller: '127.0.0.1:{}'\n",
            settings.controller_port
        ));
        let escaped_secret = settings.secret.replace('\'', "''");
        out.push_str(&format!("secret: '{escaped_secret}'\n"));

        if settings.tun_enabled {
            let (inject_dns, dns_hijack, tun_block) =
                build_tun_and_dns(&normalized, &lines, settings, &mut warnings)?;
            if inject_dns {
                out.push_str(&render_fake_ip_dns(settings.ipv6));
            }
            if let Some(tun_yaml) = tun_block {
                out.push_str(&tun_yaml);
            } else {
                out.push_str(&render_default_tun(dns_hijack));
            }
        }

        Ok(RuntimeConfigResult {
            yaml: out,
            warnings,
        })
    }

    pub fn write(
        raw_yaml: &str,
        settings: &AppSettings,
        target_path: &Path,
    ) -> Result<RuntimeConfigResult, String> {
        let result = Self::build(raw_yaml, settings)?;
        write_file_atomic(target_path, result.yaml.as_bytes())
            .map_err(|e| format!("写入运行时配置失败：{e}"))?;
        Ok(result)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DnsState {
    Absent,
    Disabled,
    Enabled,
}

fn build_tun_and_dns(
    source_yaml: &str,
    lines: &[String],
    settings: &AppSettings,
    warnings: &mut Vec<String>,
) -> Result<(bool, bool, Option<String>), String> {
    let parsed = YamlDocument::parse(source_yaml);
    let root = match parsed {
        Ok(doc) if doc.root.is_mapping() => doc.root,
        Ok(_) | Err(_) => {
            warnings.push(
                "未能解析源 YAML 以合并高级 TUN 字段，已回退至 Nyan-Q 默认 TUN 配置".to_string(),
            );
            let dns_present = has_top_level_key(lines, "dns");
            return Ok((!dns_present, true, None));
        }
    };

    let dns_state = inspect_dns_state(&root, warnings)?;
    let (inject_dns, dns_hijack) = match dns_state {
        DnsState::Absent => (true, true),
        DnsState::Disabled => (false, false),
        DnsState::Enabled => (false, true),
    };

    let mut source_tun_entries: Vec<(String, YamlNode)> = Vec::new();
    if let Some(tun_node) = root.get("tun") {
        if let Some(entries) = tun_node.as_mapping() {
            validate_tun_types(entries)?;
            source_tun_entries = entries.to_vec();
        } else if !tun_node.is_null() {
            return Err("源配置中的 tun 字段必须为映射对象".to_string());
        }
    }

    let stack = source_tun_entries
        .iter()
        .find(|(k, _)| k == "stack")
        .and_then(|(_, v)| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("mips")
        .to_string();

    let excludes = collect_prefixes(
        &source_tun_entries,
        "route-exclude-address",
        "inet4-route-exclude-address",
        "inet6-route-exclude-address",
        settings.ipv6,
        true,
        inject_dns,
        warnings,
    )?;

    let includes = collect_prefixes(
        &source_tun_entries,
        "route-address",
        "inet4-route-address",
        "inet6-route-address",
        settings.ipv6,
        false,
        false,
        warnings,
    )?;

    let mut managed_tun = vec![
        ("enable".to_string(), YamlNode::bool(true)),
        ("stack".to_string(), YamlNode::string(stack)),
        ("auto-route".to_string(), YamlNode::bool(true)),
        ("auto-detect-interface".to_string(), YamlNode::bool(true)),
    ];

    if dns_hijack {
        let mut hijack = vec!["any:53".to_string(), "tcp://any:53".to_string()];
        if let Some((_, existing)) = source_tun_entries.iter().find(|(k, _)| k == "dns-hijack") {
            if let Some(seq) = existing.as_sequence() {
                for item in seq {
                    if let Some(s) = item.as_str() {
                        let t = s.trim();
                        if !t.is_empty() && !hijack.iter().any(|x| x == t) {
                            hijack.push(t.to_string());
                        }
                    }
                }
            } else if !existing.is_null() {
                warnings.push(
                    "源配置中的 tun.dns-hijack 不是列表，已使用默认 DNS 劫持设置".to_string(),
                );
            }
        }
        managed_tun.push((
            "dns-hijack".to_string(),
            YamlNode::sequence(hijack.into_iter().map(YamlNode::string).collect()),
        ));
    }

    if !excludes.is_empty() {
        managed_tun.push((
            "route-exclude-address".to_string(),
            YamlNode::sequence(excludes.into_iter().map(YamlNode::string).collect()),
        ));
    }
    if !includes.is_empty() {
        managed_tun.push((
            "route-address".to_string(),
            YamlNode::sequence(includes.into_iter().map(YamlNode::string).collect()),
        ));
    }

    // Preserve all other user-supplied tun.* keys verbatim
    const CONSUMED_TUN_KEYS: &[&str] = &[
        "enable",
        "stack",
        "auto-route",
        "auto-detect-interface",
        "dns-hijack",
        "route-exclude-address",
        "inet4-route-exclude-address",
        "inet6-route-exclude-address",
        "route-address",
        "inet4-route-address",
        "inet6-route-address",
    ];
    for (k, v) in source_tun_entries {
        if !CONSUMED_TUN_KEYS.contains(&k.as_str()) {
            managed_tun.push((k, v));
        }
    }

    let doc = YamlDocument {
        root: YamlNode::mapping(vec![("tun".to_string(), YamlNode::mapping(managed_tun))]),
    };
    Ok((inject_dns, dns_hijack, Some(doc.dump(2))))
}

fn inspect_dns_state(root: &YamlNode, warnings: &mut Vec<String>) -> Result<DnsState, String> {
    let Some(dns_node) = root.get("dns") else {
        return Ok(DnsState::Absent);
    };
    let Some(entries) = dns_node.as_mapping() else {
        warnings.push(
            "订阅中的 dns 配置格式不是映射，TUN 将不劫持 DNS，域名规则可能不生效".to_string(),
        );
        return Ok(DnsState::Disabled);
    };
    let enable_node = entries.iter().find(|(k, _)| k == "enable").map(|(_, v)| v);
    let enabled = match enable_node {
        None => false,
        Some(node) => match node.as_bool() {
            Some(b) => b,
            None => return Err("dns.enable 必须为布尔值（true 或 false）".to_string()),
        },
    };
    if !enabled {
        warnings.push("订阅中的 dns 未启用，TUN 将不劫持 DNS，域名规则可能不生效".to_string());
        return Ok(DnsState::Disabled);
    }

    let Some(ns_node) = entries
        .iter()
        .find(|(k, _)| k == "nameserver")
        .map(|(_, v)| v)
    else {
        return Err("订阅启用了 dns，但缺少 dns.nameserver 列表".to_string());
    };
    let Some(ns_seq) = ns_node.as_sequence() else {
        return Err("dns.nameserver 必须为非空列表".to_string());
    };
    if ns_seq.is_empty()
        || ns_seq
            .iter()
            .any(|item| !item.is_scalar() || item.is_null())
    {
        return Err("dns.nameserver 必须为非空字符串列表".to_string());
    }
    Ok(DnsState::Enabled)
}

fn validate_tun_types(entries: &[(String, YamlNode)]) -> Result<(), String> {
    for (key, val) in entries {
        if val.is_null() {
            continue;
        }
        if key == "stack" {
            let Some(s) = val.as_str() else {
                return Err("tun.stack 必须为字符串".to_string());
            };
            if !matches!(s, "system" | "gvisor" | "mixed" | "mips") {
                return Err(format!(
                    "tun.stack 值“{s}”无效，仅支持 system、gvisor、mixed、mips"
                ));
            }
        } else if key == "dns-mode" {
            let Some(s) = val.as_str() else {
                return Err("tun.dns-mode 必须为字符串".to_string());
            };
            if !s.is_empty() && !matches!(s, "disabled" | "native" | "hijack") {
                return Err(format!(
                    "tun.dns-mode 值“{s}”无效，仅支持 disabled、native、hijack"
                ));
            }
        } else if TUN_INT_KEYS.contains(&key.as_str()) {
            match val.as_int() {
                Some(n) if n >= 0 => {}
                _ => return Err(format!("tun.{key} 必须为非负整数")),
            }
        } else if TUN_BOOL_KEYS.contains(&key.as_str()) {
            if val.as_bool().is_none() {
                return Err(format!("tun.{key} 必须为布尔值"));
            }
        } else if TUN_STRING_KEYS.contains(&key.as_str())
            && !matches!(
                val,
                YamlNode::Scalar {
                    scalar_type: ScalarType::String,
                    ..
                }
            )
        {
            return Err(format!("tun.{key} 必须为字符串"));
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn collect_prefixes(
    entries: &[(String, YamlNode)],
    canonical_key: &str,
    legacy_v4: &str,
    legacy_v6: &str,
    ipv6_enabled: bool,
    is_exclude: bool,
    inject_dns: bool,
    warnings: &mut Vec<String>,
) -> Result<Vec<String>, String> {
    let mut merged = Vec::new();
    let mut seen = HashSet::new();
    let mut used_legacy = false;
    let mut saw_ipv6 = false;
    let mut saw_default_route = false;

    for (key_name, is_legacy) in [(canonical_key, false), (legacy_v4, true), (legacy_v6, true)] {
        let Some((_, node)) = entries.iter().find(|(k, _)| k == key_name) else {
            continue;
        };
        if node.is_null() {
            continue;
        }
        let Some(seq) = node.as_sequence() else {
            return Err(format!("tun.{key_name} 必须为 IP/CIDR 列表"));
        };
        if is_legacy && !seq.is_empty() {
            used_legacy = true;
        }
        for item in seq {
            let Some(raw) = item.as_str() else {
                return Err(format!("tun.{key_name} 中存在非文本条目"));
            };
            let trimmed = raw.trim();
            let ip_kind = validate_ip_cidr(trimmed)
                .ok_or_else(|| format!("tun.{key_name} 包含无效的 IP/CIDR：“{trimmed}”"))?;
            if ip_kind == IpKind::V6 {
                saw_ipv6 = true;
            }
            if is_exclude && (trimmed == "0.0.0.0/0" || trimmed == "::/0") {
                saw_default_route = true;
            }
            if seen.insert(trimmed.to_string()) {
                merged.push(trimmed.to_string());
            }
        }
    }

    if used_legacy {
        warnings.push(format!(
            "已将旧版 {legacy_v4}/{legacy_v6} 自动合并到 tun.{canonical_key}"
        ));
    }
    if saw_default_route {
        warnings.push(
            "tun.route-exclude-address 包含默认路由（0.0.0.0/0 或 ::/0），可能导致 TUN 流量全部绕过"
                .to_string(),
        );
    }
    if saw_ipv6 && !ipv6_enabled {
        warnings.push(format!(
            "当前未启用 IPv6，tun.{canonical_key} 中的 IPv6 前缀可能不会生效"
        ));
    }
    if is_exclude && inject_dns && !merged.is_empty() {
        warnings.push(
            "TUN 自动注入了 fake-ip DNS：route-exclude-address 仅对直连 IP 生效，域名流量请使用 DIRECT 规则绕过"
                .to_string(),
        );
    }

    Ok(merged)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IpKind {
    V4,
    V6,
}

pub fn validate_ip_cidr(raw: &str) -> Option<IpKind> {
    let (addr_str, bits_str) = raw.split_once('/')?;
    if addr_str.is_empty() || bits_str.is_empty() || bits_str.contains('/') {
        return None;
    }
    if !bits_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let bits: u8 = bits_str.parse().ok()?;
    let ip: IpAddr = addr_str.parse().ok()?;
    match ip {
        IpAddr::V4(_) if bits <= 32 => Some(IpKind::V4),
        IpAddr::V6(_) if bits <= 128 => Some(IpKind::V6),
        _ => None,
    }
}

fn extract_top_level_key(line: &str) -> Option<&str> {
    if line.is_empty() || line.starts_with(' ') || line.starts_with('\t') || line.starts_with('#') {
        return None;
    }
    let colon = line.find(':')?;
    let mut key = line[..colon].trim();
    if key.len() >= 2
        && ((key.starts_with('\'') && key.ends_with('\''))
            || (key.starts_with('"') && key.ends_with('"')))
    {
        key = &key[1..key.len() - 1];
    }
    if key.is_empty() { None } else { Some(key) }
}

fn has_top_level_key(lines: &[String], target: &str) -> bool {
    lines
        .iter()
        .any(|line| extract_top_level_key(line) == Some(target))
}

fn remove_managed_keys(lines: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(lines.len());
    let mut skipping = false;
    let mut pending_blanks_and_comments: Vec<String> = Vec::new();

    for line in lines {
        if skipping {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                pending_blanks_and_comments.push(line.clone());
                continue;
            }
            if line.starts_with(' ') || line.starts_with('\t') {
                // Indented line belongs to the skipped top-level block; discard intervening comments/blanks too
                pending_blanks_and_comments.clear();
                continue;
            }
            if line.starts_with('#') {
                // Top-level comment: hold until we know whether block continues
                pending_blanks_and_comments.push(line.clone());
                continue;
            }
            // Non-indented, non-comment line terminates the skipped block
            skipping = false;
            out.append(&mut pending_blanks_and_comments);
        }

        if let Some(key) = extract_top_level_key(line)
            && MANAGED_TOP_KEYS.contains(&key)
        {
            skipping = true;
            pending_blanks_and_comments.clear();
            continue;
        }
        out.push(line.clone());
    }

    if skipping {
        // Keep trailing top-level comments that followed a removed block
        for line in pending_blanks_and_comments {
            if line.starts_with('#') {
                out.push(line);
            }
        }
    }
    out
}

fn strip_trailing_document_end(lines: &mut Vec<String>) {
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    // Walk backward skipping empty lines and comments to remove unindented `...`
    let mut idx = lines.len();
    let mut to_remove = Vec::new();
    while idx > 0 {
        idx -= 1;
        let line = &lines[idx];
        let trimmed = line.trim();
        if trimmed.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "..."
            || line.starts_with("... ")
            || line.starts_with("...\t")
            || line.starts_with("...#")
        {
            to_remove.push(idx);
            continue;
        }
        break;
    }
    for i in to_remove {
        lines.remove(i);
    }
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
}

fn render_fake_ip_dns(ipv6: bool) -> String {
    format!(
        "dns:\n  enable: true\n  ipv6: {}\n  listen: 127.0.0.1:1053\n  enhanced-mode: fake-ip\n  fake-ip-range: 198.18.0.1/16\n  fake-ip-filter:\n    - \"*.lan\"\n    - \"*.local\"\n    - \"+.msftconnecttest.com\"\n    - \"+.msftncsi.com\"\n  default-nameserver:\n    - 223.5.5.5\n    - 1.1.1.1\n  nameserver:\n    - https://doh.pub/dns-query\n    - https://dns.alidns.com/dns-query\n  proxy-server-nameserver:\n    - https://doh.pub/dns-query\n    - https://dns.alidns.com/dns-query\n",
        bool_str(ipv6)
    )
}

fn render_default_tun(dns_hijack: bool) -> String {
    if dns_hijack {
        "tun:\n  enable: true\n  stack: mips\n  auto-route: true\n  auto-detect-interface: true\n  dns-hijack:\n    - any:53\n    - tcp://any:53\n"
            .to_string()
    } else {
        "tun:\n  enable: true\n  stack: mips\n  auto-route: true\n  auto-detect-interface: true\n"
            .to_string()
    }
}

fn bool_str(b: bool) -> &'static str {
    if b { "true" } else { "false" }
}
