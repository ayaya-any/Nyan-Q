use crate::formatter::format_javascript;
use crate::{
    CompletionItem, CompletionKind, CompletionRequest, Diagnostic, DiagnosticSeverity,
    FormatResult, LanguageProvider,
};
use nyanq_scripting::engine::ScriptEngine;
use regex::Regex;
use std::sync::OnceLock;

pub struct JavaScriptLanguageProvider;

impl LanguageProvider for JavaScriptLanguageProvider {
    fn id(&self) -> &'static str {
        "javascript"
    }

    fn display_name(&self) -> &'static str {
        "JavaScript"
    }

    fn file_extensions(&self) -> &'static [&'static str] {
        &["js", "mjs", "cjs"]
    }

    fn line_comment_prefix(&self) -> &'static str {
        "// "
    }

    fn supports_formatting(&self) -> bool {
        true
    }

    fn format(&self, text: &str) -> FormatResult {
        format_javascript(text)
    }

    fn diagnose(&self, text: &str) -> Vec<Diagnostic> {
        if text.trim().is_empty() {
            return Vec::new();
        }
        if text.len() > 1024 * 1024 {
            return vec![Diagnostic {
                severity: DiagnosticSeverity::Warning,
                line: 0,
                column: 0,
                length: 1,
                message: "脚本超过 1 MB，已跳过实时语法检查".to_string(),
                source: "JavaScript".to_string(),
                code: String::new(),
            }];
        }

        if let Err(err) = ScriptEngine::validate_syntax(text) {
            return vec![Diagnostic {
                severity: DiagnosticSeverity::Error,
                line: err.line,
                column: err.column,
                length: 1,
                message: err.message,
                source: "JavaScript".to_string(),
                code: err.name,
            }];
        }

        let stripped = strip_js_comments_and_literals(text);
        if !has_main_definition(&stripped) {
            return vec![Diagnostic {
                severity: DiagnosticSeverity::Warning,
                line: 0,
                column: 0,
                length: 1,
                message: "脚本没有定义 main(config, profileName)，运行时会被拒绝".to_string(),
                source: "JavaScript".to_string(),
                code: String::new(),
            }];
        }

        Vec::new()
    }

    fn completions(&self, req: &CompletionRequest<'_>) -> Vec<CompletionItem> {
        let pos = req.byte_offset.min(req.text.len());
        let line_start = req.text[..pos].rfind('\n').map(|i| i + 1).unwrap_or(0);
        let before = &req.text[line_start..pos];

        static DNS_DOT_RE: OnceLock<Regex> = OnceLock::new();
        static DNS_BRACKET_RE: OnceLock<Regex> = OnceLock::new();
        static CFG_DOT_RE: OnceLock<Regex> = OnceLock::new();
        static CFG_BRACKET_RE: OnceLock<Regex> = OnceLock::new();
        static CONSOLE_RE: OnceLock<Regex> = OnceLock::new();
        static IDENT_RE: OnceLock<Regex> = OnceLock::new();

        let dns_dot = DNS_DOT_RE
            .get_or_init(|| Regex::new(r"\bconfig\s*\.\s*dns\s*\.\s*([A-Za-z0-9_-]*)$").unwrap());
        let dns_bracket = DNS_BRACKET_RE
            .get_or_init(|| Regex::new(r#"\bconfig\s*\.\s*dns\s*\[\s*(["'])([^"']*)$"#).unwrap());
        let cfg_dot =
            CFG_DOT_RE.get_or_init(|| Regex::new(r"\bconfig\s*\.\s*([A-Za-z0-9_-]*)$").unwrap());
        let cfg_bracket = CFG_BRACKET_RE
            .get_or_init(|| Regex::new(r#"\bconfig\s*\[\s*(["'])([^"']*)$"#).unwrap());
        let console_re =
            CONSOLE_RE.get_or_init(|| Regex::new(r"\bconsole\s*\.\s*([A-Za-z0-9_]*)$").unwrap());
        let ident_re = IDENT_RE.get_or_init(|| Regex::new(r"([A-Za-z0-9_$]*)$").unwrap());

        if let Some(caps) = dns_dot.captures(before) {
            return property_completions(JS_DNS_KEYS, &caps[1], true, None, 5, "Mihomo 配置字段");
        }
        if let Some(caps) = dns_bracket.captures(before) {
            return property_completions(
                JS_DNS_KEYS,
                &caps[2],
                false,
                Some(&caps[1]),
                5,
                "DNS 字段",
            );
        }
        if let Some(caps) = cfg_dot.captures(before) {
            return property_completions(
                JS_CONFIG_KEYS,
                &caps[1],
                true,
                None,
                10,
                "Mihomo 配置字段",
            );
        }
        if let Some(caps) = cfg_bracket.captures(before) {
            return property_completions(
                JS_CONFIG_KEYS,
                &caps[2],
                false,
                Some(&caps[1]),
                5,
                "Mihomo 配置字段",
            );
        }
        if let Some(caps) = console_re.captures(before) {
            return property_completions(
                &["log", "info", "warn", "error", "debug"],
                &caps[1],
                true,
                None,
                5,
                "控制台日志",
            );
        }

        let prefix = ident_re
            .captures(before)
            .map(|c| c.get(1).map(|m| m.as_str()).unwrap_or(""))
            .unwrap_or("");
        let lower = prefix.to_ascii_lowercase();

        let mut items = Vec::new();
        let main_snippet = "function main(config, profileName) {\n    \n    return config;\n}";
        items.push(CompletionItem {
            label: "main".to_string(),
            insert_text: main_snippet.to_string(),
            detail: "配置覆写入口函数".to_string(),
            documentation: String::new(),
            kind: CompletionKind::Snippet,
            priority: 1,
            cursor_offset: Some(main_snippet.find('\n').unwrap_or(0) + 5),
        });
        let async_snippet =
            "async function main(config, profileName) {\n    \n    return config;\n}";
        items.push(CompletionItem {
            label: "async main".to_string(),
            insert_text: async_snippet.to_string(),
            detail: "异步配置覆写入口".to_string(),
            documentation: String::new(),
            kind: CompletionKind::Snippet,
            priority: 2,
            cursor_offset: Some(async_snippet.find('\n').unwrap_or(0) + 5),
        });

        for call in ["console.log()", "console.warn()", "console.error()"] {
            items.push(CompletionItem {
                label: call.to_string(),
                insert_text: call.to_string(),
                detail: "脚本日志输出".to_string(),
                documentation: String::new(),
                kind: CompletionKind::Function,
                priority: 20,
                cursor_offset: Some(call.len() - 1),
            });
        }

        for kw in JS_KEYWORDS {
            items.push(CompletionItem {
                label: (*kw).to_string(),
                insert_text: (*kw).to_string(),
                detail: "JavaScript 关键字".to_string(),
                documentation: String::new(),
                kind: CompletionKind::Keyword,
                priority: 30,
                cursor_offset: None,
            });
        }

        for g in JS_GLOBALS {
            items.push(CompletionItem {
                label: (*g).to_string(),
                insert_text: (*g).to_string(),
                detail: "JavaScript 全局对象".to_string(),
                documentation: String::new(),
                kind: CompletionKind::Text,
                priority: 40,
                cursor_offset: None,
            });
        }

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
}

fn property_completions(
    keys: &[&str],
    prefix: &str,
    identifier_only: bool,
    closing_quote: Option<&str>,
    priority: i32,
    detail: &str,
) -> Vec<CompletionItem> {
    let lower = prefix.to_ascii_lowercase();
    let mut items = Vec::new();
    for &k in keys {
        if identifier_only && k.contains('-') {
            continue;
        }
        if !lower.is_empty() && !k.to_ascii_lowercase().starts_with(&lower) {
            continue;
        }
        let insert_text = match closing_quote {
            Some(q) => format!("{k}{q}]"),
            None => k.to_string(),
        };
        items.push(CompletionItem {
            label: k.to_string(),
            insert_text,
            detail: detail.to_string(),
            documentation: String::new(),
            kind: CompletionKind::Property,
            priority,
            cursor_offset: None,
        });
    }
    items
}

fn has_main_definition(stripped: &str) -> bool {
    static MAIN_PATTERNS: OnceLock<Vec<Regex>> = OnceLock::new();
    let patterns = MAIN_PATTERNS.get_or_init(|| {
        vec![
            Regex::new(r"\bfunction\s+main\b").unwrap(),
            Regex::new(r"\b(?:const|let|var)\s+main\s*=").unwrap(),
            Regex::new(r"\bglobalThis\s*\.\s*main\s*=").unwrap(),
            Regex::new(r"(?:^|[^.\w$])main\s*=\s*(?:(?:async\s+)?(?:function\b|[A-Za-z_$][\w$]*\s*=>)|(?:async\s*)?\()").unwrap(),
        ]
    });
    patterns.iter().any(|re| re.is_match(stripped))
}

const REGEX_KEYWORDS: &[&str] = &[
    "return",
    "case",
    "throw",
    "in",
    "of",
    "typeof",
    "void",
    "delete",
    "new",
    "else",
    "do",
    "yield",
    "await",
    "instanceof",
];

fn strip_js_comments_and_literals(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    let mut regex_allowed = true;

    while i < n {
        let ch = chars[i];
        // Line comment
        if ch == '/' && i + 1 < n && chars[i + 1] == '/' {
            i += 2;
            while i < n && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        // Block comment
        if ch == '/' && i + 1 < n && chars[i + 1] == '*' {
            i += 2;
            while i + 1 < n && !(chars[i] == '*' && chars[i + 1] == '/') {
                if chars[i] == '\n' {
                    out.push('\n');
                }
                i += 1;
            }
            if i + 1 < n {
                i += 2;
            } else {
                break;
            }
            continue;
        }
        // Strings and template literals
        if ch == '\'' || ch == '"' || ch == '`' {
            let quote = ch;
            out.push(' ');
            i += 1;
            while i < n {
                if chars[i] == '\\' {
                    i += 2;
                    continue;
                }
                if chars[i] == '\n' {
                    out.push('\n');
                }
                if chars[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            regex_allowed = false;
            continue;
        }
        // Regex literal
        if ch == '/' && regex_allowed {
            out.push(' ');
            i += 1;
            let mut in_class = false;
            while i < n && chars[i] != '\n' {
                if chars[i] == '\\' {
                    i += 2;
                    continue;
                }
                if chars[i] == '[' {
                    in_class = true;
                } else if chars[i] == ']' {
                    in_class = false;
                } else if chars[i] == '/' && !in_class {
                    i += 1;
                    while i < n && chars[i].is_ascii_alphabetic() {
                        i += 1;
                    }
                    break;
                }
                i += 1;
            }
            regex_allowed = false;
            continue;
        }
        // Identifiers/keywords
        if ch.is_ascii_alphabetic() || ch == '_' || ch == '$' {
            let start = i;
            while i < n && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '$')
            {
                out.push(chars[i]);
                i += 1;
            }
            let ident: String = chars[start..i].iter().collect();
            regex_allowed = REGEX_KEYWORDS.contains(&ident.as_str());
            continue;
        }
        if ch.is_ascii_digit() {
            while i < n && (chars[i].is_ascii_alphanumeric() || chars[i] == '.' || chars[i] == '_')
            {
                out.push(chars[i]);
                i += 1;
            }
            regex_allowed = false;
            continue;
        }
        if !ch.is_whitespace() {
            regex_allowed = !matches!(ch, ')' | ']');
        }
        out.push(ch);
        i += 1;
    }
    out
}

const JS_DNS_KEYS: &[&str] = &[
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
];

const JS_CONFIG_KEYS: &[&str] = &[
    "mixed-port",
    "port",
    "socks-port",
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
    "proxies",
    "proxy-groups",
    "proxy-providers",
    "rule-providers",
    "rules",
    "dns",
    "tun",
    "sniffer",
    "hosts",
    "profile",
    "experimental",
    "ntp",
    "listeners",
    "authentication",
];

const JS_KEYWORDS: &[&str] = &[
    "function",
    "const",
    "let",
    "var",
    "return",
    "if",
    "else",
    "for",
    "while",
    "do",
    "switch",
    "case",
    "break",
    "continue",
    "new",
    "typeof",
    "instanceof",
    "in",
    "of",
    "class",
    "extends",
    "try",
    "catch",
    "finally",
    "throw",
    "async",
    "await",
    "delete",
    "void",
    "this",
    "true",
    "false",
    "null",
    "undefined",
];

const JS_GLOBALS: &[&str] = &[
    "config",
    "profileName",
    "console",
    "JSON",
    "Object",
    "Array",
    "String",
    "Number",
    "Boolean",
    "Math",
    "Date",
    "Promise",
    "Map",
    "Set",
];
