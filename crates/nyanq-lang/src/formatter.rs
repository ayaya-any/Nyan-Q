use crate::FormatResult;
use saphyr_parser::{Event, Parser};

#[derive(Debug, Clone, PartialEq, Eq)]
struct YamlSemanticToken {
    kind: &'static str,
    value: String,
    tag: String,
    anchor: usize,
}

struct YamlAnalysis {
    tokens: Vec<YamlSemanticToken>,
    line_level: Vec<i32>,
    protected_line: Vec<bool>,
    protected_owner: Vec<Option<usize>>,
}

/// Formats YAML block structure indentation (2 spaces per level), preserves comments & block scalars,
/// and verifies semantic equivalence before accepting the formatted output.
pub fn format_yaml(input: &str) -> FormatResult {
    let stripped = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    let normalized = stripped.replace("\r\n", "\n").replace('\r', "\n");
    if normalized.trim().is_empty() {
        return FormatResult::ok(if normalized.is_empty() {
            String::new()
        } else {
            "\n".to_string()
        });
    }

    let lines: Vec<&str> = normalized.split('\n').collect();
    let before = match analyze_yaml_impl(&normalized, &lines) {
        Ok(a) => a,
        Err(e) => return FormatResult::err(e),
    };

    struct OutLine {
        text: String,
        level: i32, // >=0 structured, -1 blank/protected, -2 pending comment
        protected: bool,
    }
    let mut output: Vec<OutLine> = Vec::with_capacity(lines.len());
    let mut prev_blank = true;

    for (idx, &raw) in lines.iter().enumerate() {
        if before.protected_line[idx] {
            let mut text = raw.to_string();
            if !raw.trim().is_empty()
                && let Some(owner) = before.protected_owner[idx]
            {
                let owner_lvl = before.line_level[owner];
                if owner_lvl >= 0 {
                    let delta = (owner_lvl as isize) * 2 - leading_spaces(lines[owner]) as isize;
                    if delta > 0 {
                        text = format!("{}{}", " ".repeat(delta as usize), raw);
                    } else if delta < 0 {
                        let drop = (-delta as usize).min(leading_spaces(raw));
                        text = raw[drop..].to_string();
                    }
                }
            }
            prev_blank = false;
            output.push(OutLine {
                text,
                level: -1,
                protected: true,
            });
            continue;
        }

        let trimmed = raw.trim();
        if trimmed.is_empty() {
            if !prev_blank {
                output.push(OutLine {
                    text: String::new(),
                    level: -1,
                    protected: false,
                });
                prev_blank = true;
            }
            continue;
        }

        prev_blank = false;
        let lvl = before.line_level[idx];
        if lvl < 0 {
            if trimmed.starts_with('#') {
                output.push(OutLine {
                    text: trimmed.to_string(),
                    level: -2,
                    protected: false,
                });
            } else {
                output.push(OutLine {
                    text: raw.trim_end_matches([' ', '\t']).to_string(),
                    level: -1,
                    protected: true,
                });
            }
        } else {
            let content = raw.trim_matches([' ', '\t']);
            output.push(OutLine {
                text: format!("{}{}", " ".repeat((lvl as usize) * 2), content),
                level: lvl,
                protected: false,
            });
        }
    }

    // Align pending comments to nearest following (or fallback preceding) structured line
    for i in 0..output.len() {
        if output[i].level == -2 {
            let lvl = output[(i + 1)..]
                .iter()
                .find(|l| l.level >= 0)
                .or_else(|| output[..i].iter().rev().find(|l| l.level >= 0))
                .map(|l| l.level)
                .unwrap_or(0);
            let comment = output[i].text.clone();
            output[i].text = format!("{}{}", " ".repeat((lvl as usize) * 2), comment);
            output[i].level = lvl;
        }
    }

    while output
        .last()
        .is_some_and(|l| !l.protected && l.text.is_empty())
    {
        output.pop();
    }

    let mut formatted = output
        .into_iter()
        .map(|l| l.text)
        .collect::<Vec<_>>()
        .join("\n");
    if !formatted.is_empty() && !formatted.ends_with('\n') {
        formatted.push('\n');
    }

    let after_lines: Vec<&str> = formatted.split('\n').collect();
    match analyze_yaml_impl(&formatted, &after_lines) {
        Ok(after) if before.tokens == after.tokens => FormatResult::ok(formatted),
        _ => FormatResult::err(
            "格式化会改变 YAML 结构（例如多行标量/块标量的缩进依赖），已取消。请手动检查该文件后重试",
        ),
    }
}

fn analyze_yaml_impl(text: &str, lines: &[&str]) -> Result<YamlAnalysis, String> {
    let line_count = lines.len();
    let mut tokens = Vec::new();
    let mut line_level = vec![-1i32; line_count];
    let mut protected_line = vec![false; line_count];
    let mut protected_owner = vec![None; line_count];

    struct Frame {
        mapping: bool,
        expect_key: bool,
    }
    let mut frames: Vec<Frame> = Vec::new();
    let mut documents = 0usize;

    let mut parser = Parser::new_from_str(text);
    for res in &mut parser {
        let (ev, span) = res.map_err(|e| {
            format!(
                "YAML 语法错误（行 {}）：{}",
                e.marker().line(),
                e.info()
            )
        })?;
        let line = span.start.line().saturating_sub(1);
        let is_dash_line = lines.get(line).is_some_and(|l| {
            let t = l.trim_start();
            t == "-" || t.starts_with("- ") || t.starts_with("-\t")
        });

        let mut assign_level = |ln: usize, lvl: i32| {
            if ln < line_level.len() && line_level[ln] < 0 {
                line_level[ln] = lvl;
            }
        };

        let compute_scalar_lvl = |frames: &[Frame]| -> i32 {
            let Some(parent) = frames.last() else {
                return 0;
            };
            if parent.mapping {
                if parent.expect_key {
                    frames.len().saturating_sub(1) as i32
                } else {
                    frames.len() as i32
                }
            } else if is_dash_line {
                frames.len().saturating_sub(1) as i32
            } else {
                frames.len() as i32
            }
        };

        match ev {
            Event::StreamStart | Event::StreamEnd | Event::Nothing => {}
            Event::DocumentStart(_) => {
                documents += 1;
                if documents > 1 {
                    return Err("编辑器只支持单个 YAML 文档，已取消格式化".to_string());
                }
                tokens.push(YamlSemanticToken {
                    kind: "doc_start",
                    value: String::new(),
                    tag: String::new(),
                    anchor: 0,
                });
            }
            Event::DocumentEnd => {
                tokens.push(YamlSemanticToken {
                    kind: "doc_end",
                    value: String::new(),
                    tag: String::new(),
                    anchor: 0,
                });
            }
            Event::MappingStart(anchor, tag) => {
                let lvl = if frames.is_empty() {
                    0
                } else if !frames.last().unwrap().mapping && is_dash_line {
                    frames.len().saturating_sub(1) as i32
                } else {
                    frames.len() as i32
                };
                assign_level(line, lvl);
                if let Some(parent) = frames.last_mut()
                    && parent.mapping
                {
                    parent.expect_key = true;
                }
                frames.push(Frame {
                    mapping: true,
                    expect_key: true,
                });
                tokens.push(YamlSemanticToken {
                    kind: "map_start",
                    value: String::new(),
                    tag: tag.map(|t| t.to_string()).unwrap_or_default(),
                    anchor,
                });
            }
            Event::MappingEnd => {
                frames.pop();
                tokens.push(YamlSemanticToken {
                    kind: "map_end",
                    value: String::new(),
                    tag: String::new(),
                    anchor: 0,
                });
            }
            Event::SequenceStart(anchor, tag) => {
                let lvl = if frames.is_empty() {
                    0
                } else if !frames.last().unwrap().mapping && is_dash_line {
                    frames.len().saturating_sub(1) as i32
                } else {
                    frames.len() as i32
                };
                assign_level(line, lvl);
                if let Some(parent) = frames.last_mut()
                    && parent.mapping
                {
                    parent.expect_key = true;
                }
                frames.push(Frame {
                    mapping: false,
                    expect_key: false,
                });
                tokens.push(YamlSemanticToken {
                    kind: "seq_start",
                    value: String::new(),
                    tag: tag.map(|t| t.to_string()).unwrap_or_default(),
                    anchor,
                });
            }
            Event::SequenceEnd => {
                frames.pop();
                tokens.push(YamlSemanticToken {
                    kind: "seq_end",
                    value: String::new(),
                    tag: String::new(),
                    anchor: 0,
                });
            }
            Event::Alias(anchor) => {
                let lvl = compute_scalar_lvl(&frames);
                assign_level(line, lvl);
                if let Some(parent) = frames.last_mut()
                    && parent.mapping
                {
                    parent.expect_key = !parent.expect_key;
                }
                tokens.push(YamlSemanticToken {
                    kind: "alias",
                    value: String::new(),
                    tag: String::new(),
                    anchor,
                });
            }
            Event::Scalar(val, _, anchor, tag) => {
                let lvl = compute_scalar_lvl(&frames);
                assign_level(line, lvl);
                let mut end_line = span.end.line().saturating_sub(1);
                if span.end.col() == 0 && end_line > line {
                    end_line -= 1;
                }
                for ln in (line + 1)..=end_line.min(line_count.saturating_sub(1)) {
                    protected_line[ln] = true;
                    protected_owner[ln] = Some(line);
                }
                if let Some(parent) = frames.last_mut()
                    && parent.mapping
                {
                    parent.expect_key = !parent.expect_key;
                }
                tokens.push(YamlSemanticToken {
                    kind: "scalar",
                    value: val.into_owned(),
                    tag: tag.map(|t| t.to_string()).unwrap_or_default(),
                    anchor,
                });
            }
        }
    }

    Ok(YamlAnalysis {
        tokens,
        line_level,
        protected_line,
        protected_owner,
    })
}

fn leading_spaces(s: &str) -> usize {
    s.bytes().take_while(|&b| b == b' ' || b == b'\t').count()
}

// =========================================================================
// JavaScript Formatter (indentation & blank-line normalization)
// =========================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JsMode {
    Code,
    SingleQuote,
    DoubleQuote,
    Template,
    LineComment,
    BlockComment,
    Regex,
}

struct JsState {
    mode: JsMode,
    depth: i32,
    brace_is_template_expr: Vec<bool>,
    regex_allowed: bool,
    string_continued: bool,
}

impl Default for JsState {
    fn default() -> Self {
        Self {
            mode: JsMode::Code,
            depth: 0,
            brace_is_template_expr: Vec::new(),
            regex_allowed: true,
            string_continued: false,
        }
    }
}

const JS_REGEX_KEYWORDS: &[&str] = &[
    "return",
    "typeof",
    "instanceof",
    "in",
    "of",
    "new",
    "delete",
    "void",
    "throw",
    "case",
    "do",
    "else",
    "yield",
    "await",
];

pub fn format_javascript(input: &str) -> FormatResult {
    let stripped = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    let normalized = stripped.replace("\r\n", "\n").replace('\r', "\n");
    if normalized.trim().is_empty() {
        return FormatResult::ok(if normalized.is_empty() {
            String::new()
        } else {
            "\n".to_string()
        });
    }

    let mut state = JsState::default();
    let mut output: Vec<String> = Vec::new();
    let mut prev_blank = true;

    for raw in normalized.split('\n') {
        let is_code_line = state.mode == JsMode::Code && !state.string_continued;
        if !is_code_line {
            output.push(raw.to_string());
            prev_blank = false;
            scan_js_line(raw, &mut state);
            continue;
        }

        let trimmed = raw.trim();
        if trimmed.is_empty() {
            if !prev_blank {
                output.push(String::new());
                prev_blank = true;
            }
            scan_js_line(raw, &mut state);
            continue;
        }

        prev_blank = false;
        let leading_closers = trimmed
            .chars()
            .take_while(|c| matches!(c, '}' | ']' | ')'))
            .count() as i32;
        let effective_depth = (state.depth - leading_closers).max(0) as usize;
        output.push(format!("{}{}", " ".repeat(effective_depth * 2), trimmed));
        scan_js_line(raw, &mut state);
    }

    while output.last().is_some_and(|l| l.is_empty()) {
        output.pop();
    }
    let mut formatted = output.join("\n");
    if !formatted.is_empty() && !formatted.ends_with('\n') {
        formatted.push('\n');
    }
    FormatResult::ok(formatted)
}

fn scan_js_line(line: &str, state: &mut JsState) {
    let chars: Vec<char> = line.chars().collect();
    let n = chars.len();
    let mut i = 0;
    state.string_continued = false;

    while i < n {
        let ch = chars[i];
        match state.mode {
            JsMode::LineComment => {
                i = n;
            }
            JsMode::BlockComment => {
                if ch == '*' && i + 1 < n && chars[i + 1] == '/' {
                    state.mode = JsMode::Code;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            JsMode::SingleQuote | JsMode::DoubleQuote => {
                let q = if state.mode == JsMode::SingleQuote {
                    '\''
                } else {
                    '"'
                };
                if ch == '\\' {
                    if i + 1 == n {
                        state.string_continued = true;
                        i += 1;
                    } else {
                        i += 2;
                    }
                } else if ch == q {
                    state.mode = JsMode::Code;
                    state.regex_allowed = false;
                    i += 1;
                } else {
                    i += 1;
                }
            }
            JsMode::Template => {
                if ch == '\\' {
                    i = (i + 2).min(n);
                } else if ch == '`' {
                    state.mode = JsMode::Code;
                    state.regex_allowed = false;
                    i += 1;
                } else if ch == '$' && i + 1 < n && chars[i + 1] == '{' {
                    state.depth += 1;
                    state.brace_is_template_expr.push(true);
                    state.mode = JsMode::Code;
                    state.regex_allowed = true;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            JsMode::Regex => {
                if ch == '\\' {
                    i = (i + 2).min(n);
                } else if ch == '/' {
                    state.mode = JsMode::Code;
                    state.regex_allowed = false;
                    i += 1;
                    while i < n && chars[i].is_ascii_alphabetic() {
                        i += 1;
                    }
                } else {
                    i += 1;
                }
            }
            JsMode::Code => {
                if ch == '/' && i + 1 < n && chars[i + 1] == '/' {
                    state.mode = JsMode::LineComment;
                    i += 2;
                } else if ch == '/' && i + 1 < n && chars[i + 1] == '*' {
                    state.mode = JsMode::BlockComment;
                    i += 2;
                } else if ch == '\'' {
                    state.mode = JsMode::SingleQuote;
                    i += 1;
                } else if ch == '"' {
                    state.mode = JsMode::DoubleQuote;
                    i += 1;
                } else if ch == '`' {
                    state.mode = JsMode::Template;
                    i += 1;
                } else if ch == '/' && state.regex_allowed {
                    state.mode = JsMode::Regex;
                    i += 1;
                } else if ch == '{' {
                    state.depth += 1;
                    state.brace_is_template_expr.push(false);
                    state.regex_allowed = true;
                    i += 1;
                } else if ch == '}' {
                    state.depth = (state.depth - 1).max(0);
                    if state.brace_is_template_expr.pop().unwrap_or(false) {
                        state.mode = JsMode::Template;
                    } else {
                        state.regex_allowed = true;
                    }
                    i += 1;
                } else if ch == '[' || ch == '(' {
                    state.depth += 1;
                    state.regex_allowed = true;
                    i += 1;
                } else if ch == ']' || ch == ')' {
                    state.depth = (state.depth - 1).max(0);
                    state.regex_allowed = false;
                    i += 1;
                } else if ch.is_ascii_alphabetic() || ch == '_' || ch == '$' {
                    let start = i;
                    while i < n
                        && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '$')
                    {
                        i += 1;
                    }
                    let word: String = chars[start..i].iter().collect();
                    state.regex_allowed = JS_REGEX_KEYWORDS.contains(&word.as_str());
                } else if ch.is_ascii_digit() {
                    while i < n
                        && (chars[i].is_ascii_alphanumeric() || chars[i] == '.' || chars[i] == '_')
                    {
                        i += 1;
                    }
                    state.regex_allowed = false;
                } else {
                    if !ch.is_whitespace() {
                        state.regex_allowed = true;
                    }
                    i += 1;
                }
            }
        }
    }

    if matches!(state.mode, JsMode::LineComment | JsMode::Regex) {
        state.mode = JsMode::Code;
    }
    if matches!(state.mode, JsMode::SingleQuote | JsMode::DoubleQuote) && !state.string_continued {
        state.mode = JsMode::Code;
    }
}
