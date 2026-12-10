use crate::formatter::format_yaml;
use crate::{
    CompletionItem, CompletionKind, CompletionRequest, Diagnostic, DiagnosticSeverity,
    FormatResult, LanguageProvider,
};
use nyanq_core::runtime_config::validate_ip_cidr;
use regex::Regex;
use saphyr_parser::{Event, Parser};
use std::collections::HashSet;
use std::sync::OnceLock;

const TUN_ROUTE_KEYS: &[&str] = &[
    "route-address",
    "route-exclude-address",
    "inet4-route-address",
    "inet6-route-address",
    "inet4-route-exclude-address",
    "inet6-route-exclude-address",
];

pub struct YamlLanguageProvider;

impl LanguageProvider for YamlLanguageProvider {
    fn id(&self) -> &'static str {
        "yaml"
    }

    fn display_name(&self) -> &'static str {
        "YAML"
    }

    fn file_extensions(&self) -> &'static [&'static str] {
        &["yaml", "yml"]
    }

    fn line_comment_prefix(&self) -> &'static str {
        "# "
    }

    fn supports_formatting(&self) -> bool {
        true
    }

    fn format(&self, text: &str) -> FormatResult {
        format_yaml(text)
    }

    fn diagnose(&self, text: &str) -> Vec<Diagnostic> {
        let stripped = text.strip_prefix('\u{FEFF}').unwrap_or(text);
        if stripped.trim().is_empty() {
            return Vec::new();
        }

        let mut diags: Vec<Diagnostic> = Vec::new();
        let mut documents = 0usize;
        let mut anchors: HashSet<usize> = HashSet::new();

        enum Frame {
            Mapping {
                keys: HashSet<String>,
                pending_key: String,
                expect_key: bool,
            },
            Sequence,
        }
        let mut stack: Vec<Frame> = Vec::new();

        let mut parser = Parser::new_from_str(stripped);
        for res in &mut parser {
            if diags.len() >= 100 {
                break;
            }
            let (ev, span) = match res {
                Ok(pair) => pair,
                Err(e) => {
                    let line = e.marker().line().saturating_sub(1);
                    let col = e.marker().col();
                    let msg = e.info();
                    diags.push(Diagnostic {
                        severity: DiagnosticSeverity::Error,
                        line,
                        column: col,
                        length: 1,
                        message: if msg.is_empty() {
                            "YAML 语法错误：无法解析 YAML".to_string()
                        } else {
                            format!("YAML 语法错误：{msg}")
                        },
                        source: "YAML".to_string(),
                        code: String::new(),
                    });
                    break;
                }
            };

            let line = span.start.line().saturating_sub(1);
            let col = span.start.col();

            match ev {
                Event::DocumentStart(_) => {
                    documents += 1;
                    if documents > 1 {
                        diags.push(Diagnostic {
                            severity: DiagnosticSeverity::Warning,
                            line,
                            column: col,
                            length: 1,
                            message: "编辑器只支持单个 YAML 文档".to_string(),
                            source: "YAML".to_string(),
                            code: String::new(),
                        });
                    }
                }
                Event::MappingStart(anchor_id, _) => {
                    if anchor_id != 0 {
                        anchors.insert(anchor_id);
                    }
                    if let Some(Frame::Mapping {
                        expect_key,
                        pending_key,
                        ..
                    }) = stack.last_mut()
                        && !*expect_key
                    {
                        *expect_key = true;
                        let _ = pending_key;
                    }
                    stack.push(Frame::Mapping {
                        keys: HashSet::new(),
                        pending_key: String::new(),
                        expect_key: true,
                    });
                }
                Event::MappingEnd => {
                    stack.pop();
                    if let Some(Frame::Mapping { pending_key, .. }) = stack.last_mut() {
                        pending_key.clear();
                    }
                }
                Event::SequenceStart(anchor_id, _) => {
                    if anchor_id != 0 {
                        anchors.insert(anchor_id);
                    }
                    if let Some(Frame::Mapping { expect_key, .. }) = stack.last_mut()
                        && !*expect_key
                    {
                        *expect_key = true;
                    }
                    stack.push(Frame::Sequence);
                }
                Event::SequenceEnd => {
                    stack.pop();
                    if let Some(Frame::Mapping { pending_key, .. }) = stack.last_mut() {
                        pending_key.clear();
                    }
                }
                Event::Alias(anchor_id) => {
                    if !anchors.contains(&anchor_id) {
                        diags.push(Diagnostic {
                            severity: DiagnosticSeverity::Error,
                            line,
                            column: col,
                            length: 1,
                            message: "YAML 别名引用了未定义的锚点".to_string(),
                            source: "YAML".to_string(),
                            code: String::new(),
                        });
                    }
                    if let Some(Frame::Mapping {
                        expect_key,
                        pending_key,
                        ..
                    }) = stack.last_mut()
                    {
                        *expect_key = !*expect_key;
                        if *expect_key {
                            pending_key.clear();
                        }
                    }
                }
                Event::Scalar(val, _, anchor_id, _) => {
                    if anchor_id != 0 {
                        anchors.insert(anchor_id);
                    }
                    let val_str = val.as_ref();
                    let len = val_str.chars().count().max(1);

                    // Check tun.* route list warnings before mutating mapping state
                    if stack.len() == 2
                        && let (
                            Some(Frame::Mapping {
                                pending_key: root_key,
                                ..
                            }),
                            Some(Frame::Mapping {
                                pending_key: tun_key,
                                expect_key,
                                ..
                            }),
                        ) = (stack.first(), stack.get(1))
                        && root_key == "tun"
                        && !*expect_key
                        && TUN_ROUTE_KEYS.contains(&tun_key.as_str())
                        && !val_str.is_empty()
                    {
                        diags.push(Diagnostic {
                            severity: DiagnosticSeverity::Warning,
                            line,
                            column: col,
                            length: len,
                            message: format!("tun.{tun_key} 应为 IP/CIDR 列表"),
                            source: "YAML".to_string(),
                            code: String::new(),
                        });
                    }

                    if stack.len() == 3
                        && let (
                            Some(Frame::Mapping {
                                pending_key: root_key,
                                ..
                            }),
                            Some(Frame::Mapping {
                                pending_key: tun_key,
                                ..
                            }),
                            Some(Frame::Sequence),
                        ) = (stack.first(), stack.get(1), stack.get(2))
                        && root_key == "tun"
                        && TUN_ROUTE_KEYS.contains(&tun_key.as_str())
                        && validate_ip_cidr(val_str.trim()).is_none()
                    {
                        diags.push(Diagnostic {
                            severity: DiagnosticSeverity::Warning,
                            line,
                            column: col,
                            length: len,
                            message: format!("tun.{tun_key} 的列表项“{val_str}”不是有效的 IP/CIDR"),
                            source: "YAML".to_string(),
                            code: String::new(),
                        });
                    }

                    if let Some(Frame::Mapping {
                        keys,
                        pending_key,
                        expect_key,
                    }) = stack.last_mut()
                    {
                        if *expect_key {
                            if val_str != "<<" && !keys.insert(val_str.to_string()) {
                                diags.push(Diagnostic {
                                    severity: DiagnosticSeverity::Warning,
                                    line,
                                    column: col,
                                    length: len,
                                    message: format!("映射键“{val_str}”重复出现"),
                                    source: "YAML".to_string(),
                                    code: String::new(),
                                });
                            }
                            *pending_key = val_str.to_string();
                            *expect_key = false;
                        } else {
                            *expect_key = true;
                            pending_key.clear();
                        }
                    }
                }
                _ => {}
            }
        }

        diags.sort_by_key(|d| (d.line, d.column));
        diags
    }

    fn completions(&self, req: &CompletionRequest<'_>) -> Vec<CompletionItem> {
        let pos = req.byte_offset.min(req.text.len());
        let line_start = req.text[..pos].rfind('\n').map(|i| i + 1).unwrap_or(0);
        let before = &req.text[line_start..pos];

        if before.trim_start().starts_with('#') || has_unclosed_double_quote(before) {
            return Vec::new();
        }

        let indent = leading_indent(before);
        let section = if indent == 0 {
            String::new()
        } else {
            find_current_section(&req.text[..line_start])
        };

        // 1. Value completion (`key: <prefix>`)
        static VALUE_RE: OnceLock<Regex> = OnceLock::new();
        let val_re = VALUE_RE.get_or_init(|| {
            Regex::new(r"^\s*(?:-\s*)?([A-Za-z0-9_.-]+)\s*:\s*(.*)$").expect("val re")
        });
        if let Some(caps) = val_re.captures(before) {
            let key = &caps[1];
            let val_prefix = caps[2].trim_start_matches(['"', '\'']);
            let mut options = Vec::new();
            if section == "proxy-groups" && key == "proxies" {
                options.extend(collect_named_entries(
                    &req.text[..line_start],
                    &["proxies", "proxy-groups"],
                ));
                for builtin in ["DIRECT", "REJECT"] {
                    if !options.iter().any(|x| x == builtin) {
                        options.push(builtin.to_string());
                    }
                }
            } else if section == "proxy-groups" && key == "use" {
                options.extend(collect_named_entries(
                    &req.text[..line_start],
                    &["proxy-providers"],
                ));
            } else {
                for opt in value_options(&section, key) {
                    options.push((*opt).to_string());
                }
            }
            return filter_items(
                options
                    .into_iter()
                    .map(|opt| CompletionItem {
                        label: opt.clone(),
                        insert_text: opt,
                        detail: "可选值".to_string(),
                        documentation: String::new(),
                        kind: CompletionKind::Value,
                        priority: 10,
                        cursor_offset: None,
                    })
                    .collect(),
                val_prefix,
            );
        }

        // 2. Rules snippet completion
        if section == "rules" && !before.contains(':') {
            let prefix = trailing_ident(before);
            const RULES: &[&str] = &[
                "DOMAIN-SUFFIX,",
                "DOMAIN,",
                "DOMAIN-KEYWORD,",
                "IP-CIDR,",
                "IP-CIDR6,",
                "GEOIP,",
                "GEOSITE,",
                "RULE-SET,",
                "PROCESS-NAME,",
                "MATCH,",
            ];
            return filter_items(
                RULES
                    .iter()
                    .map(|r| CompletionItem {
                        label: (*r).to_string(),
                        insert_text: (*r).to_string(),
                        detail: "Mihomo 规则".to_string(),
                        documentation: String::new(),
                        kind: CompletionKind::Snippet,
                        priority: 5,
                        cursor_offset: None,
                    })
                    .collect(),
                prefix,
            );
        }

        // 3. Key completion
        if before.contains(':') {
            return Vec::new();
        }
        let prefix = trailing_ident(before);
        let keys = if indent == 0 {
            ROOT_KEYS
        } else {
            keys_for_section(&section).unwrap_or(ROOT_KEYS)
        };
        filter_items(
            keys.iter()
                .map(|k| CompletionItem {
                    label: (*k).to_string(),
                    insert_text: format!("{k}: "),
                    detail: if section.is_empty() {
                        "Mihomo 顶层键".to_string()
                    } else {
                        format!("{section} 字段")
                    },
                    documentation: String::new(),
                    kind: CompletionKind::Property,
                    priority: 20,
                    cursor_offset: None,
                })
                .collect(),
            prefix,
        )
    }
}

fn has_unclosed_double_quote(s: &str) -> bool {
    let mut count = 0usize;
    let mut escaped = false;
    for ch in s.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            count += 1;
        }
    }
    count % 2 == 1
}

fn leading_indent(s: &str) -> usize {
    let mut n = 0;
    for ch in s.chars() {
        match ch {
            ' ' => n += 1,
            '\t' => n += 2,
            _ => break,
        }
    }
    n
}

fn trailing_ident(s: &str) -> &str {
    let bytes = s.as_bytes();
    let mut i = bytes.len();
    while i > 0 {
        let b = bytes[i - 1];
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.') {
            i -= 1;
        } else {
            break;
        }
    }
    &s[i..]
}

fn find_current_section(before_doc: &str) -> String {
    static SEC_RE: OnceLock<Regex> = OnceLock::new();
    let re = SEC_RE.get_or_init(|| Regex::new(r"^([A-Za-z0-9_.-]+)\s*:").expect("sec re"));
    let mut section = String::new();
    for line in before_doc.lines() {
        if let Some(caps) = re.captures(line) {
            section = caps[1].to_string();
        }
    }
    section
}

fn collect_named_entries(before_doc: &str, target_sections: &[&str]) -> Vec<String> {
    static SEC_RE: OnceLock<Regex> = OnceLock::new();
    static NAME_RE: OnceLock<Regex> = OnceLock::new();
    let sec_re = SEC_RE.get_or_init(|| Regex::new(r"^([A-Za-z0-9_.-]+)\s*:").expect("sec re"));
    let name_re = NAME_RE.get_or_init(|| {
        Regex::new(r#"^\s*(?:-\s+)?name\s*:\s*["']?([^"'\s].*?)["']?\s*$"#).expect("name re")
    });

    let mut cur_sec = String::new();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for line in before_doc.lines() {
        if let Some(caps) = sec_re.captures(line) {
            cur_sec = caps[1].to_string();
            continue;
        }
        if target_sections.contains(&cur_sec.as_str())
            && let Some(caps) = name_re.captures(line)
        {
            let name = caps[1].trim().to_string();
            if !name.is_empty() && seen.insert(name.clone()) {
                out.push(name);
            }
        }
    }
    out
}

fn filter_items(mut items: Vec<CompletionItem>, prefix: &str) -> Vec<CompletionItem> {
    let lower = prefix.to_ascii_lowercase();
    if !lower.is_empty() {
        items.retain(|it| it.label.to_ascii_lowercase().starts_with(&lower));
    }
    items.sort_by(|a, b| {
        a.priority
            .cmp(&b.priority)
            .then_with(|| a.label.cmp(&b.label))
    });
    items
}

fn value_options(section: &str, key: &str) -> &'static [&'static str] {
    match (section, key) {
        ("", "mode") => &["rule", "global", "direct"],
        ("", "log-level") => &["info", "warning", "debug", "error", "silent"],
        ("", "find-process-mode") => &["always", "strict", "off"],
        (
            "",
            "allow-lan" | "ipv6" | "unified-delay" | "tcp-concurrent" | "geodata-mode"
            | "geo-auto-update",
        ) => &["true", "false"],
        ("dns", "enhanced-mode") => &["fake-ip", "redir-host", "normal"],
        (
            "dns",
            "enable" | "ipv6" | "respect-rules" | "use-hosts" | "use-system-hosts" | "prefer-h3",
        ) => &["true", "false"],
        ("tun", "stack") => &["system", "gvisor", "mixed", "mips"],
        ("tun", "enable" | "auto-route" | "auto-detect-interface" | "strict-route" | "gso") => {
            &["true", "false"]
        }
        ("sniffer", "enable" | "force-dns-mapping" | "parse-pure-ip" | "override-destination") => {
            &["true", "false"]
        }
        ("proxy-groups", "type") => &["select", "url-test", "fallback", "load-balance", "relay"],
        ("proxy-groups", "lazy" | "hidden" | "disable-udp") => &["true", "false"],
        ("proxies", "type") => &[
            "ss",
            "vmess",
            "vless",
            "trojan",
            "hysteria",
            "hysteria2",
            "tuic",
            "snell",
            "socks5",
            "http",
            "wireguard",
            "anytls",
            "direct",
        ],
        ("proxies", "tls" | "udp" | "skip-cert-verify") => &["true", "false"],
        ("proxies", "network") => &["tcp", "ws", "grpc", "h2", "http"],
        ("rule-providers" | "proxy-providers", "type") => &["http", "file", "inline"],
        ("rule-providers" | "proxy-providers", "behavior") => &["domain", "ipcidr", "classical"],
        ("rule-providers" | "proxy-providers", "lazy") => &["true", "false"],
        ("profile", "store-selected") => &["true", "false"],
        _ => &[],
    }
}

fn keys_for_section(section: &str) -> Option<&'static [&'static str]> {
    match section {
        "dns" => Some(DNS_KEYS),
        "tun" => Some(TUN_KEYS),
        "sniffer" => Some(SNIFFER_KEYS),
        "proxy-groups" => Some(PROXY_GROUP_KEYS),
        "proxies" => Some(PROXY_KEYS),
        "rule-providers" | "proxy-providers" => Some(PROVIDER_KEYS),
        "profile" => Some(PROFILE_KEYS),
        "experimental" => Some(EXPERIMENTAL_KEYS),
        _ => None,
    }
}

const ROOT_KEYS: &[&str] = &[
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
    "secret",
    "unified-delay",
    "tcp-concurrent",
    "find-process-mode",
    "geodata-mode",
    "geo-auto-update",
    "geo-update-interval",
    "global-client-fingerprint",
    "interface-name",
    "routing-mark",
    "proxies",
    "proxy-groups",
    "proxy-providers",
    "rule-providers",
    "rules",
    "hosts",
    "dns",
    "tun",
    "sniffer",
    "profile",
    "experimental",
    "ntp",
    "listeners",
    "authentication",
];

const DNS_KEYS: &[&str] = &[
    "enable",
    "ipv6",
    "listen",
    "enhanced-mode",
    "fake-ip-range",
    "fake-ip-filter",
    "default-nameserver",
    "nameserver",
    "fallback",
    "fallback-filter",
    "nameserver-policy",
    "proxy-server-nameserver",
    "respect-rules",
    "use-hosts",
    "use-system-hosts",
    "prefer-h3",
    "cache-algorithm",
];

const TUN_KEYS: &[&str] = &[
    "enable",
    "stack",
    "device",
    "auto-route",
    "auto-detect-interface",
    "dns-hijack",
    "strict-route",
    "mtu",
    "gso",
    "gso-max-size",
    "route-address",
    "route-exclude-address",
    "include-uid",
    "exclude-uid",
    "include-package",
    "exclude-package",
];

const SNIFFER_KEYS: &[&str] = &[
    "enable",
    "force-dns-mapping",
    "parse-pure-ip",
    "override-destination",
    "sniff",
    "force-domain",
    "skip-domain",
    "skip-src-address",
    "skip-dst-address",
];

const PROXY_GROUP_KEYS: &[&str] = &[
    "name",
    "type",
    "proxies",
    "use",
    "url",
    "interval",
    "tolerance",
    "lazy",
    "timeout",
    "max-failed-times",
    "expected-status",
    "hidden",
    "icon",
    "disable-udp",
    "filter",
    "strategy",
];

const PROXY_KEYS: &[&str] = &[
    "name",
    "type",
    "server",
    "port",
    "cipher",
    "password",
    "uuid",
    "alterId",
    "flow",
    "tls",
    "servername",
    "sni",
    "alpn",
    "skip-cert-verify",
    "fingerprint",
    "client-fingerprint",
    "network",
    "ws-opts",
    "grpc-opts",
    "reality-opts",
    "plugin",
    "plugin-opts",
    "udp",
    "up",
    "down",
    "dialer-proxy",
    "interface-name",
    "routing-mark",
    "ip-version",
    "ports",
    "username",
    "obfs",
    "obfs-password",
    "protocol",
    "protocol-param",
    "smux",
];

const PROVIDER_KEYS: &[&str] = &[
    "type",
    "behavior",
    "url",
    "path",
    "interval",
    "proxy",
    "size-limit",
    "header",
    "health-check",
    "lazy",
    "format",
    "payload",
];

const PROFILE_KEYS: &[&str] = &["store-selected", "store-fake-ip", "tracing"];

const EXPERIMENTAL_KEYS: &[&str] = &[
    "sniff-tls-sni",
    "quic-go-disable-gso",
    "dialer-ip4p-convert",
];
