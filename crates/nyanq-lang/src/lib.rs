pub mod formatter;
pub mod js_provider;
pub mod yaml_provider;

use crate::js_provider::JavaScriptLanguageProvider;
use crate::yaml_provider::YamlLanguageProvider;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticSeverity {
    Error = 1,
    Warning = 2,
    Information = 3,
    Hint = 4,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: DiagnosticSeverity,
    pub line: usize,   // 0-based
    pub column: usize, // 0-based
    pub length: usize,
    pub message: String,
    pub source: String,
    pub code: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionKind {
    Text,
    Keyword,
    Property,
    Value,
    Function,
    Snippet,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionItem {
    pub label: String,
    pub insert_text: String,
    pub detail: String,
    pub documentation: String,
    pub kind: CompletionKind,
    pub priority: i32,
    pub cursor_offset: Option<usize>,
}

pub struct CompletionRequest<'a> {
    pub text: &'a str,
    pub byte_offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatResult {
    pub ok: bool,
    pub text: String,
    pub error: String,
}

impl FormatResult {
    pub fn ok(text: String) -> Self {
        Self {
            ok: true,
            text,
            error: String::new(),
        }
    }

    pub fn err(error: impl Into<String>) -> Self {
        Self {
            ok: false,
            text: String::new(),
            error: error.into(),
        }
    }
}

pub trait LanguageProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn display_name(&self) -> &'static str;
    fn file_extensions(&self) -> &'static [&'static str];
    fn line_comment_prefix(&self) -> &'static str;
    fn supports_formatting(&self) -> bool {
        false
    }
    fn format(&self, _text: &str) -> FormatResult {
        FormatResult::err("当前语言不支持格式化")
    }
    fn diagnose(&self, text: &str) -> Vec<Diagnostic>;
    fn completions(&self, request: &CompletionRequest<'_>) -> Vec<CompletionItem>;
}

pub struct LanguageRegistry {
    providers: Vec<Arc<dyn LanguageProvider>>,
}

impl Default for LanguageRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl LanguageRegistry {
    pub fn new() -> Self {
        Self {
            providers: vec![
                Arc::new(YamlLanguageProvider),
                Arc::new(JavaScriptLanguageProvider),
            ],
        }
    }

    pub fn provider_by_id(&self, id: &str) -> Option<Arc<dyn LanguageProvider>> {
        self.providers.iter().find(|p| p.id() == id).cloned()
    }

    pub fn provider_for_path(&self, path: &Path) -> Arc<dyn LanguageProvider> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if let Some(found) = self
            .providers
            .iter()
            .find(|p| p.file_extensions().iter().any(|e| *e == ext))
        {
            return found.clone();
        }
        self.provider_by_id("yaml").expect("yaml provider")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_diagnostics_and_completions() {
        let reg = LanguageRegistry::new();
        let yaml = reg.provider_by_id("yaml").unwrap();

        let diags = yaml.diagnose("a: 1\na: 2\ntun:\n  route-exclude-address:\n    - not-an-ip\n");
        assert!(diags.iter().any(|d| d.message.contains("重复")));
        assert!(diags.iter().any(|d| d.message.contains("IP/CIDR")));

        let text = "mode: r";
        let items = yaml.completions(&CompletionRequest {
            text,
            byte_offset: text.len(),
        });
        assert!(items.iter().any(|i| i.label == "rule"));
    }

    #[test]
    fn yaml_formatter_preserves_comments_and_is_idempotent() {
        let reg = LanguageRegistry::new();
        let yaml = reg.provider_by_id("yaml").unwrap();
        let messy =
            "# comment\nproxies:\n    - name: HK\n      type: ss\n\n\nrules:\n    - MATCH,DIRECT\n";
        let r1 = yaml.format(messy);
        assert!(r1.ok, "err: {}", r1.error);
        assert!(r1.text.contains("# comment"));
        let r2 = yaml.format(&r1.text);
        assert!(r2.ok);
        assert_eq!(r1.text, r2.text);
    }

    #[test]
    fn js_diagnostics_completions_and_formatter() {
        let reg = LanguageRegistry::new();
        let js = reg.provider_by_id("javascript").unwrap();

        let bad = js.diagnose("function main( {");
        assert_eq!(bad.len(), 1);
        assert_eq!(bad[0].severity, DiagnosticSeverity::Error);

        let no_main = js.diagnose("const x = 1;");
        assert_eq!(no_main.len(), 1);
        assert_eq!(no_main[0].severity, DiagnosticSeverity::Warning);
        assert!(no_main[0].message.contains("main"));

        let ok = js.diagnose("function main(config) { return config; }");
        assert!(ok.is_empty());

        let text = "config.pr";
        let comps = js.completions(&CompletionRequest {
            text,
            byte_offset: text.len(),
        });
        assert!(comps.iter().any(|c| c.label == "proxies"));

        let fmt = js.format("function main(c) {\nreturn c;\n}\n");
        assert!(fmt.ok);
        assert_eq!(fmt.text, "function main(c) {\n  return c;\n}\n");
    }
}
