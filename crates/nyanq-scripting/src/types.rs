use chrono::{DateTime, Local, Utc};
use nyanq_core::yaml_doc::{DiffResult, YamlNode};
use serde::{Deserialize, Serialize};

pub const CATALOG_VERSION: u32 = 2;
pub const MAX_SCRIPT_SIZE: usize = 512 * 1024;
pub const MAX_VERSIONS: usize = 10;
pub const MAX_CONFIG_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScriptSourceKind {
    Local,
    Remote,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptTrustState {
    Local,
    Untrusted,
    Trusted,
    Pinned,
    PinMismatch,
}

impl ScriptTrustState {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Local => "本地脚本",
            Self::Untrusted => "来源未确认",
            Self::Trusted => "已确认来源",
            Self::Pinned => "哈希已固定",
            Self::PinMismatch => "哈希不匹配",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptRunStatus {
    Success,
    Skipped,
    Failed,
    TimedOut,
    MemoryExceeded,
    Canceled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScriptLogLevel {
    #[serde(rename = "DEBUG")]
    Debug,
    #[serde(rename = "INFO")]
    Info,
    #[serde(rename = "WARN")]
    Warning,
    #[serde(rename = "ERROR")]
    Error,
}

impl ScriptLogLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Debug => "DEBUG",
            Self::Info => "INFO",
            Self::Warning => "WARN",
            Self::Error => "ERROR",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptScope {
    Global,
    Profile,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptSettings {
    #[serde(rename = "timeoutMs", default = "default_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(rename = "memoryLimitMb", default = "default_memory_mb")]
    pub memory_limit_mb: usize,
    #[serde(rename = "stopOnError", default = "default_true")]
    pub stop_on_error: bool,
    #[serde(rename = "autoUpdateEnabled", default)]
    pub auto_update_enabled: bool,
    #[serde(rename = "logRetention", default = "default_log_retention")]
    pub log_retention: usize,
}

fn default_timeout_ms() -> u64 {
    10_000
}
fn default_memory_mb() -> usize {
    256
}
fn default_true() -> bool {
    true
}
fn default_log_retention() -> usize {
    1_000
}

impl Default for ScriptSettings {
    fn default() -> Self {
        Self {
            timeout_ms: default_timeout_ms(),
            memory_limit_mb: default_memory_mb(),
            stop_on_error: true,
            auto_update_enabled: false,
            log_retention: default_log_retention(),
        }
    }
}

impl ScriptSettings {
    pub fn clamped(&self) -> Self {
        Self {
            timeout_ms: self.timeout_ms.clamp(100, 120_000),
            memory_limit_mb: self.memory_limit_mb.clamp(8, 2048),
            stop_on_error: self.stop_on_error,
            auto_update_enabled: self.auto_update_enabled,
            log_retention: self.log_retention.clamp(100, 10_000),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptVersion {
    pub id: String,
    pub sha256: String,
    pub size: usize,
    #[serde(rename = "savedAt", default, deserialize_with = "optional_timestamp")]
    pub saved_at: Option<DateTime<Utc>>,
    #[serde(rename = "sourceUrl", default)]
    pub source_url: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub current: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptMetadata {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub kind: ScriptSourceKind,
    #[serde(rename = "sourcePath", default)]
    pub source_path: String,
    #[serde(default)]
    pub url: String,
    #[serde(rename = "fileName", default)]
    pub file_name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub order: i32,
    #[serde(rename = "autoUpdate", default)]
    pub auto_update: bool,
    #[serde(rename = "updateIntervalHours", default = "default_update_interval")]
    pub update_interval_hours: u32,
    #[serde(default)]
    pub etag: String,
    #[serde(rename = "lastModified", default)]
    pub last_modified: String,
    #[serde(rename = "clientSha256", default)]
    pub client_sha256: String,
    #[serde(rename = "expectedSha256", default)]
    pub expected_sha256: String,
    #[serde(default = "default_true")]
    pub trusted: bool,
    #[serde(rename = "lastError", default)]
    pub last_error: String,
    #[serde(rename = "createdAt", default, deserialize_with = "optional_timestamp")]
    pub created_at: Option<DateTime<Utc>>,
    #[serde(rename = "updatedAt", default, deserialize_with = "optional_timestamp")]
    pub updated_at: Option<DateTime<Utc>>,
    #[serde(
        rename = "lastCheckedAt",
        default,
        deserialize_with = "optional_timestamp"
    )]
    pub last_checked_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub versions: Vec<ScriptVersion>,
}

fn optional_timestamp<'de, D>(deserializer: D) -> Result<Option<DateTime<Utc>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<String>::deserialize(deserializer)?;
    // Qt serializes unset QDateTime values as empty strings.
    value
        .filter(|value| !value.is_empty())
        .map(|value| value.parse().map_err(serde::de::Error::custom))
        .transpose()
}

fn default_update_interval() -> u32 {
    24
}

impl ScriptMetadata {
    pub fn is_remote(&self) -> bool {
        self.kind == ScriptSourceKind::Remote
    }

    pub fn trust_state(&self) -> ScriptTrustState {
        if !self.is_remote() {
            return ScriptTrustState::Local;
        }
        if !self.expected_sha256.trim().is_empty() {
            if self
                .expected_sha256
                .trim()
                .eq_ignore_ascii_case(self.client_sha256.trim())
            {
                ScriptTrustState::Pinned
            } else {
                ScriptTrustState::PinMismatch
            }
        } else if self.trusted {
            ScriptTrustState::Trusted
        } else {
            ScriptTrustState::Untrusted
        }
    }

    pub fn current_version(&self) -> Option<&ScriptVersion> {
        self.versions.iter().find(|v| v.current).or_else(|| self.versions.first())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptBinding {
    #[serde(rename = "scriptId")]
    pub script_id: String,
    #[serde(rename = "profileId")]
    pub profile_id: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptLogEntry {
    pub time: String,
    pub level: ScriptLogLevel,
    #[serde(rename = "scriptId", default)]
    pub script_id: String,
    #[serde(rename = "script", default)]
    pub script_name: String,
    pub message: String,
}

impl ScriptLogEntry {
    pub fn now(
        level: ScriptLogLevel,
        script_id: impl Into<String>,
        script_name: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            time: Local::now().format("%Y-%m-%dT%H:%M:%S%.3f").to_string(),
            level,
            script_id: script_id.into(),
            script_name: script_name.into(),
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ScriptExecutionLimits {
    pub timeout_ms: u64,
    pub memory_limit_bytes: usize,
    pub max_config_bytes: usize,
    pub max_log_entries: usize,
}

impl Default for ScriptExecutionLimits {
    fn default() -> Self {
        Self {
            timeout_ms: 10_000,
            memory_limit_bytes: 256 * 1024 * 1024,
            max_config_bytes: MAX_CONFIG_BYTES,
            max_log_entries: 1_000,
        }
    }
}

impl From<&ScriptSettings> for ScriptExecutionLimits {
    fn from(s: &ScriptSettings) -> Self {
        let c = s.clamped();
        Self {
            timeout_ms: c.timeout_ms,
            memory_limit_bytes: c.memory_limit_mb * 1024 * 1024,
            max_config_bytes: MAX_CONFIG_BYTES,
            max_log_entries: c.log_retention,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ScriptStep {
    pub id: String,
    pub name: String,
    pub scope: ScriptScope,
    pub source: String,
    pub sha256: String,
    pub integrity_error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ConsoleLogLine {
    pub level: ScriptLogLevel,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct ScriptRunResult {
    pub status: ScriptRunStatus,
    pub config: Option<YamlNode>,
    pub logs: Vec<ConsoleLogLine>,
    pub diff: DiffResult,
    pub error_name: String,
    pub error_message: String,
    pub error_stack: String,
    pub error_line: Option<usize>,
    pub error_column: Option<usize>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone)]
pub struct StepOutcome {
    pub script_id: String,
    pub script_name: String,
    pub status: ScriptRunStatus,
    pub skipped: bool,
    pub logs: Vec<ConsoleLogLine>,
    pub error: String,
    pub stack: String,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone)]
pub struct PipelineResult {
    pub ok: bool,
    pub partial: bool,
    pub baseline_yaml: String,
    pub final_yaml: String,
    pub warnings: Vec<String>,
    pub steps: Vec<StepOutcome>,
    pub diff: DiffResult,
    pub error: String,
    pub error_stack: String,
    pub failing_script_id: Option<String>,
    pub failing_script_name: Option<String>,
    pub failing_version_sha256: Option<String>,
    pub elapsed_ms: u64,
}
