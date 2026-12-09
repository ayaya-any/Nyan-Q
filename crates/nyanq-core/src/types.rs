use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub const DEFAULT_MIXED_PORT: u16 = 7890;
pub const DEFAULT_CONTROLLER_PORT: u16 = 9090;
pub const DEFAULT_DELAY_TEST_URL: &str = "http://www.gstatic.com/generate_204";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CoreState {
    #[default]
    Stopped,
    Starting,
    Running,
    Stopping,
    Failed,
}

impl CoreState {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Stopped => "已断开",
            Self::Starting => "正在连接",
            Self::Running => "已保护",
            Self::Stopping => "正在断开",
            Self::Failed => "连接异常",
        }
    }

    pub fn kernel_badge_zh(self) -> &'static str {
        match self {
            Self::Stopped => "已停止",
            Self::Starting => "启动中",
            Self::Running => "运行中",
            Self::Stopping => "停止中",
            Self::Failed => "异常",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    pub mixed_port: u16,
    pub controller_port: u16,
    pub secret: String,
    pub allow_lan: bool,
    pub system_proxy_enabled: bool,
    pub ipv6: bool,
    /// `"rule"` | `"global"` | `"direct"`
    pub mode: String,
    pub tun_enabled: bool,
    /// `"trace"` | `"debug"` | `"info"` | `"warning"` | `"error"`
    pub log_level: String,
    pub core_path: String,
    pub delay_test_url: String,
    /// `"error"` | `"warning"` | `"info"` | `"debug"`
    pub app_log_level: String,
    pub app_log_to_file: bool,
    pub auto_launch: bool,
    pub start_minimized: bool,
    pub close_to_tray: bool,
    pub auto_check_update: bool,
    pub skipped_update_version: String,
    pub update_etag: String,
    pub last_update_check_at: i64,
    /// `"dark"` | `"light"` | `"system"`
    pub theme: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            mixed_port: DEFAULT_MIXED_PORT,
            controller_port: DEFAULT_CONTROLLER_PORT,
            secret: String::new(),
            allow_lan: false,
            system_proxy_enabled: false,
            ipv6: false,
            mode: "rule".to_string(),
            tun_enabled: false,
            log_level: "info".to_string(),
            core_path: String::new(),
            delay_test_url: DEFAULT_DELAY_TEST_URL.to_string(),
            app_log_level: "info".to_string(),
            app_log_to_file: true,
            auto_launch: false,
            start_minimized: false,
            close_to_tray: true,
            auto_check_update: true,
            skipped_update_version: String::new(),
            update_etag: String::new(),
            last_update_check_at: 0,
            theme: "dark".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProfileKind {
    Remote,
    Local,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: ProfileKind,
    #[serde(default)]
    pub url: String,
    #[serde(rename = "fileName")]
    pub file_name: String,
    #[serde(rename = "updatedAt")]
    pub updated_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub upload: i64,
    #[serde(default)]
    pub download: i64,
    #[serde(default)]
    pub total: i64,
    #[serde(rename = "expireAt", default)]
    pub expire_at: i64,
    #[serde(rename = "updateIntervalHours", default)]
    pub update_interval_hours: u32,
    #[serde(skip)]
    pub active: bool,
}

impl Profile {
    pub fn is_remote(&self) -> bool {
        self.kind == ProfileKind::Remote
    }

    pub fn used_bytes(&self) -> i64 {
        self.upload.saturating_add(self.download).max(0)
    }

    pub fn has_traffic_info(&self) -> bool {
        self.total > 0 || self.upload > 0 || self.download > 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProxyNode {
    pub name: String,
    pub node_type: String,
    pub delay: i32, // -1 untested, 0 timeout, >0 ms
    pub udp: bool,
    pub alive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProxyGroup {
    pub name: String,
    pub group_type: String,
    pub now: String,
    pub nodes: Vec<ProxyNode>,
}

impl ProxyGroup {
    pub fn is_selectable(&self) -> bool {
        self.group_type.eq_ignore_ascii_case("Selector")
            || self.group_type.eq_ignore_ascii_case("Fallback")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConnectionItem {
    pub id: String,
    pub host: String,
    pub destination_ip: String,
    pub dns_mode: String,
    pub network: String,
    pub conn_type: String,
    pub process: String,
    pub rule: String,
    pub chain: String,
    pub upload: u64,
    pub download: u64,
    pub started_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConnectionsSnapshot {
    pub upload_total: u64,
    pub download_total: u64,
    pub connections: Vec<ConnectionItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RuleItem {
    pub rule_type: String,
    pub payload: String,
    pub proxy: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrafficSample {
    pub down_bps: u64,
    pub up_bps: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MemorySample {
    pub app_bytes: u64,
    pub core_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExitInfo {
    pub valid: bool,
    pub probing: bool,
    pub ip: String,
    pub country_code: String,
    pub country: String,
    pub region: String,
    pub city: String,
    pub organization: String,
    pub error: String,
    pub updated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteDefinition {
    pub id: &'static str,
    pub name: &'static str,
    pub short_code: &'static str,
    pub url: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteLatency {
    pub id: String,
    pub name: String,
    pub short_code: String,
    pub url: String,
    pub probing: bool,
    pub ok: bool,
    pub delay_ms: i32, // -1 unknown/failed, >0 ms
    pub updated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum LogLevel {
    Debug = 0,
    Info = 1,
    Warning = 2,
    Error = 3,
}

impl LogLevel {
    pub fn as_tag(self) -> &'static str {
        match self {
            Self::Debug => "DEBUG",
            Self::Info => "INFO",
            Self::Warning => "WARN",
            Self::Error => "ERROR",
        }
    }

    pub fn from_config_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "debug" | "trace" => Self::Debug,
            "warn" | "warning" => Self::Warning,
            "err" | "error" => Self::Error,
            _ => Self::Info,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub id: u64,
    pub timestamp: chrono::DateTime<chrono::Local>,
    pub level: LogLevel,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UpdateAsset {
    pub name: String,
    pub download_url: String,
    pub size: u64,
    pub is_installer: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UpdateInfo {
    pub version: String,
    pub tag_name: String,
    pub release_url: String,
    pub published_at: String,
    pub notes_markdown: String,
    pub asset: Option<UpdateAsset>,
    pub checksums_url: Option<String>,
}

impl UpdateInfo {
    pub fn is_valid(&self) -> bool {
        !self.version.is_empty() && !self.tag_name.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UpdateDownloadState {
    #[default]
    Idle,
    FetchingChecksums,
    Downloading {
        received: u64,
        total: u64,
    },
    Verifying,
    Ready {
        file_path: String,
        sha256: String,
        is_installer: bool,
    },
    Failed {
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayStatus {
    Default,
    Rule,
    Global,
    Direct,
    Tun,
}

impl TrayStatus {
    pub fn from_state(core: CoreState, tun: bool, sys_proxy: bool, mode: &str) -> Self {
        if core != CoreState::Running {
            return Self::Default;
        }
        if tun {
            return Self::Tun;
        }
        if !sys_proxy {
            return Self::Default;
        }
        match mode.to_ascii_lowercase().as_str() {
            "global" => Self::Global,
            "direct" => Self::Direct,
            _ => Self::Rule,
        }
    }

    pub fn asset_key(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Rule => "rule",
            Self::Global => "global",
            Self::Direct => "direct",
            Self::Tun => "tun",
        }
    }
}
