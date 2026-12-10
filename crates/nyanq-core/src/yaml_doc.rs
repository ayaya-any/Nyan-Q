use regex::Regex;
use saphyr_parser::{Event, Parser, ScalarStyle as SaphyrStyle, Tag};
use std::collections::HashMap;
use std::sync::OnceLock;

pub const MAX_YAML_DEPTH: usize = 64;
pub const MAX_YAML_NODES: usize = 200_000;
const MAX_DIFF_PATH_LEN: usize = 512;
const MAX_DIFF_SUMMARY_LEN: usize = 300;
const MAX_LCS_CELLS: usize = 2_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScalarType {
    Null,
    Bool,
    Int,
    Double,
    String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Plain,
    SingleQuoted,
    DoubleQuoted,
    Literal,
    Folded,
}

impl From<SaphyrStyle> for Style {
    fn from(s: SaphyrStyle) -> Self {
        match s {
            SaphyrStyle::Plain => Self::Plain,
            SaphyrStyle::SingleQuoted => Self::SingleQuoted,
            SaphyrStyle::DoubleQuoted => Self::DoubleQuoted,
            SaphyrStyle::Literal => Self::Literal,
            SaphyrStyle::Folded => Self::Folded,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum YamlNode {
    Null {
        tag: Option<String>,
    },
    Scalar {
        scalar_type: ScalarType,
        style: Style,
        value: String,
        tag: Option<String>,
    },
    Sequence {
        items: Vec<YamlNode>,
        tag: Option<String>,
    },
    Mapping {
        entries: Vec<(String, YamlNode)>,
        tag: Option<String>,
    },
}

impl YamlNode {
    pub fn null() -> Self {
        Self::Null { tag: None }
    }

    pub fn bool(v: bool) -> Self {
        Self::Scalar {
            scalar_type: ScalarType::Bool,
            style: Style::Plain,
            value: if v { "true" } else { "false" }.to_string(),
            tag: None,
        }
    }

    pub fn int(v: i64) -> Self {
        Self::Scalar {
            scalar_type: ScalarType::Int,
            style: Style::Plain,
            value: v.to_string(),
            tag: None,
        }
    }

    pub fn double(v: f64) -> Self {
        Self::Scalar {
            scalar_type: ScalarType::Double,
            style: Style::Plain,
            value: format_double(v),
            tag: None,
        }
    }

    pub fn string(v: impl Into<String>) -> Self {
        Self::Scalar {
            scalar_type: ScalarType::String,
            style: Style::Plain,
            value: v.into(),
            tag: None,
        }
    }

    pub fn sequence(items: Vec<YamlNode>) -> Self {
        Self::Sequence { items, tag: None }
    }

    pub fn mapping(entries: Vec<(String, YamlNode)>) -> Self {
        Self::Mapping { entries, tag: None }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null { .. })
    }

    pub fn is_scalar(&self) -> bool {
        matches!(self, Self::Null { .. } | Self::Scalar { .. })
    }

    pub fn is_sequence(&self) -> bool {
        matches!(self, Self::Sequence { .. })
    }

    pub fn is_mapping(&self) -> bool {
        matches!(self, Self::Mapping { .. })
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Scalar { value, .. } => Some(value.as_str()),
            Self::Null { .. } => Some("null"),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Scalar {
                scalar_type: ScalarType::Bool,
                value,
                ..
            } => Some(value == "true"),
            _ => None,
        }
    }

    pub fn as_int(&self) -> Option<i64> {
        match self {
            Self::Scalar {
                scalar_type: ScalarType::Int,
                value,
                ..
            } => value.parse::<i64>().ok(),
            _ => None,
        }
    }

    pub fn as_sequence(&self) -> Option<&[YamlNode]> {
        match self {
            Self::Sequence { items, .. } => Some(items),
            _ => None,
        }
    }

    pub fn as_mapping(&self) -> Option<&[(String, YamlNode)]> {
        match self {
            Self::Mapping { entries, .. } => Some(entries),
            _ => None,
        }
    }

    pub fn as_mapping_mut(&mut self) -> Option<&mut Vec<(String, YamlNode)>> {
        match self {
            Self::Mapping { entries, .. } => Some(entries),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&YamlNode> {
        let entries = self.as_mapping()?;
        entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn set(&mut self, key: impl Into<String>, value: YamlNode) {
        let key = key.into();
        if let Self::Mapping { entries, .. } = self {
            if let Some((_, existing)) = entries.iter_mut().find(|(k, _)| k == &key) {
                *existing = value;
            } else {
                entries.push((key, value));
            }
        }
    }

    pub fn remove(&mut self, key: &str) -> Option<YamlNode> {
        if let Self::Mapping { entries, .. } = self
            && let Some(pos) = entries.iter().position(|(k, _)| k == key)
        {
            return Some(entries.remove(pos).1);
        }
        None
    }

    pub fn count_nodes(&self, limit: usize) -> usize {
        let mut count = 1usize;
        if count > limit {
            return count;
        }
        match self {
            Self::Sequence { items, .. } => {
                for item in items {
                    count = count.saturating_add(item.count_nodes(limit.saturating_sub(count)));
                    if count > limit {
                        return count;
                    }
                }
            }
            Self::Mapping { entries, .. } => {
                for (_, v) in entries {
                    // Key + value subtree
                    count = count.saturating_add(1);
                    if count > limit {
                        return count;
                    }
                    count = count.saturating_add(v.count_nodes(limit.saturating_sub(count)));
                    if count > limit {
                        return count;
                    }
                }
            }
            Self::Null { .. } | Self::Scalar { .. } => {}
        }
        count
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct YamlDocument {
    pub root: YamlNode,
}

impl YamlDocument {
    pub fn parse(input: &str) -> Result<Self, String> {
        let stripped = input.strip_prefix('\u{FEFF}').unwrap_or(input);
        if stripped.trim().is_empty() {
            return Err("YAML 配置为空".to_string());
        }

        let mut parser = Parser::new_from_str(stripped);
        let mut ctx = ParseCtx {
            nodes: 0,
            anchors: HashMap::new(),
        };

        let mut documents = 0usize;
        let mut root: Option<YamlNode> = None;

        while let Some(res) = parser.next() {
            let (ev, span) = res.map_err(|e| {
                format!(
                    "YAML 语法错误（第 {} 行第 {} 列）：{}",
                    e.marker().line(),
                    e.marker().col() + 1,
                    e.info()
                )
            })?;
            match ev {
                Event::StreamStart | Event::Nothing | Event::DocumentEnd => {}
                Event::StreamEnd => break,
                Event::DocumentStart(_) => {
                    documents += 1;
                    if documents > 1 {
                        return Err("配置中包含多个 YAML 文档，仅支持单个文档".to_string());
                    }
                    let node = parse_node(&mut parser, &mut ctx, 0)?;
                    root = Some(node);
                }
                _ => {
                    return Err(format!(
                        "YAML 结构异常（第 {} 行）：未预期的事件",
                        span.start.line()
                    ));
                }
            }
        }

        match root {
            Some(node) => Ok(Self { root: node }),
            None => Err("YAML 配置为空".to_string()),
        }
    }

    pub fn dump(&self, indent: usize) -> String {
        let indent = indent.clamp(2, 8);
        let mut out = String::new();
        emit_node(&self.root, 0, indent, false, &mut out);
        if !out.ends_with('\n') {
            out.push('\n');
        }
        out
    }
}

struct ParseCtx {
    nodes: usize,
    anchors: HashMap<usize, YamlNode>,
}

impl ParseCtx {
    fn bump(&mut self, n: usize) -> Result<(), String> {
        self.nodes = self.nodes.saturating_add(n);
        if self.nodes > MAX_YAML_NODES {
            return Err(format!(
                "YAML 节点数量超过上限（最多 {MAX_YAML_NODES} 个节点）"
            ));
        }
        Ok(())
    }
}

fn parse_node<'a>(
    parser: &mut Parser<'a, saphyr_parser::StrInput<'a>>,
    ctx: &mut ParseCtx,
    depth: usize,
) -> Result<YamlNode, String> {
    if depth > MAX_YAML_DEPTH {
        return Err(format!("YAML 嵌套深度超过上限（{MAX_YAML_DEPTH}）"));
    }
    let Some(res) = parser.next() else {
        return Err("YAML 文档意外结束".to_string());
    };
    let (ev, _span) = res.map_err(|e| {
        format!(
            "YAML 语法错误（第 {} 行第 {} 列）：{}",
            e.marker().line(),
            e.marker().col() + 1,
            e.info()
        )
    })?;
    parse_event(ev, parser, ctx, depth)
}

fn parse_event<'a>(
    ev: Event<'a>,
    parser: &mut Parser<'a, saphyr_parser::StrInput<'a>>,
    ctx: &mut ParseCtx,
    depth: usize,
) -> Result<YamlNode, String> {
    if depth > MAX_YAML_DEPTH {
        return Err(format!("YAML 嵌套深度超过上限（{MAX_YAML_DEPTH}）"));
    }
    match ev {
        Event::Scalar(value, style, anchor_id, tag) => {
            ctx.bump(1)?;
            let node = resolve_scalar(&value, style.into(), tag.as_deref());
            if anchor_id != 0 {
                ctx.anchors.insert(anchor_id, node.clone());
            }
            Ok(node)
        }
        Event::Alias(anchor_id) => {
            let Some(target) = ctx.anchors.get(&anchor_id).cloned() else {
                return Err("YAML 别名引用了未定义的锚点".to_string());
            };
            let remaining = MAX_YAML_NODES.saturating_sub(ctx.nodes);
            let subtree = target.count_nodes(remaining.saturating_add(1));
            ctx.bump(subtree)?;
            Ok(target)
        }
        Event::SequenceStart(anchor_id, tag) => {
            ctx.bump(1)?;
            let mut items = Vec::new();
            loop {
                let Some(res) = parser.next() else {
                    return Err("YAML 序列未闭合".to_string());
                };
                let (next_ev, _) = res.map_err(|e| {
                    format!(
                        "YAML 语法错误（第 {} 行第 {} 列）：{}",
                        e.marker().line(),
                        e.marker().col() + 1,
                        e.info()
                    )
                })?;
                if matches!(next_ev, Event::SequenceEnd) {
                    break;
                }
                items.push(parse_event(next_ev, parser, ctx, depth + 1)?);
            }
            let node = YamlNode::Sequence {
                items,
                tag: custom_tag(tag.as_deref()),
            };
            if anchor_id != 0 {
                ctx.anchors.insert(anchor_id, node.clone());
            }
            Ok(node)
        }
        Event::MappingStart(anchor_id, tag) => {
            ctx.bump(1)?;
            let mut entries: Vec<(String, YamlNode)> = Vec::new();
            loop {
                let Some(res) = parser.next() else {
                    return Err("YAML 映射未闭合".to_string());
                };
                let (key_ev, _) = res.map_err(|e| {
                    format!(
                        "YAML 语法错误（第 {} 行第 {} 列）：{}",
                        e.marker().line(),
                        e.marker().col() + 1,
                        e.info()
                    )
                })?;
                if matches!(key_ev, Event::MappingEnd) {
                    break;
                }
                let key_node = parse_event(key_ev, parser, ctx, depth + 1)?;
                if !key_node.is_scalar() {
                    return Err("YAML 映射键必须为标量".to_string());
                }
                let key_str = key_node.as_str().unwrap_or("").to_string();
                let val_node = parse_node(parser, ctx, depth + 1)?;
                if key_str == "<<" {
                    entries.push((key_str, val_node));
                } else if let Some((_, existing)) = entries.iter_mut().find(|(k, _)| k == &key_str)
                {
                    *existing = val_node;
                } else {
                    entries.push((key_str, val_node));
                }
            }
            let expanded = expand_merge_keys(entries, ctx)?;
            let node = YamlNode::Mapping {
                entries: expanded,
                tag: custom_tag(tag.as_deref()),
            };
            if anchor_id != 0 {
                ctx.anchors.insert(anchor_id, node.clone());
            }
            Ok(node)
        }
        Event::DocumentEnd | Event::StreamEnd => Ok(YamlNode::null()),
        _ => Err("YAML 文档中出现未预期的结构事件".to_string()),
    }
}

fn expand_merge_keys(
    raw: Vec<(String, YamlNode)>,
    ctx: &mut ParseCtx,
) -> Result<Vec<(String, YamlNode)>, String> {
    if !raw.iter().any(|(k, _)| k == "<<") {
        return Ok(raw);
    }

    let mut explicit: Vec<(String, YamlNode)> = Vec::new();
    let mut merge_sources: Vec<Vec<(String, YamlNode)>> = Vec::new();

    for (k, v) in raw {
        if k == "<<" {
            match v {
                YamlNode::Mapping { entries, .. } => merge_sources.push(entries),
                YamlNode::Sequence { items, .. } => {
                    for item in items {
                        match item {
                            YamlNode::Mapping { entries, .. } => merge_sources.push(entries),
                            _ => {
                                return Err("YAML 合并键 << 的列表项必须为映射".to_string());
                            }
                        }
                    }
                }
                _ => {
                    return Err("YAML 合并键 << 只能引用映射或映射列表".to_string());
                }
            }
        } else {
            explicit.push((k, v));
        }
    }

    // Explicit keys win; earlier << wins over later <<; new keys append in source order.
    for src in merge_sources {
        for (k, v) in src {
            if !explicit.iter().any(|(ek, _)| ek == &k) {
                let remaining = MAX_YAML_NODES.saturating_sub(ctx.nodes);
                let add = 1 + v.count_nodes(remaining.saturating_add(1));
                ctx.bump(add)?;
                explicit.push((k, v));
            }
        }
    }
    Ok(explicit)
}

fn custom_tag(tag: Option<&Tag>) -> Option<String> {
    let t = tag?;
    if t.is_yaml_core_schema() {
        None
    } else {
        Some(t.to_string())
    }
}

fn resolve_scalar(raw: &str, style: Style, tag: Option<&Tag>) -> YamlNode {
    if let Some(t) = tag {
        if !t.is_yaml_core_schema() {
            return YamlNode::Scalar {
                scalar_type: ScalarType::String,
                style,
                value: raw.to_string(),
                tag: Some(t.to_string()),
            };
        }
        match t.suffix.as_str() {
            "str" | "timestamp" | "binary" => {
                return YamlNode::Scalar {
                    scalar_type: ScalarType::String,
                    style,
                    value: raw.to_string(),
                    tag: None,
                };
            }
            "null" => return YamlNode::null(),
            "bool" => {
                if let Some(b) = parse_yaml_bool(raw) {
                    return YamlNode::bool(b);
                }
                return YamlNode::Scalar {
                    scalar_type: ScalarType::String,
                    style,
                    value: raw.to_string(),
                    tag: None,
                };
            }
            "int" => {
                if let Some(n) = parse_yaml_int(raw) {
                    return YamlNode::int(n);
                }
                return YamlNode::Scalar {
                    scalar_type: ScalarType::String,
                    style,
                    value: raw.to_string(),
                    tag: None,
                };
            }
            "float" => {
                if let Ok(f) = raw.parse::<f64>()
                    && f.is_finite()
                {
                    return YamlNode::double(f);
                }
                return YamlNode::Scalar {
                    scalar_type: ScalarType::String,
                    style,
                    value: raw.to_string(),
                    tag: None,
                };
            }
            _ => {}
        }
    }

    if style != Style::Plain {
        return YamlNode::Scalar {
            scalar_type: ScalarType::String,
            style,
            value: raw.to_string(),
            tag: None,
        };
    }

    if is_yaml_null(raw) {
        return YamlNode::null();
    }
    if let Some(b) = parse_yaml_bool(raw) {
        return YamlNode::bool(b);
    }
    if let Some(n) = parse_yaml_int(raw) {
        return YamlNode::int(n);
    }
    if looks_like_float(raw)
        && let Ok(f) = raw.parse::<f64>()
        && f.is_finite()
    {
        return YamlNode::double(f);
    }
    YamlNode::Scalar {
        scalar_type: ScalarType::String,
        style: Style::Plain,
        value: raw.to_string(),
        tag: None,
    }
}

fn is_yaml_null(raw: &str) -> bool {
    raw.is_empty() || raw == "~" || raw.eq_ignore_ascii_case("null")
}

fn parse_yaml_bool(raw: &str) -> Option<bool> {
    if raw.eq_ignore_ascii_case("true")
        || raw.eq_ignore_ascii_case("yes")
        || raw.eq_ignore_ascii_case("on")
    {
        Some(true)
    } else if raw.eq_ignore_ascii_case("false")
        || raw.eq_ignore_ascii_case("no")
        || raw.eq_ignore_ascii_case("off")
    {
        Some(false)
    } else {
        None
    }
}

pub fn parse_yaml_int(raw: &str) -> Option<i64> {
    if raw.is_empty() {
        return None;
    }
    let clean: String = raw.chars().filter(|&c| c != '_').collect();
    if clean.is_empty() {
        return None;
    }
    let (neg, body) = if let Some(rest) = clean.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = clean.strip_prefix('+') {
        (false, rest)
    } else {
        (false, clean.as_str())
    };
    if body.is_empty() {
        return None;
    }
    let (radix, digits) =
        if let Some(d) = body.strip_prefix("0x").or_else(|| body.strip_prefix("0X")) {
            (16, d)
        } else if let Some(d) = body.strip_prefix("0o").or_else(|| body.strip_prefix("0O")) {
            (8, d)
        } else if let Some(d) = body.strip_prefix("0b").or_else(|| body.strip_prefix("0B")) {
            (2, d)
        } else {
            (10, body)
        };
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    let unsigned = u64::from_str_radix(digits, radix).ok()?;
    if neg {
        if unsigned == (i64::MAX as u64) + 1 {
            Some(i64::MIN)
        } else if unsigned <= i64::MAX as u64 {
            Some(-(unsigned as i64))
        } else {
            None
        }
    } else if unsigned <= i64::MAX as u64 {
        Some(unsigned as i64)
    } else {
        None
    }
}

pub fn looks_like_float(raw: &str) -> bool {
    static FLOAT_RE: OnceLock<Regex> = OnceLock::new();
    let re = FLOAT_RE.get_or_init(|| {
        Regex::new(
            r"^[-+]?(?:(?:[0-9][0-9_]*)?\.[0-9_]+|[0-9][0-9_]*\.)(?:[eE][-+]?[0-9]+)?$|^[-+]?[0-9][0-9_]*[eE][-+]?[0-9]+$",
        )
        .expect("float regex")
    });
    re.is_match(raw)
}

pub fn format_double(v: f64) -> String {
    let mut s = format!("{v}");
    if !s.contains('.') && !s.contains('e') && !s.contains('E') {
        s.push_str(".0");
    }
    s
}

pub fn is_plain_safe(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    let bytes = text.as_bytes();
    if bytes.first().is_some_and(|b| b.is_ascii_whitespace())
        || bytes.last().is_some_and(|b| b.is_ascii_whitespace())
    {
        return false;
    }
    for ch in text.chars() {
        if ch == '\n' || ch == '\r' || ch == '\t' || (ch as u32) < 0x20 {
            return false;
        }
    }
    if let Some(first) = text.chars().next()
        && matches!(
            first,
            '-' | '?'
                | ':'
                | ','
                | '['
                | ']'
                | '{'
                | '}'
                | '#'
                | '&'
                | '*'
                | '!'
                | '|'
                | '>'
                | '\''
                | '"'
                | '%'
                | '@'
                | '`'
        )
    {
        return false;
    }
    if text.starts_with("---") || text.starts_with("...") {
        return false;
    }
    if text.contains(": ") || text.contains(" #") || text.ends_with(':') {
        return false;
    }
    if is_yaml_null(text)
        || parse_yaml_bool(text).is_some()
        || parse_yaml_int(text).is_some()
        || looks_like_float(text)
    {
        return false;
    }
    true
}

fn push_indent(out: &mut String, spaces: usize) {
    for _ in 0..spaces {
        out.push(' ');
    }
}

fn emit_double_quoted(text: &str, out: &mut String) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn emit_single_quoted(text: &str, out: &mut String) {
    out.push('\'');
    for ch in text.chars() {
        if ch == '\'' {
            out.push_str("''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
}

fn emit_block_scalar(
    text: &str,
    indicator: char,
    base_indent: usize,
    indent_step: usize,
    out: &mut String,
) {
    let chomp = if text.ends_with("\n\n") {
        "+"
    } else if text.ends_with('\n') {
        ""
    } else {
        "-"
    };
    let content_indent = base_indent + indent_step;
    out.push(indicator);
    out.push_str(chomp);
    out.push('\n');
    let body = text.strip_suffix('\n').unwrap_or(text);
    for line in body.split('\n') {
        if !line.is_empty() {
            push_indent(out, content_indent);
            out.push_str(line);
        }
        out.push('\n');
    }
}

fn emit_key(key: &str, out: &mut String) {
    if is_plain_safe(key) {
        out.push_str(key);
    } else {
        emit_double_quoted(key, out);
    }
}

fn emit_scalar(
    scalar_type: ScalarType,
    style: Style,
    value: &str,
    tag: Option<&str>,
    base_indent: usize,
    indent_step: usize,
    out: &mut String,
) {
    if let Some(t) = tag {
        out.push_str(t);
        out.push(' ');
    }
    if scalar_type != ScalarType::String {
        out.push_str(value);
        out.push('\n');
        return;
    }
    let has_newline = value.contains('\n');
    if has_newline && !value.contains('\r') {
        match style {
            Style::Folded => emit_block_scalar(value, '>', base_indent, indent_step, out),
            Style::DoubleQuoted => {
                emit_double_quoted(value, out);
                out.push('\n');
            }
            _ => emit_block_scalar(value, '|', base_indent, indent_step, out),
        }
        return;
    }
    if !has_newline && style == Style::SingleQuoted && !value.chars().any(|c| (c as u32) < 0x20) {
        emit_single_quoted(value, out);
        out.push('\n');
        return;
    }
    if style == Style::DoubleQuoted {
        emit_double_quoted(value, out);
        out.push('\n');
        return;
    }
    if is_plain_safe(value) {
        out.push_str(value);
        out.push('\n');
    } else {
        emit_double_quoted(value, out);
        out.push('\n');
    }
}

fn emit_node(
    node: &YamlNode,
    level_indent: usize,
    indent_step: usize,
    inline_first: bool,
    out: &mut String,
) {
    match node {
        YamlNode::Null { tag } => {
            if !inline_first {
                push_indent(out, level_indent);
            }
            if let Some(t) = tag {
                out.push_str(t);
                out.push(' ');
            }
            out.push_str("null\n");
        }
        YamlNode::Scalar {
            scalar_type,
            style,
            value,
            tag,
        } => {
            if !inline_first {
                push_indent(out, level_indent);
            }
            emit_scalar(
                *scalar_type,
                *style,
                value,
                tag.as_deref(),
                level_indent,
                indent_step,
                out,
            );
        }
        YamlNode::Sequence { items, tag } => {
            if items.is_empty() {
                if !inline_first {
                    push_indent(out, level_indent);
                }
                if let Some(t) = tag {
                    out.push_str(t);
                    out.push(' ');
                }
                out.push_str("[]\n");
                return;
            }
            if let Some(t) = tag {
                if !inline_first {
                    push_indent(out, level_indent);
                }
                out.push_str(t);
                out.push('\n');
            }
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 || !inline_first || tag.is_some() {
                    push_indent(out, level_indent);
                }
                match item {
                    YamlNode::Null { .. } | YamlNode::Scalar { .. } => {
                        out.push_str("- ");
                        emit_node(item, level_indent + indent_step, indent_step, true, out);
                    }
                    YamlNode::Sequence { items: inner, .. } if inner.is_empty() => {
                        out.push_str("- []\n");
                    }
                    YamlNode::Mapping { entries, .. } if entries.is_empty() => {
                        out.push_str("- {}\n");
                    }
                    YamlNode::Mapping { entries, tag: mtag } if mtag.is_none() => {
                        out.push_str("- ");
                        let child_indent = level_indent + 2;
                        for (eidx, (k, v)) in entries.iter().enumerate() {
                            if eidx > 0 {
                                push_indent(out, child_indent);
                            }
                            emit_mapping_entry(k, v, child_indent, indent_step, out);
                        }
                    }
                    _ => {
                        out.push_str("-\n");
                        emit_node(item, level_indent + indent_step, indent_step, false, out);
                    }
                }
            }
        }
        YamlNode::Mapping { entries, tag } => {
            if entries.is_empty() {
                if !inline_first {
                    push_indent(out, level_indent);
                }
                if let Some(t) = tag {
                    out.push_str(t);
                    out.push(' ');
                }
                out.push_str("{}\n");
                return;
            }
            if let Some(t) = tag {
                if !inline_first {
                    push_indent(out, level_indent);
                }
                out.push_str(t);
                out.push('\n');
            }
            for (idx, (k, v)) in entries.iter().enumerate() {
                if idx > 0 || !inline_first || tag.is_some() {
                    push_indent(out, level_indent);
                }
                emit_mapping_entry(k, v, level_indent, indent_step, out);
            }
        }
    }
}

fn emit_mapping_entry(
    key: &str,
    val: &YamlNode,
    level_indent: usize,
    indent_step: usize,
    out: &mut String,
) {
    emit_key(key, out);
    match val {
        YamlNode::Null { .. } | YamlNode::Scalar { .. } => {
            out.push_str(": ");
            emit_node(val, level_indent, indent_step, true, out);
        }
        YamlNode::Sequence { items, tag } if items.is_empty() && tag.is_none() => {
            out.push_str(": []\n");
        }
        YamlNode::Mapping { entries, tag } if entries.is_empty() && tag.is_none() => {
            out.push_str(": {}\n");
        }
        _ => {
            out.push_str(":\n");
            emit_node(val, level_indent + indent_step, indent_step, false, out);
        }
    }
}

// =========================================================================
// Structured Tree Diff (with LCS optimization for scalar lists like rules)
// =========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffKind {
    Added,
    Removed,
    Changed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffEntry {
    pub path: String,
    pub kind: DiffKind,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiffResult {
    pub entries: Vec<DiffEntry>,
    pub total: usize,
    pub truncated: bool,
}

pub fn diff_yaml(before: &YamlNode, after: &YamlNode, max_entries: usize) -> DiffResult {
    let mut out = DiffResult::default();
    diff_recursive("", before, after, max_entries, &mut out);
    out
}

fn push_diff(
    out: &mut DiffResult,
    max_entries: usize,
    path: String,
    kind: DiffKind,
    before: String,
    after: String,
) {
    out.total += 1;
    if out.entries.len() < max_entries {
        out.entries.push(DiffEntry {
            path: truncate_str(&path, MAX_DIFF_PATH_LEN),
            kind,
            before,
            after,
        });
    } else {
        out.truncated = true;
    }
}

fn path_join(base: &str, key: &str) -> String {
    let simple = !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if base.is_empty() {
        if simple {
            key.to_string()
        } else {
            format!("[\"{}\"]", key.replace('"', "\\\""))
        }
    } else if simple {
        format!("{base}.{key}")
    } else {
        format!("{base}[\"{}\"]", key.replace('"', "\\\""))
    }
}

fn summarize(node: &YamlNode) -> String {
    let raw = match node {
        YamlNode::Null { .. } => "null".to_string(),
        YamlNode::Scalar {
            scalar_type: ScalarType::String,
            value,
            ..
        } => format!("\"{}\"", value.replace('\n', "\\n")),
        YamlNode::Scalar { value, .. } => value.clone(),
        YamlNode::Sequence { items, .. } => format!("[…{} 项]", items.len()),
        YamlNode::Mapping { entries, .. } => format!("{{…{} 个字段}}", entries.len()),
    };
    truncate_str(&raw, MAX_DIFF_SUMMARY_LEN)
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn scalar_key(node: &YamlNode) -> Option<(ScalarType, &str)> {
    match node {
        YamlNode::Null { .. } => Some((ScalarType::Null, "null")),
        YamlNode::Scalar {
            scalar_type, value, ..
        } => Some((*scalar_type, value.as_str())),
        _ => None,
    }
}

fn diff_recursive(
    path: &str,
    before: &YamlNode,
    after: &YamlNode,
    max_entries: usize,
    out: &mut DiffResult,
) {
    if before == after {
        return;
    }
    match (before, after) {
        (YamlNode::Mapping { entries: b, .. }, YamlNode::Mapping { entries: a, .. }) => {
            for (k, bv) in b {
                let p = path_join(path, k);
                if let Some((_, av)) = a.iter().find(|(ak, _)| ak == k) {
                    diff_recursive(&p, bv, av, max_entries, out);
                } else {
                    push_diff(
                        out,
                        max_entries,
                        p,
                        DiffKind::Removed,
                        summarize(bv),
                        "—".to_string(),
                    );
                }
            }
            for (k, av) in a {
                if !b.iter().any(|(bk, _)| bk == k) {
                    let p = path_join(path, k);
                    push_diff(
                        out,
                        max_entries,
                        p,
                        DiffKind::Added,
                        "—".to_string(),
                        summarize(av),
                    );
                }
            }
        }
        (YamlNode::Sequence { items: b, .. }, YamlNode::Sequence { items: a, .. }) => {
            let all_scalar = !b.is_empty()
                && !a.is_empty()
                && b.iter().all(YamlNode::is_scalar)
                && a.iter().all(YamlNode::is_scalar);
            if all_scalar && b.len().saturating_mul(a.len()) <= MAX_LCS_CELLS {
                diff_scalar_sequence_lcs(path, b, a, max_entries, out);
            } else {
                let common = b.len().min(a.len());
                for i in 0..common {
                    let p = format!("{path}[{i}]");
                    diff_recursive(&p, &b[i], &a[i], max_entries, out);
                }
                for (i, item) in b.iter().enumerate().skip(common) {
                    push_diff(
                        out,
                        max_entries,
                        format!("{path}[{i}]"),
                        DiffKind::Removed,
                        summarize(item),
                        "—".to_string(),
                    );
                }
                for (i, item) in a.iter().enumerate().skip(common) {
                    push_diff(
                        out,
                        max_entries,
                        format!("{path}[{i}]"),
                        DiffKind::Added,
                        "—".to_string(),
                        summarize(item),
                    );
                }
            }
        }
        _ => {
            let label = if path.is_empty() { "(root)" } else { path };
            push_diff(
                out,
                max_entries,
                label.to_string(),
                DiffKind::Changed,
                summarize(before),
                summarize(after),
            );
        }
    }
}

fn diff_scalar_sequence_lcs(
    path: &str,
    b: &[YamlNode],
    a: &[YamlNode],
    max_entries: usize,
    out: &mut DiffResult,
) {
    let n = b.len();
    let m = a.len();
    let cols = m + 1;
    let mut dp = vec![0u32; (n + 1) * cols];
    for i in (0..n).rev() {
        let bk = scalar_key(&b[i]);
        for j in (0..m).rev() {
            dp[i * cols + j] = if bk == scalar_key(&a[j]) {
                dp[(i + 1) * cols + (j + 1)] + 1
            } else {
                dp[(i + 1) * cols + j].max(dp[i * cols + (j + 1)])
            };
        }
    }

    let mut i = 0;
    let mut j = 0;
    let base = if path.is_empty() { "(root)" } else { path };
    while i < n || j < m {
        if i < n && j < m && scalar_key(&b[i]) == scalar_key(&a[j]) {
            i += 1;
            j += 1;
        } else if j < m && (i == n || dp[i * cols + (j + 1)] >= dp[(i + 1) * cols + j]) {
            push_diff(
                out,
                max_entries,
                base.to_string(),
                DiffKind::Added,
                "—".to_string(),
                summarize(&a[j]),
            );
            j += 1;
        } else {
            push_diff(
                out,
                max_entries,
                base.to_string(),
                DiffKind::Removed,
                summarize(&b[i]),
                "—".to_string(),
            );
            i += 1;
        }
    }
}
