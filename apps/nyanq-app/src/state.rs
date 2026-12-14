use crate::assets::STARTER_YAML;
use crate::core_operations::{CoreOperations, CoreRequest, CoreSession};
use chrono::{Local, Utc};
use gpui_kit::{AppContext as _, AsyncApp, Context, EventEmitter, Task};
use nyanq_core::formatters::{format_rate, local_lan_ip, write_file_atomic};
use nyanq_core::mihomo_api::MihomoApi;
use nyanq_core::mihomo_process::{
    CoreStopOutcome, MihomoProcess, ProcessExitReason, current_process_working_set_bytes,
};
use nyanq_core::network_probe::{NetworkProbe, initial_site_latencies};
use nyanq_core::paths::AppPaths;
use nyanq_core::profile_store::{ProfileStore, download_subscription};
use nyanq_core::runtime_config::{RuntimeConfig, RuntimeConfigResult};
use nyanq_core::service_protocol::{ServiceClient, ServiceInstaller, token_path};
use nyanq_core::settings::SettingsStore;
use nyanq_core::system_proxy::SystemProxy;
use nyanq_core::types::{
    AppSettings, ConnectionItem, ConnectionsSnapshot, CoreState, ExitInfo, LogEntry, LogLevel,
    MemorySample, Profile, ProfileKind, ProxyGroup, ProxyNode, RuleItem, SiteLatency,
    TrafficSample, TrayStatus, UpdateDownloadState, UpdateInfo,
};
use nyanq_core::update_checker::{UpdateCheckOutcome, UpdateChecker};
use nyanq_scripting::downloader::download_script;
use nyanq_scripting::pipeline::{ConfigComposer, PipelineRequest};
use nyanq_scripting::repository::{RemoteCheckResult, ScriptRepository};
use nyanq_scripting::types::{
    ScriptExecutionLimits, ScriptLogEntry, ScriptLogLevel, ScriptMetadata, ScriptRunStatus,
    ScriptSettings, ScriptSourceKind, ScriptStep, StepOutcome,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::watch;

const MAX_TRAFFIC_SAMPLES: usize = 60;
const MAX_MEMORY_SAMPLES: usize = 24;
const MAX_LOG_ENTRIES: usize = 3000;
const APP_LOG_ROTATE_BYTES: u64 = 2 * 1024 * 1024;

type ConfigError = (String, Option<String>);

#[derive(Clone, Copy, Default)]
struct PendingCoreUpdate {
    reload: bool,
    mode: bool,
}

struct PendingTunRequest {
    enabled: bool,
    start_core: bool,
}

struct ScriptRollback {
    remote_version: String,
    previous_version: String,
}

impl ScriptRollback {
    fn restore_if_current(&self, repository: &mut ScriptRepository, script_id: &str) -> bool {
        let current = repository
            .find(script_id)
            .and_then(ScriptMetadata::current_version);
        current.is_some_and(|version| version.id == self.remote_version)
            && repository
                .restore_version(script_id, &self.previous_version)
                .is_ok()
    }
}

struct CoreConfig {
    raw_yaml: String,
    profile_name: String,
    settings: AppSettings,
    steps: Vec<ScriptStep>,
    script_settings: ScriptSettings,
}

#[derive(Clone)]
struct CoreReady {
    api: MihomoApi,
    mixed_port: u16,
    mode_override: Option<String>,
    restore_proxy: bool,
}

impl CoreReady {
    fn new(session: &CoreSession, restore_proxy: bool) -> Self {
        Self {
            api: session.api(),
            mixed_port: session.mixed_port,
            mode_override: session.mode_override.clone(),
            restore_proxy,
        }
    }
}

enum QuitRecovery {
    Continue,
    Stopped,
    Unconfirmed,
    Restarting(Box<CoreReady>),
    RestartFailed,
}

struct QuitError {
    message: String,
    recovery: QuitRecovery,
}

fn launch_update_or_recover(
    installer: impl FnOnce() -> Result<(), String>,
    previous: Option<CoreSession>,
    restore_proxy: bool,
    launch_core: impl FnOnce(&CoreSession) -> Result<(), String>,
    session: &mut Option<CoreSession>,
) -> Result<(), QuitError> {
    let Err(error) = installer() else {
        return Ok(());
    };
    let Some(previous) = previous else {
        return Err(QuitError {
            message: error,
            recovery: QuitRecovery::Stopped,
        });
    };
    match launch_core(&previous) {
        Ok(()) => {
            let ready = CoreReady::new(&previous, restore_proxy);
            *session = Some(previous);
            Err(QuitError {
                message: error,
                recovery: QuitRecovery::Restarting(Box::new(ready)),
            })
        }
        Err(restart) => Err(QuitError {
            message: format!("{error}。恢复原 Mihomo 内核失败：{restart}"),
            recovery: QuitRecovery::RestartFailed,
        }),
    }
}

fn restore_proxy_on_failed_stop(
    outcome: CoreStopOutcome,
    had_proxy: bool,
    live_port: impl FnOnce() -> Result<u16, String>,
    enable_proxy: impl FnOnce(u16) -> Result<(), String>,
) -> Result<(), String> {
    if had_proxy && outcome == CoreStopOutcome::StillRunning {
        enable_proxy(live_port()?)?;
    }
    Ok(())
}

#[derive(Debug)]
struct StopFailure {
    outcome: Option<CoreStopOutcome>,
    proxy_lost: bool,
    message: String,
}

fn stop_with_proxy(
    had_proxy: bool,
    release_proxy: impl FnOnce() -> Result<(), String>,
    stop: impl FnOnce() -> CoreStopOutcome,
    live_port: impl FnOnce() -> Result<u16, String>,
    enable_proxy: impl FnOnce(u16) -> Result<(), String>,
) -> Result<(), StopFailure> {
    release_proxy().map_err(|error| StopFailure {
        outcome: None,
        proxy_lost: had_proxy,
        message: format!("恢复 Windows 原代理设置失败：{error}"),
    })?;

    let outcome = stop();
    if outcome == CoreStopOutcome::Stopped {
        return Ok(());
    }
    let restored = restore_proxy_on_failed_stop(outcome, had_proxy, live_port, enable_proxy);
    let proxy_lost = had_proxy && (outcome != CoreStopOutcome::StillRunning || restored.is_err());
    let mut message = match outcome {
        CoreStopOutcome::StillRunning => "Mihomo 仍在运行，停止失败".to_string(),
        _ => "未能确认 Mihomo 已停止".to_string(),
    };
    if let Err(error) = restored {
        message = format!("{message}。无法重新启用系统代理：{error}");
    }
    Err(StopFailure {
        outcome: Some(outcome),
        proxy_lost,
        message,
    })
}

fn stop_active_core(
    process: &MihomoProcess,
    proxy: &SystemProxy,
    runtime: &tokio::runtime::Runtime,
    api: &MihomoApi,
    keep_proxy: bool,
) -> Result<(), StopFailure> {
    stop_with_proxy(
        !keep_proxy && proxy.applied_port().is_some(),
        || {
            if !keep_proxy && proxy.applied_by_us() {
                proxy.disable()?;
            }
            Ok(())
        },
        || process.stop_and_confirm(4000),
        || read_live_proxy_port(runtime, api.get_configs()),
        |port| proxy.enable(port),
    )
}

fn read_live_proxy_port(
    runtime: &tokio::runtime::Runtime,
    configs: impl std::future::Future<Output = Result<serde_json::Value, String>>,
) -> Result<u16, String> {
    let config = runtime
        .block_on(async { tokio::time::timeout(Duration::from_secs(2), configs).await })
        .map_err(|_| "读取内核当前端口超时".to_string())??;
    config
        .get("mixed-port")
        .and_then(serde_json::Value::as_u64)
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port > 0)
        .ok_or_else(|| "无法确认内核当前代理端口".to_string())
}

struct ScriptRunReport {
    profile_name: String,
    steps: Vec<StepOutcome>,
    pipeline_error: Option<String>,
}

impl ScriptRunReport {
    fn record(self, repository: &mut ScriptRepository) {
        let mut entries = Vec::new();
        for step in self.steps {
            let (level, summary) = if step.status == ScriptRunStatus::Success {
                (
                    ScriptLogLevel::Info,
                    format!("执行成功 · {} ms", step.elapsed_ms),
                )
            } else if step.skipped {
                (
                    ScriptLogLevel::Warning,
                    format!("执行失败，已跳过 · {}", step.error),
                )
            } else {
                (ScriptLogLevel::Error, format!("执行失败 · {}", step.error))
            };
            entries.push(ScriptLogEntry::now(
                level,
                &step.script_id,
                &step.script_name,
                format!("[{}] {summary}", self.profile_name),
            ));
            entries.extend(step.logs.into_iter().map(|log| {
                ScriptLogEntry::now(log.level, &step.script_id, &step.script_name, log.message)
            }));
        }
        if let Some(error) = self.pipeline_error {
            entries.push(ScriptLogEntry::now(
                ScriptLogLevel::Error,
                "",
                "",
                format!("[{}] {error}", self.profile_name),
            ));
        }
        repository.append_logs(entries);
    }
}

impl CoreConfig {
    fn prepare(
        self,
        core_path: Option<&Path>,
        data_dir: &Path,
        runtime: &Path,
    ) -> (
        Result<RuntimeConfigResult, ConfigError>,
        Option<ScriptRunReport>,
    ) {
        if self.steps.is_empty() {
            return (
                RuntimeConfig::build(&self.raw_yaml, &self.settings).map_err(|e| (e, None)),
                None,
            );
        }
        let pipeline = PipelineRequest {
            raw_yaml: self.raw_yaml,
            profile_name: self.profile_name.clone(),
            settings: self.settings,
            steps: self.steps,
            limits: ScriptExecutionLimits::from(&self.script_settings),
            stop_on_error: self.script_settings.stop_on_error,
            apply_client_settings: true,
            compute_diff: false,
        };
        let validator = core_path.map(|core| (core, data_dir, 20_000));
        let candidate_dir = runtime.parent().unwrap_or_else(|| Path::new("."));
        let result = ConfigComposer::compose_validated(pipeline, candidate_dir, validator, None);
        let report = ScriptRunReport {
            profile_name: self.profile_name,
            steps: result.steps,
            pipeline_error: (!result.ok && result.failing_script_id.is_none())
                .then(|| result.error.clone()),
        };
        let prepared = if result.ok {
            Ok(RuntimeConfigResult {
                yaml: result.final_yaml,
                warnings: result.warnings,
            })
        } else {
            Err((result.error, result.failing_script_id))
        };
        (prepared, Some(report))
    }
}

fn commit_runtime_config(path: &Path, yaml: &str) -> Result<(), ConfigError> {
    write_file_atomic(path, yaml.as_bytes()).map_err(|e| (format!("写入运行时配置失败：{e}"), None))
}

#[derive(Debug, Clone)]
pub enum AppEvent {
    Notify {
        level: LogLevel,
        message: String,
    },
    ThemeChanged(String),
    UpdateAvailable(UpdateInfo),
    ScriptRemoteUpdated {
        script_name: String,
        before_sha: String,
        after_sha: String,
        before_code: String,
        after_code: String,
    },
    RequestOpenEditorConfig(String),
    RequestOpenEditorScript(String),
}

pub struct AppState {
    pub demo: bool,
    pub window_visible: bool,
    pub settings: AppSettings,
    pub core_state: CoreState,
    pub core_version: String,
    pub started_at: Option<Instant>,
    pub connected_secs: u64,
    pub last_traffic_at: Option<Instant>,

    pub profiles: ProfileStore,
    pub profile_busy: bool,
    pub scripts: ScriptRepository,
    pub script_busy: bool,

    pub groups: Vec<ProxyGroup>,
    pub selected_group: Option<String>,
    pub testing_group: bool,
    pending_delay_tests: HashSet<String>,
    // Row revisions are independent of traffic totals and other app updates.
    connections: ConnectionsSnapshot,
    connections_revision: u64,
    rules: Vec<RuleItem>,
    rules_revision: u64,

    pub traffic_history: VecDeque<TrafficSample>,
    pub latest_traffic: TrafficSample,
    pub memory_history: VecDeque<MemorySample>,
    pub latest_memory: MemorySample,

    pub exit_info: ExitInfo,
    pub site_latencies: Vec<SiteLatency>,
    pub lan_ip: String,

    pub logs: VecDeque<LogEntry>,
    next_log_id: u64,

    pub latest_update: Option<UpdateInfo>,
    pub update_checking: bool,
    pub update_status_text: String,
    pub update_download_state: UpdateDownloadState,

    rt: Arc<tokio::runtime::Runtime>,
    system_proxy: Arc<SystemProxy>,
    process: Arc<MihomoProcess>,
    traffic_shutdown: Option<watch::Sender<bool>>,
    incoming_logs: Arc<Mutex<Vec<(LogLevel, String)>>>,
    incoming_exit: Arc<Mutex<Option<ProcessExitReason>>>,
    incoming_traffic: Arc<Mutex<Vec<TrafficSample>>>,

    last_probe_at: Option<Instant>,
    site_probe: Option<NetworkProbe>,
    site_probe_generation: u64,
    pending_probe_refresh: bool,
    last_sub_attempt: HashMap<String, Instant>,
    pending_script_rollback: HashMap<String, ScriptRollback>,
    core_operations: Arc<CoreOperations>,
    active_core_api: Option<MihomoApi>,
    pending_core_update: PendingCoreUpdate,
    pending_tun_request: Option<PendingTunRequest>,
    switching_to_system_proxy: bool,
    shutting_down: bool,

    _tasks: Vec<Task<()>>,
}

impl EventEmitter<AppEvent> for AppState {}

impl AppState {
    pub fn new(demo: bool, smoke_test: bool, cx: &mut Context<Self>) -> Self {
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(4)
                .enable_all()
                .thread_name("nyanq-tokio")
                .build()
                .expect("build tokio runtime"),
        );

        let (settings, settings_error) =
            SettingsStore::default_store().load_for_startup(!demo && !smoke_test);

        let profiles = ProfileStore::open_default();
        let scripts = ScriptRepository::open_default();
        let lan_ip = if demo {
            "192.168.1.24".to_string()
        } else {
            local_lan_ip()
        };

        let incoming_logs: Arc<Mutex<Vec<(LogLevel, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let incoming_exit: Arc<Mutex<Option<ProcessExitReason>>> = Arc::new(Mutex::new(None));
        let incoming_traffic: Arc<Mutex<Vec<TrafficSample>>> = Arc::new(Mutex::new(Vec::new()));

        let process = Arc::new(MihomoProcess::new());
        {
            let log_q = incoming_logs.clone();
            let exit_q = incoming_exit.clone();
            process.set_callbacks(
                Arc::new(move |line| {
                    let level = infer_core_log_level(&line);
                    if let Ok(mut g) = log_q.lock() {
                        g.push((level, line));
                    }
                }),
                Arc::new(move |reason| {
                    if let Ok(mut g) = exit_q.lock() {
                        *g = Some(reason);
                    }
                }),
            );
        }

        let mut state = Self {
            demo,
            window_visible: true,
            settings,
            core_state: CoreState::Stopped,
            core_version: String::new(),
            started_at: None,
            connected_secs: 0,
            last_traffic_at: None,
            profiles,
            profile_busy: false,
            scripts,
            script_busy: false,
            groups: Vec::new(),
            selected_group: None,
            testing_group: false,
            pending_delay_tests: HashSet::new(),
            connections: ConnectionsSnapshot::default(),
            connections_revision: 0,
            rules: Vec::new(),
            rules_revision: 0,
            traffic_history: VecDeque::with_capacity(MAX_TRAFFIC_SAMPLES),
            latest_traffic: TrafficSample::default(),
            memory_history: VecDeque::with_capacity(MAX_MEMORY_SAMPLES),
            latest_memory: MemorySample::default(),
            exit_info: ExitInfo::default(),
            site_latencies: initial_site_latencies(),
            lan_ip,
            logs: VecDeque::with_capacity(MAX_LOG_ENTRIES),
            next_log_id: 1,
            latest_update: None,
            update_checking: false,
            update_status_text: String::new(),
            update_download_state: UpdateDownloadState::Idle,
            rt,
            system_proxy: Arc::new(SystemProxy::new()),
            process,
            traffic_shutdown: None,
            incoming_logs,
            incoming_exit,
            incoming_traffic,
            last_probe_at: None,
            site_probe: None,
            site_probe_generation: 0,
            pending_probe_refresh: false,
            last_sub_attempt: HashMap::new(),
            pending_script_rollback: HashMap::new(),
            core_operations: Arc::default(),
            active_core_api: None,
            pending_core_update: PendingCoreUpdate::default(),
            pending_tun_request: None,
            switching_to_system_proxy: false,
            shutting_down: false,
            _tasks: Vec::new(),
        };

        if demo {
            state.populate_demo_data();
        } else {
            if let Some(error) = settings_error {
                state.append_log(LogLevel::Error, error);
            }
            if let Some(error) = state.profiles.load_error() {
                let message = format!("配置目录索引未能加载，已保留原文件：{error}");
                state.append_log(LogLevel::Error, message);
            }
            if let Some(error) = state.scripts.load_error() {
                let message = format!("脚本目录未能加载，已保留原文件：{error}");
                state.append_log(LogLevel::Error, message);
            }
            state.append_log(
                LogLevel::Info,
                format!("Nyan-Q {} 已就绪（GPUI Kit）", nyanq_core::VERSION),
            );
        }

        state.start_background_loops(cx);
        state
    }

    pub fn tokio(&self) -> Arc<tokio::runtime::Runtime> {
        self.rt.clone()
    }

    pub fn connections(&self) -> &ConnectionsSnapshot {
        &self.connections
    }

    pub(crate) fn connections_revision(&self) -> u64 {
        self.connections_revision
    }

    pub(crate) fn rules(&self) -> (&[RuleItem], u64) {
        (&self.rules, self.rules_revision)
    }

    fn replace_connections(&mut self, snapshot: ConnectionsSnapshot) {
        self.connections = snapshot;
        self.connections_revision = self.connections_revision.wrapping_add(1);
    }

    pub fn tray_status(&self) -> TrayStatus {
        // The regular core takes over the same Windows proxy from the TUN core.
        // Keep showing the selected mode while the listener is being replaced.
        let switching = self.switching_to_system_proxy
            && !self.settings.tun_enabled
            && self.settings.system_proxy_enabled
            && !self.shutting_down
            && self.core_state != CoreState::Failed;
        TrayStatus::from_state(
            if switching {
                CoreState::Running
            } else {
                self.core_state
            },
            self.settings.tun_enabled,
            self.settings.system_proxy_enabled,
            &self.settings.mode,
        )
    }

    pub fn tray_tooltip(&self) -> String {
        if self.core_state == CoreState::Running {
            let active_name = self
                .profiles
                .active_profile()
                .map(|p| p.name.as_str())
                .unwrap_or("未选择配置");
            format!(
                "Nyan-Q · {}\n{}  ·  下载 {}  上传 {}",
                self.core_state.label_zh(),
                active_name,
                format_rate(self.latest_traffic.down_bps),
                format_rate(self.latest_traffic.up_bps)
            )
        } else {
            format!("Nyan-Q · {}", self.core_state.label_zh())
        }
    }

    pub fn api(&self) -> MihomoApi {
        self.active_core_api.clone().unwrap_or_else(|| {
            MihomoApi::new(self.settings.controller_port, self.settings.secret.clone())
        })
    }

    fn core_mixed_port(&self) -> u16 {
        self.core_operations
            .mixed_port()
            .unwrap_or(self.settings.mixed_port)
    }

    pub fn has_visible_update(&self) -> Option<&UpdateInfo> {
        let info = self.latest_update.as_ref()?;
        if !self.settings.skipped_update_version.is_empty()
            && info
                .version
                .eq_ignore_ascii_case(&self.settings.skipped_update_version)
        {
            return None;
        }
        Some(info)
    }

    pub fn append_log(&mut self, level: LogLevel, message: impl Into<String>) {
        let msg = message.into();
        let min_lvl = LogLevel::from_config_str(&self.settings.app_log_level);
        if level >= min_lvl && self.settings.app_log_to_file && !self.demo {
            write_app_log_line(level, &msg);
        }
        let id = self.next_log_id;
        self.next_log_id = self.next_log_id.wrapping_add(1);
        if self.logs.len() >= MAX_LOG_ENTRIES {
            self.logs.pop_front();
        }
        self.logs.push_back(LogEntry {
            id,
            timestamp: Local::now(),
            level,
            message: msg,
        });
    }

    pub fn clear_logs(&mut self, cx: &mut Context<Self>) {
        self.logs.clear();
        cx.notify();
    }

    pub fn set_window_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.window_visible == visible {
            return;
        }
        self.window_visible = visible;
        if visible && !self.demo && self.core_state == CoreState::Running {
            // Immediate API refresh on foreground restore
            self.refresh_api_snapshot(cx);
            // Respect 45-second cooldown before refreshing external exit IP / site probes
            let cooldown_ok = self.pending_probe_refresh
                || self
                    .last_probe_at
                    .map(|t| t.elapsed() >= Duration::from_secs(45))
                    .unwrap_or(true);
            if cooldown_ok {
                self.pending_probe_refresh = false;
                self.refresh_network_probes(cx);
            }
            self.sample_memory();
            cx.notify();
        }
    }

    // =========================================================================
    // Core Lifecycle: Start / Stop / Restart / Hot-Reload
    // =========================================================================

    pub fn start_on_launch(&mut self, cx: &mut Context<Self>) {
        self.start_on_launch_with(SettingsStore::is_elevated(), ensure_tun_helper, cx);
    }

    fn start_on_launch_with(
        &mut self,
        elevated: bool,
        ensure_helper: impl FnOnce() -> Result<(), String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.demo || self.profiles.active_profile().is_none() {
            return;
        }
        if !self.settings.tun_enabled || elevated {
            self.start_core(cx);
            return;
        }
        self.prepare_tun_helper(true, ensure_helper, cx);
    }

    fn begin_core_lifecycle(&mut self) -> CoreRequest {
        // Cancelled probes cannot clear these flags in their stale callbacks.
        self.pending_delay_tests.clear();
        self.testing_group = false;
        self.core_operations.begin_lifecycle()
    }

    pub fn start_core(&mut self, cx: &mut Context<Self>) {
        if self.shutting_down {
            return;
        }
        if let Some(request) = &mut self.pending_tun_request {
            request.start_core = true;
            return;
        }
        if self.demo {
            self.core_state = CoreState::Running;
            cx.notify();
            return;
        }
        if matches!(
            self.core_state,
            CoreState::Running | CoreState::Starting | CoreState::Stopping
        ) {
            return;
        }

        if self.profiles.load_error().is_some()
            && let Err(error) = self.profiles.load()
        {
            self.cancel_proxy_handoff(cx);
            self.emit_notify(LogLevel::Error, error, cx);
            return;
        }
        let Some(active) = self.profiles.active_profile().cloned() else {
            self.cancel_proxy_handoff(cx);
            self.emit_notify(
                LogLevel::Warning,
                "请先在「配置」页导入 Clash / Mihomo 订阅或本地 YAML 文件",
                cx,
            );
            return;
        };

        let Some(core_path) = AppPaths::resolve_core_path(&self.settings.core_path) else {
            self.core_state = CoreState::Failed;
            self.cancel_proxy_handoff(cx);
            self.emit_notify(
                LogLevel::Error,
                "未找到 mihomo.exe，请在「设置 → 内核」中指定路径",
                cx,
            );
            cx.notify();
            return;
        };

        let raw_yaml = match self.profiles.read_config_content(&active.id) {
            Ok(c) => c,
            Err(e) => {
                self.core_state = CoreState::Failed;
                self.cancel_proxy_handoff(cx);
                self.emit_notify(LogLevel::Error, e, cx);
                cx.notify();
                return;
            }
        };

        self.core_state = CoreState::Starting;
        self.active_core_api = None;
        self.append_log(
            LogLevel::Info,
            format!("正在为配置「{}」构建运行时配置并启动 Mihomo…", active.name),
        );
        cx.notify();

        let operations = self.core_operations.clone();
        let request = self.begin_core_lifecycle();
        self.pending_core_update = PendingCoreUpdate::default();
        let config = self.core_config(active, raw_yaml);
        let data_dir = AppPaths::data_dir();
        let runtime_cfg = AppPaths::runtime_config_file();
        let process = self.process.clone();
        let tun = self.settings.tun_enabled;
        let controller_port = self.settings.controller_port;
        let secret = self.settings.secret.clone();
        let mixed_port = self.settings.mixed_port;

        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let build_res = cx
                .background_spawn(async move {
                    let (prepared, script_run) =
                        config.prepare(Some(&core_path), &data_dir, &runtime_cfg);
                    operations.with_session(request, |active| {
                        let built = prepared?;
                        let use_service = tun && ServiceClient::is_available();
                        let session = CoreSession {
                            executable: (!use_service).then_some(core_path), data_dir, runtime_path: runtime_cfg,
                            controller_port, secret, mixed_port, yaml: built.yaml, mode_override: None,
                        };
                        session.launch(&process).map_err(|error| (error, None))?;
                        let ready = CoreReady::new(&session, true);
                        *active = Some(session);
                        Ok::<_, ConfigError>((built.warnings, use_service, ready))
                    }).map(|result| (result, script_run))
                })
                .await;

            let Some((build_res, script_run)) = build_res else { return; };
            let _ = this.update(cx, |state, cx| {
                if !state.core_operations.is_current(request) {
                    return;
                }
                if let Some(report) = script_run {
                    report.record(&mut state.scripts);
                }
                match build_res {
                    Ok((warnings, use_service, ready)) => {
                        for w in warnings {
                            state.append_log(LogLevel::Warning, w);
                        }
                        state.pending_script_rollback.clear();
                        state.append_log(
                            LogLevel::Info,
                            if use_service {
                                "Mihomo 已通过 NyanQHelperService（TUN 权限服务）启动，正在等待控制器就绪…"
                            } else {
                                "Mihomo 进程已启动，正在等待控制器就绪…"
                            },
                        );
                        state.poll_until_core_ready(request, ready, cx);
                        cx.notify();
                    }
                    Err((err, failing_sid)) => {
                        state.core_state = CoreState::Failed;
                        state.cancel_proxy_handoff(cx);
                        if let Some(sid) = failing_sid {
                            state.try_auto_rollback_script(&sid);
                        }
                        state.emit_notify(LogLevel::Error, format!("启动失败：{err}"), cx);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn poll_until_core_ready(
        &mut self,
        request: CoreRequest,
        ready: CoreReady,
        cx: &mut Context<Self>,
    ) {
        let rt = self.rt.clone();
        let operations = self.core_operations.clone();
        let process = self.process.clone();
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let deadline = Instant::now() + Duration::from_secs(35);
            let mut exited = false;
            while operations.is_current(request) && Instant::now() < deadline {
                if !process.is_running() {
                    exited = true;
                    break;
                }
                let version_res = cx
                    .background_spawn({
                        let api = ready.api.clone();
                        let override_mode = ready.mode_override.clone();
                        let rt = rt.clone();
                        let operations = operations.clone();
                        async move {
                            let (version, _) = rt.block_on(api.get_version())?;
                            if let Some(mode) = override_mode {
                                operations
                                    .run(request, || {
                                        rt.block_on(operations.until_lifecycle_changes(
                                            request,
                                            api.patch_mode(&mode),
                                        ))
                                    })
                                    .flatten()
                                    .ok_or_else(|| "启动请求已过期".to_string())??;
                            }
                            Ok::<_, String>(version)
                        }
                    })
                    .await;

                if let Ok(version) = version_res {
                    let finished = this
                        .update(cx, |state, cx| {
                            if !state.core_operations.is_current(request) {
                                return true;
                            }
                            if !state.process.is_running() {
                                return false;
                            }
                            state.on_core_ready(version, ready.clone(), cx);
                            true
                        })
                        .unwrap_or(true);
                    if finished {
                        return;
                    }
                }
                cx.background_executor()
                    .timer(Duration::from_millis(800))
                    .await;
            }

            if !operations.is_current(request) {
                return;
            }
            if !exited {
                cx.background_spawn(async move {
                    operations.with_session(request, |session| {
                        if process.stop_and_wait(2500) {
                            *session = None;
                        }
                    })
                })
                .await;
            }
            let _ = this.update(cx, |state, cx| {
                if !state.core_operations.is_current(request) {
                    return;
                }
                state.core_state = CoreState::Failed;
                state.cancel_proxy_handoff(cx);
                let message = if exited {
                    "Mihomo 内核在控制器就绪前退出，请检查日志"
                } else {
                    "等待 Mihomo 控制器就绪超时（35 秒），请检查日志或端口占用"
                };
                state.emit_notify(LogLevel::Error, message, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn cancel_proxy_handoff(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.switching_to_system_proxy) {
            return;
        }
        if self.system_proxy.applied_by_us()
            && let Err(error) = self.system_proxy.disable()
        {
            self.emit_notify(LogLevel::Warning, error, cx);
        }
        cx.notify();
    }

    fn on_core_ready(&mut self, version: String, ready: CoreReady, cx: &mut Context<Self>) {
        self.invalidate_site_probe();
        self.core_state = CoreState::Running;
        self.active_core_api = Some(ready.api);
        self.core_version = version.clone();
        self.started_at = Some(Instant::now());
        self.connected_secs = 0;
        self.traffic_history.clear();
        self.append_log(
            LogLevel::Info,
            format!("Mihomo {version} 已就绪并进入保护状态"),
        );

        if ready.restore_proxy
            && self.settings.system_proxy_enabled
            && self.system_proxy.applied_port() != Some(ready.mixed_port)
            && let Err(e) = self.system_proxy.enable(ready.mixed_port)
        {
            self.cancel_proxy_handoff(cx);
            self.settings.system_proxy_enabled = false;
            let _ = SettingsStore::default_store().save(&self.settings);
            self.emit_notify(LogLevel::Warning, format!("开启系统代理失败：{e}"), cx);
        }
        self.switching_to_system_proxy = false;

        self.start_traffic_stream();
        self.refresh_api_snapshot(cx);
        self.refresh_rules(cx);
        if self.window_visible {
            self.refresh_network_probes(cx);
        } else {
            self.pending_probe_refresh = true;
        }
        cx.notify();
    }

    fn start_traffic_stream(&mut self) {
        self.stop_traffic_stream();
        let (tx, rx) = watch::channel(false);
        self.traffic_shutdown = Some(tx);
        let api = self.api();
        let q = self.incoming_traffic.clone();
        self.rt.spawn(async move {
            api.run_traffic_stream(rx, move |sample| {
                if let Ok(mut g) = q.lock() {
                    g.push(sample);
                }
            })
            .await;
        });
    }

    fn stop_traffic_stream(&mut self) {
        if let Some(tx) = self.traffic_shutdown.take() {
            let _ = tx.send(true);
        }
    }

    pub fn stop_core(&mut self, restart_after: bool, cx: &mut Context<Self>) {
        if self.shutting_down {
            return;
        }
        if self.demo {
            self.core_state = if restart_after {
                CoreState::Running
            } else {
                CoreState::Stopped
            };
            cx.notify();
            return;
        }
        let operations = self.core_operations.clone();
        let request = self.begin_core_lifecycle();
        if !restart_after {
            self.cancel_proxy_handoff(cx);
        }
        if self.core_state == CoreState::Stopped {
            if let Some(pending) = &mut self.pending_tun_request {
                pending.start_core = restart_after;
                return;
            }
            if restart_after {
                self.start_core(cx);
            }
            return;
        }

        let was_running = self.core_state == CoreState::Running
            || (self.core_state == CoreState::Stopping && self.active_core_api.is_some());
        self.core_state = CoreState::Stopping;
        self.stop_traffic_stream();
        cx.notify();

        let process = self.process.clone();
        let proxy = self.system_proxy.clone();
        let keep_proxy = self.switching_to_system_proxy;
        let rt = self.rt.clone();
        let api = self.api();
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let Some(outcome) = cx
                .background_spawn(async move {
                    operations.with_session(request, |session| {
                        let api = session.as_ref().map(CoreSession::api).unwrap_or(api);
                        let outcome = stop_active_core(&process, &proxy, &rt, &api, keep_proxy);
                        if outcome.is_ok() {
                            *session = None;
                        }
                        outcome
                    })
                })
                .await
            else {
                return;
            };
            let stopped = outcome.is_ok();
            let _ = this.update(cx, |state, cx| {
                if !state.core_operations.is_current(request) {
                    return;
                }
                if let Err(failure) = outcome {
                    if state.switching_to_system_proxy
                        && failure.outcome == Some(CoreStopOutcome::StillRunning)
                    {
                        // The privileged instance never stopped, so TUN is still active.
                        state.switching_to_system_proxy = false;
                        state.settings.tun_enabled = true;
                        let _ = SettingsStore::default_store().save(&state.settings);
                    } else {
                        state.cancel_proxy_handoff(cx);
                    }
                    if failure.proxy_lost && state.settings.system_proxy_enabled {
                        state.settings.system_proxy_enabled = false;
                        let _ = SettingsStore::default_store().save(&state.settings);
                    }
                    let still_running = match failure.outcome {
                        Some(CoreStopOutcome::StillRunning) => true,
                        None => was_running,
                        _ => false,
                    };
                    state.core_state = if still_running {
                        CoreState::Running
                    } else {
                        CoreState::Failed
                    };
                    if still_running {
                        if !state.settings.system_proxy_enabled
                            && state.system_proxy.applied_port().is_some()
                            && let Err(error) = state.system_proxy.disable()
                        {
                            state.emit_notify(LogLevel::Warning, error, cx);
                        }
                        state.start_traffic_stream();
                    }
                    state.emit_notify(LogLevel::Warning, failure.message, cx);
                } else {
                    state.core_state = CoreState::Stopped;
                    state.active_core_api = None;
                    state.started_at = None;
                    state.connected_secs = 0;
                    state.latest_traffic = TrafficSample::default();
                    state.traffic_history.clear();
                    state.replace_connections(ConnectionsSnapshot::default());
                    state.append_log(LogLevel::Info, "Mihomo 内核已停止");
                }
                cx.notify();
            });
            if stopped && restart_after {
                cx.background_executor()
                    .timer(Duration::from_millis(220))
                    .await;
                let _ = this.update(cx, |state, cx| {
                    if state.core_operations.is_current(request) {
                        state.start_core(cx);
                    }
                });
            }
        })
        .detach();
    }

    pub fn restart_core(&mut self, cx: &mut Context<Self>) {
        self.stop_core(true, cx);
    }

    pub fn schedule_config_reload(&mut self, cx: &mut Context<Self>) {
        if self.shutting_down || self.demo {
            return;
        }
        if self.core_state == CoreState::Starting {
            self.restart_core(cx);
            return;
        }
        if self.core_state != CoreState::Running {
            return;
        }
        self.pending_core_update.reload = true;
        self.schedule_core_update(cx);
    }

    fn schedule_core_update(&mut self, cx: &mut Context<Self>) {
        let request = self.core_operations.begin_update();
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            cx.background_executor()
                .timer(Duration::from_millis(160))
                .await;
            let _ = this.update(cx, |state, cx| state.perform_core_update(request, cx));
        })
        .detach();
    }

    fn core_config(&self, active: Profile, raw_yaml: String) -> CoreConfig {
        CoreConfig {
            raw_yaml,
            profile_name: active.name,
            settings: self.settings.clone(),
            steps: self.scripts.resolve_steps(&active.id),
            script_settings: self.scripts.settings().clone(),
        }
    }

    fn perform_core_update(&mut self, request: CoreRequest, cx: &mut Context<Self>) {
        if self.core_state != CoreState::Running || !self.core_operations.is_current(request) {
            return;
        }
        let pending = self.pending_core_update;
        let config = pending.reload.then(|| {
            let active = self
                .profiles
                .active_profile()
                .cloned()
                .ok_or_else(|| ("当前没有可重载的活动配置".to_string(), None))?;
            let raw_yaml = self
                .profiles
                .read_config_content(&active.id)
                .map_err(|e| (e, None))?;
            Ok(self.core_config(active, raw_yaml))
        });
        let desired_mode = self.settings.mode.clone();
        let mixed_port = self.settings.mixed_port;
        let data_dir = AppPaths::data_dir();
        let runtime_cfg = AppPaths::runtime_config_file();
        let core_path = AppPaths::resolve_core_path(&self.settings.core_path);
        let api = self.api();
        let rt = self.rt.clone();
        let operations = self.core_operations.clone();

        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let outcome = cx
                .background_spawn(async move {
                    let (prepared, script_run) = match config {
                        Some(Ok(config)) => {
                            let (prepared, report) =
                                config.prepare(core_path.as_deref(), &data_dir, &runtime_cfg);
                            (Some(prepared), report)
                        }
                        Some(Err(error)) => (Some(Err(error)), None),
                        None => (None, None),
                    };
                    operations
                        .with_session(request, |session| {
                            rt.block_on(operations.until_lifecycle_changes(request, async {
                                let reload = if let Some(prepared) = prepared {
                                    Some(
                                        async {
                                            let built = prepared?;
                                            commit_runtime_config(&runtime_cfg, &built.yaml)?;
                                            api.reload_config(&runtime_cfg)
                                                .await
                                                .map_err(|e| (e, None))?;
                                            if let Some(session) = session.as_mut() {
                                                session.yaml = built.yaml;
                                                session.mixed_port = mixed_port;
                                                session.mode_override = None;
                                            }
                                            Ok::<_, ConfigError>(built.warnings)
                                        }
                                        .await,
                                    )
                                } else {
                                    None
                                };
                                // A successful reload already applied the mode from the same snapshot.
                                let mode = if pending.mode && !matches!(reload, Some(Ok(_))) {
                                    let result = api.patch_mode(&desired_mode).await;
                                    if result.is_ok()
                                        && let Some(session) = session.as_mut()
                                    {
                                        session.mode_override = Some(desired_mode);
                                    }
                                    Some(result)
                                } else {
                                    None
                                };
                                (reload, mode)
                            }))
                        })
                        .flatten()
                        .map(|(reload, mode)| (reload, mode, script_run))
                })
                .await;

            let Some((reload, mode, script_run)) = outcome else {
                return;
            };
            let _ = this.update(cx, |state, cx| {
                if matches!(reload, Some(Ok(_)))
                    && state.core_operations.is_current_lifecycle(request)
                    && let Err(error) = state.system_proxy.rebind(state.core_mixed_port())
                {
                    if state.system_proxy.applied_port().is_none() {
                        state.settings.system_proxy_enabled = false;
                        let _ = SettingsStore::default_store().save(&state.settings);
                    }
                    state.emit_notify(LogLevel::Error, error, cx);
                    cx.notify();
                }
                if state.core_state != CoreState::Running
                    || !state.core_operations.is_current(request)
                {
                    return;
                }
                if let Some(report) = script_run {
                    report.record(&mut state.scripts);
                }
                state.pending_core_update = PendingCoreUpdate::default();
                match reload {
                    Some(Ok(warnings)) => {
                        state.invalidate_site_probe();
                        for w in warnings {
                            state.append_log(LogLevel::Warning, w);
                        }
                        state.pending_script_rollback.clear();
                        state.append_log(LogLevel::Info, "运行时配置已热重载");
                        state.refresh_api_snapshot(cx);
                        state.refresh_rules(cx);
                        if state.window_visible {
                            state.refresh_network_probes(cx);
                        }
                        cx.notify();
                    }
                    Some(Err((err, failing_sid))) => {
                        if let Some(sid) = failing_sid {
                            state.try_auto_rollback_script(&sid);
                        }
                        state.emit_notify(LogLevel::Error, format!("热重载配置失败：{err}"), cx);
                        cx.notify();
                    }
                    None => {}
                }
                match mode {
                    Some(Ok(())) => {
                        state.invalidate_site_probe();
                        if state.window_visible {
                            state.refresh_network_probes(cx);
                        }
                    }
                    Some(Err(error)) => state.emit_notify(LogLevel::Error, error, cx),
                    _ => {}
                }
            });
        })
        .detach();
    }

    fn try_auto_rollback_script(&mut self, script_id: &str) {
        if let Some(rollback) = self.pending_script_rollback.remove(script_id)
            && rollback.restore_if_current(&mut self.scripts, script_id)
        {
            let prev_vid = rollback.previous_version;
            self.append_log(
                LogLevel::Warning,
                format!("远程脚本更新导致配置生成失败，已自动回滚到版本 {prev_vid}"),
            );
        }
    }

    // =========================================================================
    // Mode / System Proxy / TUN / Settings
    // =========================================================================

    pub fn set_mode(&mut self, mode: &str, cx: &mut Context<Self>) {
        let normalized = nyanq_core::settings::normalize_mode(mode);
        if self.settings.mode == normalized {
            return;
        }
        self.settings.mode = normalized.clone();
        if !self.demo {
            let _ = SettingsStore::default_store().save(&self.settings);
        }
        let label = match normalized.as_str() {
            "global" => "全局模式",
            "direct" => "直连模式",
            _ => "规则模式",
        };
        self.append_log(LogLevel::Info, format!("已切换为{label}"));
        cx.notify();

        if !self.demo && !self.shutting_down {
            match self.core_state {
                CoreState::Running => {
                    self.pending_core_update.mode = true;
                    self.schedule_core_update(cx);
                }
                CoreState::Starting => self.restart_core(cx),
                _ => {}
            }
        }
    }

    pub fn set_system_proxy(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.shutting_down {
            return;
        }
        self.settings.system_proxy_enabled = enabled;
        if !enabled {
            self.cancel_proxy_handoff(cx);
        }
        if self.demo {
            cx.notify();
            return;
        }
        let _ = SettingsStore::default_store().save(&self.settings);
        if self.core_state == CoreState::Running {
            let port = self.core_mixed_port();
            let res = if enabled {
                self.system_proxy.enable(port)
            } else {
                self.system_proxy.disable()
            };
            if let Err(e) = res {
                self.settings.system_proxy_enabled = !enabled;
                let _ = SettingsStore::default_store().save(&self.settings);
                self.emit_notify(LogLevel::Error, e, cx);
            } else {
                self.append_log(
                    LogLevel::Info,
                    if enabled {
                        format!("已开启 Windows 系统代理（127.0.0.1:{port}）")
                    } else {
                        "已关闭 Windows 系统代理".to_string()
                    },
                );
            }
        }
        cx.notify();
    }

    pub fn set_allow_lan(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.settings.allow_lan == enabled {
            return;
        }
        self.settings.allow_lan = enabled;
        if !self.demo {
            let _ = SettingsStore::default_store().save(&self.settings);
            self.schedule_config_reload(cx);
        }
        cx.notify();
    }

    pub fn set_tun_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.set_tun_enabled_with(enabled, SettingsStore::is_elevated(), ensure_tun_helper, cx);
    }

    fn set_tun_enabled_with(
        &mut self,
        enabled: bool,
        already_elevated: bool,
        ensure_helper: impl FnOnce() -> Result<(), String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.shutting_down {
            return;
        }
        if let Some(request) = &mut self.pending_tun_request {
            request.enabled = enabled;
            if !enabled && self.settings.tun_enabled {
                self.apply_tun_enabled(false, cx);
            }
            return;
        }
        if self.settings.tun_enabled == enabled {
            return;
        }
        if !enabled || self.demo || already_elevated {
            self.apply_tun_enabled(enabled, cx);
            return;
        }

        self.prepare_tun_helper(false, ensure_helper, cx);
    }

    fn prepare_tun_helper(
        &mut self,
        start_core: bool,
        ensure_helper: impl FnOnce() -> Result<(), String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.shutting_down {
            return;
        }
        if let Some(request) = &mut self.pending_tun_request {
            request.start_core |= start_core;
            return;
        }
        self.pending_tun_request = Some(PendingTunRequest {
            enabled: true,
            start_core,
        });
        self.append_log(LogLevel::Info, "正在检查或安装 NyanQHelperService…");
        cx.notify();

        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let ready = cx.background_spawn(async move { ensure_helper() }).await;

            let _ = this.update(cx, |state, cx| {
                let Some(request) = state.pending_tun_request.take() else {
                    return;
                };
                if state.shutting_down {
                    return;
                }
                if request.enabled {
                    match ready {
                        Ok(()) if !state.settings.tun_enabled => {
                            state
                                .append_log(LogLevel::Info, "Helper 服务已就绪，正在启用 TUN 模式");
                            state.apply_tun_enabled(true, cx);
                        }
                        Ok(()) => {}
                        Err(error) => {
                            if state.settings.tun_enabled {
                                state.apply_tun_enabled(false, cx);
                            }
                            state.emit_notify(
                                LogLevel::Error,
                                format!("启用 TUN 失败：{error}"),
                                cx,
                            );
                        }
                    }
                }
                if request.start_core {
                    state.start_core(cx);
                }
            });
        })
        .detach();
    }

    fn apply_tun_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.settings.tun_enabled = enabled;
        if !self.demo {
            if !enabled
                && self.settings.system_proxy_enabled
                && matches!(self.core_state, CoreState::Starting | CoreState::Running)
            {
                self.switching_to_system_proxy = true;
            }
            let _ = SettingsStore::default_store().save(&self.settings);
            if !enabled {
                self.append_log(LogLevel::Info, "已关闭 TUN 模式，正在切回普通权限内核…");
            }
            if matches!(self.core_state, CoreState::Starting | CoreState::Running) {
                self.restart_core(cx);
            }
        }
        cx.notify();
    }

    pub fn set_theme(&mut self, theme: &str, cx: &mut Context<Self>) {
        let normalized = nyanq_core::settings::normalize_theme(theme);
        if self.settings.theme == normalized {
            return;
        }
        self.settings.theme = normalized.clone();
        if !self.demo {
            let _ = SettingsStore::default_store().save(&self.settings);
        }
        crate::theme::apply_app_theme(&normalized, None, cx);
        cx.emit(AppEvent::ThemeChanged(normalized));
        cx.notify();
    }

    pub fn update_settings(
        &mut self,
        mut next: AppSettings,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.shutting_down {
            return Err("应用正在退出，暂时无法保存设置".to_string());
        }
        next.core_path = next.core_path.trim().to_string();
        if next.delay_test_url.trim().is_empty() {
            next.delay_test_url = nyanq_core::types::DEFAULT_DELAY_TEST_URL.to_string();
        }
        if next.controller_port == next.mixed_port {
            return Err("混合端口和控制器端口不能相同".to_string());
        }
        let prev = self.settings.clone();
        if next.core_path != prev.core_path
            && !next.core_path.is_empty()
            && AppPaths::resolve_core_path(&next.core_path).is_none()
        {
            return Err("指定的 Mihomo 路径不存在或无法访问".to_string());
        }
        let tun_toggled = next.tun_enabled != prev.tun_enabled;
        let needs_restart = next.controller_port != prev.controller_port
            || next.secret != prev.secret
            || next.core_path != prev.core_path;
        let needs_reload = next.mixed_port != prev.mixed_port
            || next.allow_lan != prev.allow_lan
            || next.ipv6 != prev.ipv6
            || next.log_level != prev.log_level;

        // Preserve TUN transition through dedicated helper-installer path
        let desired_tun = next.tun_enabled;
        next.tun_enabled = prev.tun_enabled;

        if !self.demo {
            let store = SettingsStore::default_store();
            store
                .save(&next)
                .map_err(|error| format!("保存设置失败：{error}"))?;
            if next.auto_launch != prev.auto_launch
                && let Err(error) = SettingsStore::apply_launch_at_login(next.auto_launch)
            {
                return match store.save(&prev) {
                    Ok(()) => Err(error),
                    Err(restore_error) => Err(format!("{error}。恢复原设置失败：{restore_error}")),
                };
            }
        }
        self.settings = next;

        if tun_toggled && !desired_tun {
            // The TUN restart also applies any other pending settings.
            self.set_tun_enabled(false, cx);
        } else if !self.demo
            && needs_restart
            && matches!(self.core_state, CoreState::Starting | CoreState::Running)
        {
            self.restart_core(cx);
        } else if needs_reload {
            self.schedule_config_reload(cx);
        }
        if tun_toggled && desired_tun {
            self.set_tun_enabled(desired_tun, cx);
        }
        cx.notify();
        Ok(())
    }

    // =========================================================================
    // Proxies & Connections
    // =========================================================================

    pub fn select_proxy(&mut self, group: String, proxy: String, cx: &mut Context<Self>) {
        if let Some(g) = self.groups.iter_mut().find(|g| g.name == group) {
            g.now = proxy.clone();
        }
        cx.notify();

        if self.demo || self.core_state != CoreState::Running {
            return;
        }
        let api = self.api();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let res = cx
                .background_spawn(async move { rt.block_on(api.select_proxy(&group, &proxy)) })
                .await;
            if let Err(e) = res {
                let _ = this.update(cx, |s, cx| s.emit_notify(LogLevel::Error, e, cx));
            } else {
                let _ = this.update(cx, |s, _| s.invalidate_site_probe());
                cx.background_executor()
                    .timer(Duration::from_millis(1000))
                    .await;
                let _ = this.update(cx, |s, cx| {
                    if s.window_visible {
                        s.refresh_network_probes(cx);
                    }
                });
            }
        })
        .detach();
    }

    pub fn test_group_delays(&mut self, group_name: String, cx: &mut Context<Self>) {
        let Some(group) = self.groups.iter().find(|g| g.name == group_name) else {
            return;
        };
        let nodes: Vec<String> = group
            .nodes
            .iter()
            .filter(|n| {
                !n.name.eq_ignore_ascii_case("DIRECT") && !n.name.eq_ignore_ascii_case("REJECT")
            })
            .map(|n| n.name.clone())
            .collect();
        if nodes.is_empty() {
            return;
        }

        if self.demo {
            let seed = Local::now().timestamp_subsec_millis() as i32;
            if let Some(g) = self.groups.iter_mut().find(|g| g.name == group_name) {
                for (i, n) in g.nodes.iter_mut().enumerate() {
                    if !n.name.eq_ignore_ascii_case("DIRECT")
                        && !n.name.eq_ignore_ascii_case("REJECT")
                    {
                        n.delay = 28 + ((seed + (i as i32) * 37) % 165).abs();
                    }
                }
            }
            cx.notify();
            return;
        }

        if self.core_state != CoreState::Running || self.testing_group {
            return;
        }
        self.measure_node_delays(nodes, true, cx);
    }

    pub fn test_single_node_delay(&mut self, node_name: String, cx: &mut Context<Self>) {
        if node_name.eq_ignore_ascii_case("DIRECT") || node_name.eq_ignore_ascii_case("REJECT") {
            return;
        }
        if self.demo {
            let delay = 25 + (Local::now().timestamp_subsec_millis() as i32 % 140);
            for g in &mut self.groups {
                for n in &mut g.nodes {
                    if n.name == node_name {
                        n.delay = delay;
                    }
                }
            }
            cx.notify();
            return;
        }
        if self.core_state != CoreState::Running {
            return;
        }
        self.measure_node_delays(vec![node_name], false, cx);
    }

    fn measure_node_delays(&mut self, mut nodes: Vec<String>, group: bool, cx: &mut Context<Self>) {
        nodes.retain(|name| !name.is_empty() && self.pending_delay_tests.insert(name.clone()));
        if nodes.is_empty() {
            return;
        }
        if group {
            self.testing_group = true;
            cx.notify();
        }
        let operations = self.core_operations.clone();
        let request = operations.current_lifecycle();
        let api = self.api();
        let rt = self.rt.clone();
        let test_url = self.settings.delay_test_url.clone();
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let results = cx
                .background_spawn(async move {
                    let tests = nodes.into_iter().map(|node| {
                        let api = &api;
                        let url = &test_url;
                        async move {
                            let delay = api.test_delay(&node, url).await;
                            (node, delay)
                        }
                    });
                    rt.block_on(
                        operations.until_lifecycle_changes(
                            request,
                            futures_util::future::join_all(tests),
                        ),
                    )
                })
                .await;
            let _ = this.update(cx, |state, cx| {
                if !state.core_operations.is_current_lifecycle(request) {
                    return;
                }
                if group {
                    state.testing_group = false;
                }
                let results: HashMap<_, _> = results.unwrap_or_default().into_iter().collect();
                state
                    .pending_delay_tests
                    .retain(|name| !results.contains_key(name));
                for node in state.groups.iter_mut().flat_map(|g| &mut g.nodes) {
                    if let Some(delay) = results.get(&node.name) {
                        node.delay = *delay;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn close_connection(&mut self, id: String, cx: &mut Context<Self>) {
        let previous_count = self.connections.connections.len();
        self.connections.connections.retain(|c| c.id != id);
        if self.connections.connections.len() != previous_count {
            self.connections_revision = self.connections_revision.wrapping_add(1);
        }
        cx.notify();
        if self.demo || self.core_state != CoreState::Running {
            return;
        }
        let api = self.api();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let res = cx
                .background_spawn(async move { rt.block_on(api.close_connection(&id)) })
                .await;
            if let Err(e) = res {
                let _ = this.update(cx, |s, cx| s.emit_notify(LogLevel::Error, e, cx));
            }
        })
        .detach();
    }

    pub fn close_all_connections(&mut self, cx: &mut Context<Self>) {
        if !self.connections.connections.is_empty() {
            self.connections.connections.clear();
            self.connections_revision = self.connections_revision.wrapping_add(1);
        }
        cx.notify();
        if self.demo || self.core_state != CoreState::Running {
            return;
        }
        let api = self.api();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let res = cx
                .background_spawn(async move { rt.block_on(api.close_all_connections()) })
                .await;
            if let Err(e) = res {
                let _ = this.update(cx, |s, cx| s.emit_notify(LogLevel::Error, e, cx));
            }
        })
        .detach();
    }

    // =========================================================================
    // Profiles CRUD & Subscription Download
    // =========================================================================

    pub fn import_profile_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        match self.profiles.import_local_file(&path, None) {
            Ok(p) => {
                self.emit_notify(LogLevel::Info, format!("已导入配置「{}」", p.name), cx);
                self.apply_active_profile(cx);
            }
            Err(e) => {
                self.emit_notify(LogLevel::Error, e, cx);
            }
        }
    }

    pub fn import_profile_url(
        &mut self,
        name: String,
        url: String,
        interval_hours: u32,
        cx: &mut Context<Self>,
    ) {
        if self.profile_busy {
            return;
        }
        self.profile_busy = true;
        cx.notify();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let dl = cx
                .background_spawn({
                    let u = url.clone();
                    async move { rt.block_on(download_subscription(&u)) }
                })
                .await;

            let _ = this.update(cx, |state, cx| {
                state.profile_busy = false;
                match dl {
                    Ok(sub) => {
                        let desired_name = if !name.trim().is_empty() {
                            name
                        } else if let Some(t) = sub.title {
                            t
                        } else {
                            nyanq_core::formatters::url_host_display(&url)
                        };
                        match state.profiles.import_raw_content(
                            &desired_name,
                            &sub.bytes,
                            ProfileKind::Remote,
                            &url,
                            interval_hours,
                            sub.user_info,
                        ) {
                            Ok(p) => {
                                state.emit_notify(
                                    LogLevel::Info,
                                    format!("已导入订阅「{}」", p.name),
                                    cx,
                                );
                                state.apply_active_profile(cx);
                            }
                            Err(e) => state.emit_notify(LogLevel::Error, e, cx),
                        }
                    }
                    Err(e) => state.emit_notify(LogLevel::Error, e, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn refresh_profile(&mut self, id: String, cx: &mut Context<Self>) {
        if self.profile_busy {
            return;
        }
        let Some(profile) = self.profiles.find(&id).cloned() else {
            return;
        };
        if !profile.is_remote() || profile.url.is_empty() {
            return;
        }
        if self.demo {
            self.emit_notify(
                LogLevel::Info,
                format!("演示模式：订阅「{}」已是最新", profile.name),
                cx,
            );
            return;
        }
        self.profile_busy = true;
        self.last_sub_attempt.insert(id.clone(), Instant::now());
        cx.notify();

        let rt = self.rt.clone();
        let url = profile.url.clone();
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let dl = cx
                .background_spawn(async move { rt.block_on(download_subscription(&url)) })
                .await;
            let _ = this.update(cx, |state, cx| {
                state.profile_busy = false;
                match dl {
                    Ok(sub) => {
                        match state
                            .profiles
                            .apply_remote_download(&id, &sub.bytes, sub.user_info)
                        {
                            Ok(updated) => {
                                state.emit_notify(
                                    LogLevel::Info,
                                    format!("订阅「{}」已更新", updated.name),
                                    cx,
                                );
                                if updated.active {
                                    state.schedule_config_reload(cx);
                                }
                            }
                            Err(e) => state.emit_notify(LogLevel::Error, e, cx),
                        }
                    }
                    Err(e) => state.emit_notify(LogLevel::Error, e, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn activate_profile(&mut self, id: String, cx: &mut Context<Self>) {
        match self.profiles.set_active(&id) {
            Ok(p) => {
                self.append_log(LogLevel::Info, format!("已切换配置为「{}」", p.name));
                self.apply_active_profile(cx);
            }
            Err(e) => self.emit_notify(LogLevel::Error, e, cx),
        }
    }

    fn apply_active_profile(&mut self, cx: &mut Context<Self>) {
        self.pending_script_rollback.clear();
        if !self.demo {
            match self.core_state {
                CoreState::Starting | CoreState::Running => self.schedule_config_reload(cx),
                CoreState::Stopped | CoreState::Failed => self.start_core(cx),
                CoreState::Stopping => {}
            }
        }
        cx.notify();
    }

    pub fn delete_profile(&mut self, id: String, cx: &mut Context<Self>) {
        let was_active = self.profiles.active_id() == id;
        match self.profiles.delete_profile(&id) {
            Ok(()) => {
                self.last_sub_attempt.remove(&id);
                let known: HashSet<String> = self
                    .profiles
                    .profiles()
                    .iter()
                    .map(|p| p.id.clone())
                    .collect();
                let _ = self.scripts.retain_profiles(&known);
                if was_active && !self.demo {
                    if self.profiles.active_profile().is_some() {
                        self.apply_active_profile(cx);
                    } else if matches!(self.core_state, CoreState::Starting | CoreState::Running) {
                        self.stop_core(false, cx);
                    }
                }
                cx.notify();
            }
            Err(e) => self.emit_notify(LogLevel::Error, e, cx),
        }
    }

    pub fn save_profile_content(
        &mut self,
        id: &str,
        content: &str,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        let saved = self.profiles.save_config_content(id, content)?;
        let is_active = saved.active;
        if is_active {
            self.schedule_config_reload(cx);
        }
        cx.notify();
        Ok(is_active)
    }

    pub fn rename_profile(
        &mut self,
        id: &str,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Result<Profile, String> {
        let p = self.profiles.rename_profile(id, name)?;
        cx.notify();
        Ok(p)
    }

    pub fn update_profile_remote(
        &mut self,
        id: &str,
        name: &str,
        url: &str,
        interval_hours: u32,
        cx: &mut Context<Self>,
    ) -> Result<Profile, String> {
        let p = self
            .profiles
            .update_remote_settings(id, name, url, interval_hours)?;
        self.last_sub_attempt.remove(id);
        cx.notify();
        Ok(p)
    }

    pub fn set_profile_update_interval(
        &mut self,
        id: &str,
        hours: u32,
        cx: &mut Context<Self>,
    ) -> Result<Profile, String> {
        let p = self.profiles.set_update_interval(id, hours)?;
        self.last_sub_attempt.remove(id);
        cx.notify();
        Ok(p)
    }

    // =========================================================================
    // Scripts CRUD, Bindings, Rollback, Remote Check
    // =========================================================================

    pub fn create_local_script(
        &mut self,
        name: &str,
        bind_only_profile_id: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Result<ScriptMetadata, String> {
        let meta = self.scripts.create_script(
            name,
            nyanq_scripting::DEFAULT_NEW_SCRIPT_TEMPLATE,
            ScriptSourceKind::Local,
            "",
            "",
            true,
            "",
            "",
        )?;
        if let Some(pid) = bind_only_profile_id {
            let all_ids: Vec<String> = self
                .profiles
                .profiles()
                .iter()
                .map(|p| p.id.clone())
                .collect();
            self.scripts
                .set_bindings(&meta.id, false, &[pid.to_string()], &all_ids)?;
        }
        self.scripts
            .append_log(ScriptLogLevel::Info, &meta.id, &meta.name, "新建本地脚本");
        cx.notify();
        Ok(meta)
    }

    pub fn import_script_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let content = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(e) => {
                self.emit_notify(LogLevel::Error, format!("读取脚本文件失败：{e}"), cx);
                return;
            }
        };
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("导入脚本");
        match self.scripts.create_script(
            name,
            &content,
            ScriptSourceKind::Local,
            &path.to_string_lossy(),
            "",
            true,
            "",
            "",
        ) {
            Ok(meta) => {
                self.scripts.append_log(
                    ScriptLogLevel::Info,
                    &meta.id,
                    &meta.name,
                    "从本地文件导入",
                );
                self.schedule_config_reload(cx);
                cx.emit(AppEvent::RequestOpenEditorScript(meta.id));
                cx.notify();
            }
            Err(e) => self.emit_notify(LogLevel::Error, e, cx),
        }
    }

    pub fn import_script_url(&mut self, name: String, url: String, cx: &mut Context<Self>) {
        if self.script_busy {
            return;
        }
        self.script_busy = true;
        cx.notify();
        let rt = self.rt.clone();
        let proxy_port = if self.core_state == CoreState::Running {
            Some(self.core_mixed_port())
        } else {
            None
        };
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let dl = cx
                .background_spawn({
                    let u = url.clone();
                    async move { rt.block_on(download_script(&u, None, None, proxy_port, 30_000)) }
                })
                .await;
            let _ = this.update(cx, |state, cx| {
                state.script_busy = false;
                match dl {
                    Ok(out) => {
                        let desired = if name.trim().is_empty() {
                            nyanq_core::formatters::url_host_display(&url)
                        } else {
                            name
                        };
                        match state.scripts.create_script(
                            &desired,
                            &out.content,
                            ScriptSourceKind::Remote,
                            "",
                            &url,
                            true,
                            out.etag.as_deref().unwrap_or(""),
                            out.last_modified.as_deref().unwrap_or(""),
                        ) {
                            Ok(meta) => {
                                state.scripts.append_log(
                                    ScriptLogLevel::Info,
                                    &meta.id,
                                    &meta.name,
                                    "从远程 URL 导入并确认信任",
                                );
                                state.schedule_config_reload(cx);
                                state.emit_notify(
                                    LogLevel::Info,
                                    format!("已导入远程脚本「{}」", meta.name),
                                    cx,
                                );
                            }
                            Err(e) => state.emit_notify(LogLevel::Error, e, cx),
                        }
                    }
                    Err(e) => state.emit_notify(LogLevel::Error, e, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn check_script_remote_update(&mut self, id: String, manual: bool, cx: &mut Context<Self>) {
        if self.script_busy {
            return;
        }
        let Some(meta) = self.scripts.find(&id).cloned() else {
            return;
        };
        if !meta.is_remote() || meta.url.is_empty() {
            return;
        }
        let before_code = manual.then(|| self.scripts.read_content(&id).unwrap_or_default());
        let before_sha = meta.client_sha256.clone();
        let prev_vid = meta.current_version().map(|v| v.id.clone());

        self.script_busy = true;
        cx.notify();
        let rt = self.rt.clone();
        let proxy_port = if self.core_state == CoreState::Running {
            Some(self.core_mixed_port())
        } else {
            None
        };

        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let dl = cx
                .background_spawn({
                    let u = meta.url.clone();
                    let etag = meta.etag.clone();
                    let lm = meta.last_modified.clone();
                    async move {
                        rt.block_on(download_script(
                            &u,
                            Some(&etag),
                            Some(&lm),
                            proxy_port,
                            30_000,
                        ))
                    }
                })
                .await;

            let _ = this.update(cx, |state, cx| {
                state.script_busy = false;
                match dl {
                    Ok(out) => {
                        let after_code = manual.then(|| out.content.clone());
                        let not_modified = out.not_modified;
                        match state.scripts.apply_remote_download(&meta, out, manual) {
                            Ok(RemoteCheckResult::Updated(updated)) => {
                                if let (Some(previous_version), Some(current)) =
                                    (prev_vid, updated.current_version())
                                {
                                    state.pending_script_rollback.insert(
                                        id.clone(),
                                        ScriptRollback {
                                            previous_version,
                                            remote_version: current.id.clone(),
                                        },
                                    );
                                }
                                let note = format!("远程更新 {}", &updated.client_sha256[..12]);
                                state.scripts.append_log(
                                    ScriptLogLevel::Info,
                                    &id,
                                    &updated.name,
                                    &note,
                                );
                                state.schedule_config_reload(cx);
                                if let (Some(before_code), Some(after_code)) =
                                    (before_code, after_code)
                                {
                                    cx.emit(AppEvent::ScriptRemoteUpdated {
                                        script_name: updated.name,
                                        before_sha,
                                        after_sha: updated.client_sha256,
                                        before_code,
                                        after_code,
                                    });
                                }
                            }
                            Ok(RemoteCheckResult::Unchanged) if manual => {
                                let message = if not_modified {
                                    "已是最新版本"
                                } else {
                                    "内容无变化"
                                };
                                state.emit_notify(
                                    LogLevel::Info,
                                    format!("脚本「{}」{message}", meta.name),
                                    cx,
                                );
                            }
                            Ok(RemoteCheckResult::Skipped) => {
                                let message = "远程检查期间脚本版本或设置已变更，已保留当前脚本";
                                if state.scripts.find(&id).is_some_and(|script| {
                                    script.is_remote() && script.url == meta.url
                                }) {
                                    let _ = state.scripts.set_remote_check_meta(
                                        &id,
                                        None,
                                        None,
                                        Some(message.to_string()),
                                    );
                                }
                                if manual {
                                    state.emit_notify(LogLevel::Warning, message, cx);
                                }
                            }
                            Ok(RemoteCheckResult::Unchanged) => {}
                            Err(error) => {
                                let _ = state.scripts.set_remote_check_meta(
                                    &id,
                                    None,
                                    None,
                                    Some(error.clone()),
                                );
                                state.emit_notify(LogLevel::Error, error, cx);
                            }
                        }
                    }
                    Err(e) => {
                        if state.scripts.remote_check_is_current(&meta, manual) {
                            let _ = state.scripts.set_remote_check_meta(
                                &id,
                                None,
                                None,
                                Some(e.clone()),
                            );
                        }
                        if manual {
                            state.emit_notify(LogLevel::Error, e, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn save_script_content(
        &mut self,
        id: &str,
        content: &str,
        cx: &mut Context<Self>,
    ) -> Result<ScriptMetadata, String> {
        if let Err(diag) = nyanq_scripting::engine::ScriptEngine::validate_syntax(content) {
            return Err(format!(
                "JavaScript 语法错误（第 {} 行第 {} 列）：{}",
                diag.line + 1,
                diag.column + 1,
                diag.message
            ));
        }
        let (meta, changed) = self.scripts.update_content(id, content, "手动保存", true)?;
        if changed {
            self.pending_script_rollback.remove(id);
            self.scripts
                .append_log(ScriptLogLevel::Info, &meta.id, &meta.name, "手动保存");
            self.schedule_config_reload(cx);
        }
        cx.notify();
        Ok(meta)
    }

    pub fn rollback_script(
        &mut self,
        id: &str,
        version_id: &str,
        cx: &mut Context<Self>,
    ) -> Result<ScriptMetadata, String> {
        let meta = self.scripts.restore_version(id, version_id)?;
        self.pending_script_rollback.remove(id);
        self.scripts.append_log(
            ScriptLogLevel::Info,
            &meta.id,
            &meta.name,
            format!("回滚到版本 {version_id}"),
        );
        self.schedule_config_reload(cx);
        cx.notify();
        Ok(meta)
    }

    pub fn set_script_enabled(&mut self, id: &str, enabled: bool, cx: &mut Context<Self>) {
        if self.scripts.set_enabled(id, enabled).is_ok() {
            self.schedule_config_reload(cx);
            cx.notify();
        }
    }

    pub fn move_script(&mut self, id: &str, delta: i32, cx: &mut Context<Self>) {
        if let Ok(true) = self.scripts.move_script(id, delta) {
            self.schedule_config_reload(cx);
            cx.notify();
        }
    }

    pub fn delete_script(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Err(e) = self.scripts.remove_script(id) {
            self.emit_notify(LogLevel::Error, e, cx);
        } else {
            self.schedule_config_reload(cx);
            cx.notify();
        }
    }

    pub fn set_script_bindings(
        &mut self,
        script_id: &str,
        global: bool,
        enabled_profiles: &[String],
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let all_ids: Vec<String> = self
            .profiles
            .profiles()
            .iter()
            .map(|p| p.id.clone())
            .collect();
        self.scripts
            .set_bindings(script_id, global, enabled_profiles, &all_ids)?;
        self.schedule_config_reload(cx);
        cx.notify();
        Ok(())
    }

    pub fn update_script_settings(
        &mut self,
        settings: ScriptSettings,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.scripts.update_settings(settings)?;
        cx.notify();
        Ok(())
    }

    // =========================================================================
    // Network Probes & App Update Checker
    // =========================================================================

    pub fn refresh_exit_ip(&mut self, cx: &mut Context<Self>) {
        if self.demo || self.core_state != CoreState::Running {
            return;
        }
        self.exit_info.probing = true;
        cx.notify();
        let rt = self.rt.clone();
        let port = Some(self.core_mixed_port());
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let info = cx
                .background_spawn(async move { rt.block_on(NetworkProbe::probe_exit_ip(port)) })
                .await;
            let _ = this.update(cx, |state, cx| {
                state.exit_info = info;
                state.last_probe_at = Some(Instant::now());
                cx.notify();
            });
        })
        .detach();
    }

    fn invalidate_site_probe(&mut self) {
        self.site_probe = None;
        self.site_probe_generation = self.site_probe_generation.wrapping_add(1);
        self.pending_probe_refresh = true;
    }

    pub fn refresh_site_latencies(&mut self, cx: &mut Context<Self>) {
        if self.demo || self.core_state != CoreState::Running {
            return;
        }
        let port = Some(self.core_mixed_port());
        let probe = match &self.site_probe {
            Some(probe) if probe.proxy_port() == port => probe.clone(),
            _ => match NetworkProbe::new(port) {
                Ok(probe) => {
                    self.site_probe = Some(probe.clone());
                    probe
                }
                Err(error) => {
                    self.site_latencies = initial_site_latencies();
                    self.emit_notify(LogLevel::Warning, error, cx);
                    cx.notify();
                    return;
                }
            },
        };
        self.pending_probe_refresh = false;
        self.site_probe_generation = self.site_probe_generation.wrapping_add(1);
        let generation = self.site_probe_generation;
        for s in &mut self.site_latencies {
            s.probing = true;
        }
        cx.notify();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let results = cx
                .background_spawn(async move { rt.block_on(probe.probe_all_sites()) })
                .await;
            let _ = this.update(cx, |state, cx| {
                if state.site_probe_generation != generation
                    || state.core_state != CoreState::Running
                {
                    return;
                }
                state.site_latencies = results;
                state.last_probe_at = Some(Instant::now());
                cx.notify();
            });
        })
        .detach();
    }

    pub fn refresh_network_probes(&mut self, cx: &mut Context<Self>) {
        self.refresh_exit_ip(cx);
        self.refresh_site_latencies(cx);
    }

    pub fn check_for_updates(&mut self, manual: bool, cx: &mut Context<Self>) {
        if self.update_checking || self.demo {
            return;
        }
        self.update_checking = true;
        if manual {
            self.update_status_text = "正在检查更新…".to_string();
        }
        cx.notify();

        let rt = self.rt.clone();
        let proxy_port = if self.core_state == CoreState::Running {
            Some(self.core_mixed_port())
        } else {
            None
        };
        let etag = self.settings.update_etag.clone();

        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let outcome = cx
                .background_spawn(async move {
                    let checker = UpdateChecker::default_checker();
                    rt.block_on(checker.check_for_updates(proxy_port, &etag))
                })
                .await;

            let _ = this.update(cx, |state, cx| {
                state.update_checking = false;
                state.settings.last_update_check_at = Utc::now().timestamp();
                match outcome {
                    Ok(UpdateCheckOutcome::UpdateAvailable { info, etag }) => {
                        state.settings.update_etag = etag;
                        let _ = SettingsStore::default_store().save(&state.settings);
                        state.update_status_text = format!("发现新版本 v{}", info.version);
                        state.latest_update = Some(info.clone());
                        if manual || state.has_visible_update().is_some() {
                            cx.emit(AppEvent::UpdateAvailable(info));
                        }
                    }
                    Ok(UpdateCheckOutcome::UpToDate { etag }) => {
                        state.settings.update_etag = etag;
                        let _ = SettingsStore::default_store().save(&state.settings);
                        state.update_status_text =
                            format!("当前已是最新版本 v{}", nyanq_core::VERSION);
                        if manual {
                            state.emit_notify(
                                LogLevel::Info,
                                format!("当前已是最新版本 v{}", nyanq_core::VERSION),
                                cx,
                            );
                        }
                    }
                    Err(e) => {
                        state.update_status_text = format!("检查更新失败：{e}");
                        if manual {
                            state.emit_notify(LogLevel::Warning, format!("检查更新失败：{e}"), cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn skip_update_version(&mut self, version: String, cx: &mut Context<Self>) {
        self.settings.skipped_update_version = version;
        if !self.demo {
            let _ = SettingsStore::default_store().save(&self.settings);
        }
        cx.notify();
    }

    pub fn start_update_download(&mut self, cx: &mut Context<Self>) {
        let Some(info) = self.latest_update.clone() else {
            return;
        };
        let is_installer = info.asset.as_ref().is_some_and(|a| a.is_installer);
        self.update_download_state = UpdateDownloadState::FetchingChecksums;
        cx.notify();

        let rt = self.rt.clone();
        let proxy_port = if self.core_state == CoreState::Running {
            Some(self.core_mixed_port())
        } else {
            None
        };
        let progress_shared: Arc<Mutex<(u64, u64)>> = Arc::new(Mutex::new((0, 0)));
        let prog_c = progress_shared.clone();

        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let dl_task = cx.background_spawn(async move {
                let checker = UpdateChecker::default_checker();
                rt.block_on(checker.download_and_verify(&info, proxy_port, move |r, t| {
                    if let Ok(mut g) = prog_c.lock() {
                        *g = (r, t);
                    }
                }))
            });

            // Poll progress while download runs
            let mut dl_task = Some(dl_task);
            let result = loop {
                if let Some(t) = dl_task.take() {
                    break t.await;
                }
            };
            let _ = progress_shared;

            let _ = this.update(cx, |state, cx| match result {
                Ok((path, sha256)) => {
                    state.update_download_state = UpdateDownloadState::Ready {
                        file_path: path.to_string_lossy().into_owned(),
                        sha256,
                        is_installer,
                    };
                    cx.notify();
                }
                Err(message) => {
                    state.update_download_state = UpdateDownloadState::Failed { message };
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // =========================================================================
    // Background Polling Loops & Power Saving
    // =========================================================================

    fn start_background_loops(&mut self, cx: &mut Context<Self>) {
        // 1-second tick: drains incoming process logs/exits/traffic, updates uptime, demo simulation
        let t1 = cx.spawn(async move |this, cx: &mut AsyncApp| {
            let mut tick_count: u64 = 0;
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                tick_count = tick_count.wrapping_add(1);

                let alive = this
                    .update(cx, |state, cx| {
                        if state.shutting_down {
                            return;
                        }
                        let mut changed = false;

                        // Drain process logs
                        let drained_logs: Vec<(LogLevel, String)> = state
                            .incoming_logs
                            .lock()
                            .map(|mut q| q.drain(..).collect())
                            .unwrap_or_default();
                        if !drained_logs.is_empty() {
                            for (lvl, line) in drained_logs {
                                state.append_log(lvl, line);
                            }
                            changed = true;
                        }

                        // Drain process unexpected exit
                        let exit_reason =
                            state.incoming_exit.lock().ok().and_then(|mut g| g.take());
                        if let Some(reason) = exit_reason
                            && state.core_state == CoreState::Running
                            && !state.process.is_running()
                        {
                            state.begin_core_lifecycle();
                            state.stop_traffic_stream();
                            state.active_core_api = None;
                            if state.system_proxy.applied_by_us() {
                                let _ = state.system_proxy.disable();
                            }
                            state.core_state = CoreState::Failed;
                            state.started_at = None;
                            if let ProcessExitReason::Crashed(msg) = reason {
                                state.emit_notify(LogLevel::Error, msg, cx);
                            }
                            changed = true;
                        }

                        // Drain /traffic samples
                        let drained_traffic: Vec<TrafficSample> = state
                            .incoming_traffic
                            .lock()
                            .map(|mut q| q.drain(..).collect())
                            .unwrap_or_default();
                        if !drained_traffic.is_empty() {
                            for s in drained_traffic {
                                state.push_traffic_sample(s);
                            }
                            state.last_traffic_at = Some(Instant::now());
                            changed = true;
                        } else if !state.demo
                            && state.core_state == CoreState::Running
                            && state
                                .last_traffic_at
                                .map(|t| t.elapsed() >= Duration::from_secs(3))
                                .unwrap_or(false)
                        {
                            state.push_traffic_sample(TrafficSample::default());
                            changed = true;
                        }

                        // Update uptime
                        if state.core_state == CoreState::Running {
                            if state.demo {
                                state.connected_secs += 1;
                                if state.window_visible {
                                    state.tick_demo_metrics();
                                }
                            } else if let Some(started) = state.started_at {
                                state.connected_secs = started.elapsed().as_secs();
                            }
                            changed = true;
                        }

                        // Memory sampling every 3s when window visible
                        if !state.demo && state.window_visible && tick_count.is_multiple_of(3) {
                            state.sample_memory();
                            changed = true;
                        }

                        // Foreground API polling: connections (2s), proxies (3s), configs (10s)
                        if !state.demo
                            && state.window_visible
                            && state.core_state == CoreState::Running
                        {
                            if tick_count.is_multiple_of(2) {
                                state.refresh_connections(cx);
                            }
                            if tick_count.is_multiple_of(3) {
                                state.refresh_proxies(cx);
                            }
                            if tick_count.is_multiple_of(10) {
                                state.refresh_config_mode(cx);
                            }
                            if tick_count.is_multiple_of(60) {
                                state.refresh_site_latencies(cx);
                            }
                            if tick_count.is_multiple_of(300) {
                                state.refresh_exit_ip(cx);
                            }
                        }

                        // Startup old installer cleanup at +5s
                        if !state.demo && tick_count == 5 {
                            UpdateChecker::default_checker().cleanup_old_installers(None);
                        }

                        // Auto update check at +20s and every 6h (throttled to 24h)
                        if !state.demo
                            && state.settings.auto_check_update
                            && (tick_count == 20 || tick_count.is_multiple_of(6 * 3600))
                        {
                            let now_ts = Utc::now().timestamp();
                            if now_ts - state.settings.last_update_check_at >= 24 * 3600 {
                                state.check_for_updates(false, cx);
                            }
                        }

                        // Auto subscription update check at +60s and every 15m
                        if !state.demo && (tick_count == 60 || tick_count.is_multiple_of(15 * 60)) {
                            state.maybe_auto_update_subscription(cx);
                        }

                        if !state.demo
                            && tick_count.is_multiple_of(60)
                            && !state.script_busy
                            && let Some(id) = state
                                .scripts
                                .next_due_update(Utc::now())
                                .map(|s| s.id.clone())
                        {
                            state.check_script_remote_update(id, false, cx);
                        }

                        if changed {
                            cx.notify();
                        }
                    })
                    .is_ok();

                if !alive {
                    break;
                }
            }
        });
        self._tasks.push(t1);

        // Helper service status poll loop (only active when running in service mode)
        let proc_c = self.process.clone();
        let t2 = cx.spawn(async move |this, cx: &mut AsyncApp| {
            loop {
                let Ok(active) = this.read_with(cx, |state, _| {
                    (!state.shutting_down
                        && state.core_state != CoreState::Stopping
                        && (matches!(state.core_state, CoreState::Starting | CoreState::Running)
                            || (state.process.is_running() && state.process.is_service_mode())
                            || state.process.has_pending_service_start()))
                    .then(|| {
                        (
                            state.core_operations.clone(),
                            state.core_operations.current_lifecycle(),
                        )
                    })
                }) else {
                    break;
                };
                let sleep_ms = if (proc_c.is_running() && proc_c.is_service_mode()
                    || proc_c.has_pending_service_start())
                    && let Some((operations, request)) = active
                {
                    let p = proc_c.clone();
                    cx.background_spawn(
                        async move { operations.run(request, || p.poll_service_tick()) },
                    )
                    .await
                    .unwrap_or(1000)
                } else {
                    1000
                };
                cx.background_executor()
                    .timer(Duration::from_millis(sleep_ms))
                    .await;
            }
        });
        self._tasks.push(t2);
    }

    fn maybe_auto_update_subscription(&mut self, cx: &mut Context<Self>) {
        if self.profile_busy {
            return;
        }
        let now = Utc::now();
        let sorted = self.profiles.sorted_profiles(); // active first
        for p in sorted {
            if !p.is_remote() || p.url.is_empty() || p.update_interval_hours == 0 {
                continue;
            }
            if self
                .last_sub_attempt
                .get(&p.id)
                .is_some_and(|t| t.elapsed() < Duration::from_secs(30 * 60))
            {
                continue;
            }
            let due = match p.updated_at {
                None => true,
                Some(dt) => {
                    now.signed_duration_since(dt).num_seconds()
                        >= (p.update_interval_hours as i64) * 3600
                }
            };
            if due {
                self.refresh_profile(p.id, cx);
                break;
            }
        }
    }

    fn push_traffic_sample(&mut self, s: TrafficSample) {
        self.latest_traffic = s;
        if self.traffic_history.len() >= MAX_TRAFFIC_SAMPLES {
            self.traffic_history.pop_front();
        }
        self.traffic_history.push_back(s);
    }

    fn sample_memory(&mut self) {
        let app_bytes = current_process_working_set_bytes();
        let core_bytes = self.process.working_set_bytes();
        let sample = MemorySample {
            app_bytes,
            core_bytes,
        };
        self.latest_memory = sample;
        if self.memory_history.len() >= MAX_MEMORY_SAMPLES {
            self.memory_history.pop_front();
        }
        self.memory_history.push_back(sample);
    }

    fn refresh_api_snapshot(&mut self, cx: &mut Context<Self>) {
        self.refresh_config_mode(cx);
        self.refresh_proxies(cx);
        self.refresh_connections(cx);
    }

    fn refresh_config_mode(&mut self, cx: &mut Context<Self>) {
        let api = self.api();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let res = cx
                .background_spawn(async move { rt.block_on(api.get_configs()) })
                .await;
            if let Ok(val) = res
                && let Some(mode) = val.get("mode").and_then(|v| v.as_str())
            {
                let norm = nyanq_core::settings::normalize_mode(mode);
                let _ = this.update(cx, |s, cx| {
                    if s.settings.mode != norm {
                        s.settings.mode = norm;
                        s.invalidate_site_probe();
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn refresh_proxies(&mut self, cx: &mut Context<Self>) {
        let api = self.api();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let res = cx
                .background_spawn(async move { rt.block_on(api.get_proxies()) })
                .await;
            if let Ok(groups) = res {
                let _ = this.update(cx, |s, cx| {
                    if s.selected_group
                        .as_ref()
                        .is_none_or(|cur| !groups.iter().any(|g| &g.name == cur))
                    {
                        s.selected_group = groups.first().map(|g| g.name.clone());
                    }
                    s.groups = groups;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn refresh_connections(&mut self, cx: &mut Context<Self>) {
        let api = self.api();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let res = cx
                .background_spawn(async move { rt.block_on(api.get_connections()) })
                .await;
            if let Ok(snap) = res {
                let _ = this.update(cx, |s, cx| {
                    s.replace_connections(snap);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn refresh_rules(&mut self, cx: &mut Context<Self>) {
        let api = self.api();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let res = cx
                .background_spawn(async move { rt.block_on(api.get_rules()) })
                .await;
            if let Ok(rules) = res {
                let _ = this.update(cx, |s, cx| {
                    s.rules = rules;
                    s.rules_revision = s.rules_revision.wrapping_add(1);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn emit_notify(&mut self, level: LogLevel, msg: impl Into<String>, cx: &mut Context<Self>) {
        let message = msg.into();
        self.append_log(level, message.clone());
        cx.emit(AppEvent::Notify { level, message });
    }

    pub(crate) fn shutdown_in_progress(&self) -> bool {
        self.shutting_down
    }

    pub(crate) fn request_quit(&mut self, installer: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.shutting_down {
            return;
        }
        self.shutting_down = true;
        let operations = self.core_operations.clone();
        let request = self.begin_core_lifecycle();
        self.stop_traffic_stream();
        let demo = self.demo;
        let process = self.process.clone();
        let proxy = self.system_proxy.clone();
        let proxy_was_enabled = proxy.applied_port().is_some();
        let previous_state = self.core_state;
        let api = self.api();
        let rt = self.rt.clone();
        self.core_state = CoreState::Stopping;
        cx.notify();

        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let cleaned = cx
                .background_spawn(async move {
                    operations
                        .with_session(request, |session| {
                            let restore_proxy = proxy.applied_port().is_some();
                            if !demo {
                                let api = session.as_ref().map(CoreSession::api).unwrap_or(api);
                                stop_active_core(&process, &proxy, &rt, &api, false).map_err(
                                    |failure| QuitError {
                                        message: failure.message,
                                        recovery: if failure.outcome
                                            == Some(CoreStopOutcome::Unconfirmed)
                                        {
                                            QuitRecovery::Unconfirmed
                                        } else {
                                            QuitRecovery::Continue
                                        },
                                    },
                                )?;
                            }
                            let previous = session
                                .take()
                                .filter(|_| previous_state == CoreState::Running);
                            if let Some(path) = installer {
                                launch_update_or_recover(
                                    || UpdateChecker::launch_installer(&path),
                                    previous,
                                    restore_proxy,
                                    |last| last.launch(&process),
                                    session,
                                )?;
                            }
                            Ok(())
                        })
                        .unwrap_or_else(|| {
                            Err(QuitError {
                                message: "退出请求已过期".to_string(),
                                recovery: QuitRecovery::Continue,
                            })
                        })
                })
                .await;
            match cleaned {
                Ok(()) => cx.update(|cx| cx.quit()),
                Err(QuitError { message, recovery }) => {
                    let _ = this.update(cx, |state, cx| {
                        state.shutting_down = false;
                        if proxy_was_enabled
                            && state.system_proxy.applied_port().is_none()
                            && !matches!(recovery, QuitRecovery::Restarting(_))
                        {
                            state.settings.system_proxy_enabled = false;
                            let _ = SettingsStore::default_store().save(&state.settings);
                        }
                        match recovery {
                            QuitRecovery::Restarting(ready) => {
                                state.core_state = CoreState::Starting;
                                state.poll_until_core_ready(request, *ready, cx);
                            }
                            QuitRecovery::Continue if previous_state == CoreState::Running => {
                                state.core_state = CoreState::Running;
                                if !state.demo {
                                    state.start_traffic_stream();
                                }
                            }
                            QuitRecovery::Unconfirmed | QuitRecovery::RestartFailed => {
                                state.core_state = CoreState::Failed
                            }
                            QuitRecovery::Continue => state.core_state = previous_state,
                            QuitRecovery::Stopped => {
                                state.active_core_api = None;
                                state.started_at = None;
                                state.connected_secs = 0;
                                state.core_state = if state.demo {
                                    previous_state
                                } else {
                                    CoreState::Stopped
                                };
                            }
                        }
                        state.emit_notify(LogLevel::Error, message, cx);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    // =========================================================================
    // Demo Data (rich interactive showcase matching Nyan-Q screenshots)
    // =========================================================================

    fn populate_demo_data(&mut self) {
        self.core_state = CoreState::Running;
        self.core_version = "v1.19.33".to_string();
        self.connected_secs = 2 * 3600 + 37 * 60 + 13;

        let _ = self.profiles.import_raw_content(
            "Aurora · 流媒体",
            STARTER_YAML.as_bytes(),
            ProfileKind::Remote,
            "https://example.com/sub/aurora",
            24,
            Some(nyanq_core::profile_store::SubscriptionUserInfo {
                upload: 4 * 1024 * 1024 * 1024,
                download: 28 * 1024 * 1024 * 1024,
                total: 100 * 1024 * 1024 * 1024,
                expire_at: Utc::now().timestamp() + 62 * 86400,
            }),
        );
        let _ = self.profiles.import_raw_content(
            "Nebula · 游戏专线",
            STARTER_YAML.as_bytes(),
            ProfileKind::Remote,
            "https://example.com/sub/nebula",
            24,
            Some(nyanq_core::profile_store::SubscriptionUserInfo {
                upload: 34 * 1024 * 1024 * 1024,
                download: 150 * 1024 * 1024 * 1024,
                total: 500 * 1024 * 1024 * 1024,
                expire_at: Utc::now().timestamp() + 20 * 86400,
            }),
        );

        let _ = self.scripts.create_script(
            "示例 · 规则整理",
            "// 演示：为订阅补充一条本地直连规则，并输出执行日志\nfunction main(config, profileName) {\n  console.log(`正在处理订阅: ${profileName}`);\n  const rules = Array.isArray(config.rules) ? config.rules : [];\n  const localRule = \"DOMAIN-SUFFIX,demo.nyanq,DIRECT\";\n  if (!rules.includes(localRule))\n    rules.unshift(localRule);\n  config.rules = rules;\n  return config;\n}\n",
            ScriptSourceKind::Local,
            "",
            "",
            true,
            "",
            "",
        );

        let demo_nodes = vec![
            ProxyNode {
                name: "DIRECT".into(),
                node_type: "Direct".into(),
                delay: -1,
                udp: true,
                alive: true,
            },
            ProxyNode {
                name: "香港 · 01".into(),
                node_type: "Shadowsocks".into(),
                delay: 58,
                udp: true,
                alive: true,
            },
            ProxyNode {
                name: "香港 · 02".into(),
                node_type: "Shadowsocks".into(),
                delay: 29,
                udp: true,
                alive: true,
            },
            ProxyNode {
                name: "东京 · Hikari".into(),
                node_type: "Hysteria2".into(),
                delay: 49,
                udp: true,
                alive: true,
            },
            ProxyNode {
                name: "东京 · Sakura".into(),
                node_type: "Hysteria2".into(),
                delay: 67,
                udp: true,
                alive: true,
            },
            ProxyNode {
                name: "新加坡 · Merlion".into(),
                node_type: "VLESS".into(),
                delay: 119,
                udp: true,
                alive: true,
            },
            ProxyNode {
                name: "台北 · 101".into(),
                node_type: "VMess".into(),
                delay: 73,
                udp: true,
                alive: true,
            },
            ProxyNode {
                name: "洛杉矶 · Apex".into(),
                node_type: "Trojan".into(),
                delay: 195,
                udp: true,
                alive: true,
            },
        ];
        self.groups = vec![
            ProxyGroup {
                name: "节点选择".into(),
                group_type: "Selector".into(),
                now: "东京 · Hikari".into(),
                nodes: demo_nodes.clone(),
            },
            ProxyGroup {
                name: "自动选择".into(),
                group_type: "URLTest".into(),
                now: "香港 · 02".into(),
                nodes: demo_nodes[1..].to_vec(),
            },
            ProxyGroup {
                name: "流媒体".into(),
                group_type: "Selector".into(),
                now: "香港 · 02".into(),
                nodes: demo_nodes[1..6].to_vec(),
            },
            ProxyGroup {
                name: "AI 服务".into(),
                group_type: "Selector".into(),
                now: "洛杉矶 · Apex".into(),
                nodes: demo_nodes[3..].to_vec(),
            },
            ProxyGroup {
                name: "游戏专线".into(),
                group_type: "Selector".into(),
                now: "东京 · Hikari".into(),
                nodes: demo_nodes[1..5].to_vec(),
            },
        ];
        self.selected_group = Some("节点选择".to_string());

        self.exit_info = ExitInfo {
            valid: true,
            probing: false,
            ip: "203.0.113.42".into(),
            country_code: "JP".into(),
            country: "日本".into(),
            region: "东京都".into(),
            city: "东京".into(),
            organization: "Demo Transit · AS64500".into(),
            error: String::new(),
            updated_at: Some(Utc::now()),
        };

        for (i, ms) in [58, 43, 52].into_iter().enumerate() {
            if let Some(s) = self.site_latencies.get_mut(i) {
                s.ok = true;
                s.delay_ms = ms;
                s.updated_at = Some(Utc::now());
            }
        }

        for i in 0..36 {
            let phase = i as f64 * 0.35;
            let down = (1_800_000.0 + (phase.sin() * 900_000.0)) as u64;
            let up = (110_000.0 + (phase.cos() * 32_000.0)) as u64;
            self.push_traffic_sample(TrafficSample {
                down_bps: down,
                up_bps: up,
            });
        }
        for i in 0..20 {
            let p = i as f64 * 0.4;
            let app = (68_000_000.0 + p.sin() * 4_000_000.0) as u64;
            let core = (46_000_000.0 + p.cos() * 3_000_000.0) as u64;
            self.memory_history.push_back(MemorySample {
                app_bytes: app,
                core_bytes: Some(core),
            });
        }
        self.latest_memory = *self.memory_history.back().unwrap();

        self.connections = ConnectionsSnapshot {
            upload_total: 417 * 1024 * 1024,
            download_total: 3_510_000_000,
            connections: vec![
                ConnectionItem {
                    id: "d1".into(),
                    host: "api.github.com:443".into(),
                    destination_ip: "140.82.114.6".into(),
                    dns_mode: "fake-ip".into(),
                    network: "TCP".into(),
                    conn_type: "HTTPS".into(),
                    process: "Nyan-Q.exe".into(),
                    rule: "DOMAIN-SUFFIX".into(),
                    chain: "节点选择 → 东京 · Hikari".into(),
                    upload: 610_000,
                    download: 2_800_000,
                    started_at: Some(Utc::now()),
                },
                ConnectionItem {
                    id: "d2".into(),
                    host: "www.youtube.com:443".into(),
                    destination_ip: "142.250.196.110".into(),
                    dns_mode: "fake-ip".into(),
                    network: "TCP".into(),
                    conn_type: "HTTPS".into(),
                    process: "msedge.exe".into(),
                    rule: "RULE-SET".into(),
                    chain: "流媒体 → 香港 · 02".into(),
                    upload: 298_000,
                    download: 7_500_000,
                    started_at: Some(Utc::now()),
                },
                ConnectionItem {
                    id: "d3".into(),
                    host: "api.openai.com:443".into(),
                    destination_ip: "104.18.7.192".into(),
                    dns_mode: "redir-host".into(),
                    network: "TCP".into(),
                    conn_type: "HTTPS".into(),
                    process: "code.exe".into(),
                    rule: "DOMAIN-SUFFIX".into(),
                    chain: "AI 服务 → 洛杉矶 · Apex".into(),
                    upload: 894_000,
                    download: 6_800_000,
                    started_at: Some(Utc::now()),
                },
                ConnectionItem {
                    id: "d4".into(),
                    host: "cdn.jsdelivr.net:443".into(),
                    destination_ip: "104.16.85.20".into(),
                    dns_mode: "fake-ip".into(),
                    network: "TCP".into(),
                    conn_type: "HTTPS".into(),
                    process: "msedge.exe".into(),
                    rule: "GEOIP".into(),
                    chain: "节点选择 → 东京 · Sakura".into(),
                    upload: 295_000,
                    download: 7_100_000,
                    started_at: Some(Utc::now()),
                },
                ConnectionItem {
                    id: "d5".into(),
                    host: "store.steampowered.com:443".into(),
                    destination_ip: "23.208.163.48".into(),
                    dns_mode: "fake-ip".into(),
                    network: "TCP".into(),
                    conn_type: "HTTPS".into(),
                    process: "steam.exe".into(),
                    rule: "RULE-SET".into(),
                    chain: "游戏专线 → 东京 · Hikari".into(),
                    upload: 49_000,
                    download: 2_800_000,
                    started_at: Some(Utc::now()),
                },
                ConnectionItem {
                    id: "d6".into(),
                    host: "1.1.1.1:53".into(),
                    destination_ip: "1.1.1.1".into(),
                    dns_mode: "".into(),
                    network: "UDP".into(),
                    conn_type: "DNS".into(),
                    process: "mihomo.exe".into(),
                    rule: "MATCH".into(),
                    chain: "节点选择 → 东京 · Hikari".into(),
                    upload: 887_000,
                    download: 8_600_000,
                    started_at: Some(Utc::now()),
                },
                ConnectionItem {
                    id: "d7".into(),
                    host: "music.163.com:443".into(),
                    destination_ip: "59.111.181.38".into(),
                    dns_mode: "".into(),
                    network: "TCP".into(),
                    conn_type: "HTTPS".into(),
                    process: "cloudmusic.exe".into(),
                    rule: "GEOIP".into(),
                    chain: "DIRECT".into(),
                    upload: 174_000,
                    download: 7_600_000,
                    started_at: Some(Utc::now()),
                },
                ConnectionItem {
                    id: "d8".into(),
                    host: "discord.com:443".into(),
                    destination_ip: "162.159.135.232".into(),
                    dns_mode: "fake-ip".into(),
                    network: "TCP".into(),
                    conn_type: "HTTPS".into(),
                    process: "Discord.exe".into(),
                    rule: "DOMAIN".into(),
                    chain: "节点选择 → 新加坡 · Merlion".into(),
                    upload: 266_000,
                    download: 8_400_000,
                    started_at: Some(Utc::now()),
                },
            ],
        };

        self.rules = vec![
            ("DOMAIN-SUFFIX", "github.com", "节点选择"),
            ("DOMAIN-SUFFIX", "githubusercontent.com", "节点选择"),
            ("DOMAIN-KEYWORD", "youtube", "流媒体"),
            ("DOMAIN-SUFFIX", "netflix.com", "流媒体"),
            ("DOMAIN-SUFFIX", "openai.com", "AI 服务"),
            ("DOMAIN-SUFFIX", "anthropic.com", "AI 服务"),
            ("RULE-SET", "private", "DIRECT"),
            ("RULE-SET", "cn-domain", "DIRECT"),
            ("GEOIP", "CN", "DIRECT"),
            ("RULE-SET", "streaming", "流媒体"),
            ("PROCESS-NAME", "Discord.exe", "节点选择"),
            ("PROCESS-NAME", "Steam.exe", "游戏专线"),
            ("IP-CIDR", "127.0.0.0/8", "DIRECT"),
            ("IP-CIDR", "10.0.0.0/8", "DIRECT"),
            ("IP-CIDR", "172.16.0.0/12", "DIRECT"),
            ("IP-CIDR", "192.168.0.0/16", "DIRECT"),
            ("MATCH", "", "节点选择"),
        ]
        .into_iter()
        .map(|(t, p, pr)| RuleItem {
            rule_type: t.into(),
            payload: p.into(),
            proxy: pr.into(),
        })
        .collect();

        for msg in [
            "Mihomo Meta v1.19.33 windows/amd64 已启动",
            "mixed listener started at 127.0.0.1:7890",
            "DNS server listening at 127.0.0.1:1053",
            "已应用规则模式，流量将根据分流规则路由",
            "订阅「Aurora · 流媒体」将在 24 小时后自动更新",
        ] {
            self.append_log(LogLevel::Info, msg);
        }
    }

    fn tick_demo_metrics(&mut self) {
        let phase = (self.connected_secs as f64) * 0.45;
        let down = (2_200_000.0 + phase.sin() * 750_000.0 + (phase * 0.3).cos() * 350_000.0)
            .max(120_000.0) as u64;
        let up = (115_000.0 + phase.cos() * 28_000.0).max(12_000.0) as u64;
        self.push_traffic_sample(TrafficSample {
            down_bps: down,
            up_bps: up,
        });
        self.connections.download_total = self.connections.download_total.saturating_add(down);
        self.connections.upload_total = self.connections.upload_total.saturating_add(up);
    }
}

impl Drop for AppState {
    fn drop(&mut self) {
        self.core_operations.begin_lifecycle();
        self.stop_traffic_stream();
    }
}

fn ensure_tun_helper() -> Result<(), String> {
    if token_path().is_file() && ServiceClient::wait_until_available(1200) {
        Ok(())
    } else {
        ServiceInstaller::install()
    }
}

fn infer_core_log_level(line: &str) -> LogLevel {
    let lower = line.to_ascii_lowercase();
    if lower.contains("level=error") || lower.contains("level=fatal") || lower.contains("error:") {
        LogLevel::Error
    } else if lower.contains("level=warning") || lower.contains("level=warn") {
        LogLevel::Warning
    } else if lower.contains("level=debug") || lower.contains("level=trace") {
        LogLevel::Debug
    } else {
        LogLevel::Info
    }
}

fn write_app_log_line(level: LogLevel, msg: &str) {
    let path = AppPaths::log_file();
    if let Ok(meta) = std::fs::metadata(&path)
        && meta.len() >= APP_LOG_ROTATE_BYTES
    {
        let rotated = path.with_file_name("nyan-q.log.1");
        let _ = std::fs::remove_file(&rotated);
        let _ = std::fs::rename(&path, &rotated);
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let ts = Local::now().format("%Y-%m-%d %H:%M:%S");
        let _ = writeln!(file, "{ts} [{}] {msg}", level.as_tag());
    }
}

#[cfg(test)]
mod core_state_tests {
    use super::*;
    use crate::test_support::TestDataDir;
    use gpui_kit::TestAppContext;

    #[gpui_kit::test]
    fn overlapping_node_and_group_tests_measure_each_node_once(cx: &mut TestAppContext) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let _directory = TestDataDir::new();
        let app = cx.new(|cx| AppState::new(false, true, cx));
        let (requests, mut received) = tokio::sync::mpsc::unbounded_channel();
        app.update(cx, |state, cx| {
            let listener = state.rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
            state.settings.controller_port = listener.local_addr().unwrap().port();
            state.rt.spawn(async move {
                while let Ok((socket, _)) = listener.accept().await {
                    let mut socket = BufReader::new(socket);
                    let mut request = String::new();
                    while !request.ends_with("\r\n\r\n") {
                        if socket.read_line(&mut request).await.unwrap() == 0 {
                            break;
                        }
                    }
                    requests.send(request).unwrap();
                    socket.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 12\r\n\r\n{\"delay\":42}").await.unwrap();
                }
            });
            state.core_state = CoreState::Running;
            state.groups.push(ProxyGroup {
                name: "test".into(),
                nodes: ["a", "a", "b"].into_iter().map(|name| ProxyNode {
                    name: name.into(), ..Default::default()
                }).collect(),
                ..Default::default()
            });
            state.test_group_delays("test".into(), cx);
            state.test_single_node_delay("a".into(), cx);
        });
        cx.run_until_parked();
        app.update(cx, |state, _| {
            assert!(!state.testing_group);
            assert!(state.groups[0].nodes.iter().all(|node| node.delay == 42));
        });
        let mut paths = Vec::new();
        while let Ok(request) = received.try_recv() {
            paths.push(request.split('?').next().unwrap().to_owned());
        }
        paths.sort();
        assert_eq!(paths, ["GET /proxies/a/delay", "GET /proxies/b/delay"]);
    }

    #[gpui_kit::test]
    fn unexpected_core_exit_releases_pending_node_tests(cx: &mut TestAppContext) {
        let _directory = TestDataDir::new();
        let app = cx.new(|cx| AppState::new(false, true, cx));
        app.update(cx, |state, _| {
            state.core_state = CoreState::Running;
            state.testing_group = true;
            state.pending_delay_tests.insert("a".into());
            *state.incoming_exit.lock().unwrap() = Some(ProcessExitReason::Crashed("test".into()));
        });
        cx.run_until_parked();
        cx.background_executor.advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        app.update(cx, |state, _| {
            assert_eq!(state.core_state, CoreState::Failed);
            assert!(!state.testing_group);
            assert!(state.pending_delay_tests.is_empty());
        });
    }

    #[gpui_kit::test]
    fn disabling_tun_keeps_the_selected_proxy_mode_during_restart(cx: &mut TestAppContext) {
        let _directory = TestDataDir::new();
        let app = cx.new(|cx| AppState::new(false, true, cx));
        app.update(cx, |state, cx| {
            state.core_state = CoreState::Running;
            state.settings.tun_enabled = true;
            state.settings.system_proxy_enabled = true;
            assert_eq!(state.tray_status(), TrayStatus::Tun);
            state.set_tun_enabled(false, cx);
            assert_eq!(state.core_state, CoreState::Stopping);
            assert!(SettingsStore::default_store().load().system_proxy_enabled);
            assert_eq!(state.tray_status(), TrayStatus::Rule);
            state.settings.mode = "global".into();
            state.core_state = CoreState::Stopped;
            assert_eq!(state.tray_status(), TrayStatus::Global);
            state.settings.mode = "direct".into();
            state.core_state = CoreState::Starting;
            assert_eq!(state.tray_status(), TrayStatus::Direct);
            state.core_state = CoreState::Failed;
            assert_eq!(state.tray_status(), TrayStatus::Default);
        });
    }

    #[gpui_kit::test]
    fn stopping_during_tun_handoff_cancels_proxy_status(cx: &mut TestAppContext) {
        let _directory = TestDataDir::new();
        let app = cx.new(|cx| AppState::new(false, true, cx));
        app.update(cx, |state, cx| {
            state.core_state = CoreState::Running;
            state.settings.tun_enabled = true;
            state.settings.system_proxy_enabled = true;
            state.set_tun_enabled(false, cx);
            assert_eq!(state.tray_status(), TrayStatus::Rule);
            state.stop_core(false, cx);
            assert_eq!(state.tray_status(), TrayStatus::Default);
        });
    }

    #[test]
    fn failed_stop_restores_proxy_at_the_live_port_after_releasing_it() {
        let applied_port = std::cell::Cell::new(Some(7890));
        let error = stop_with_proxy(
            true,
            || {
                assert_eq!(applied_port.replace(None), Some(7890));
                Ok(())
            },
            || {
                assert_eq!(applied_port.get(), None);
                CoreStopOutcome::StillRunning
            },
            || Ok(8891),
            |port| {
                applied_port.set(Some(port));
                Ok(())
            },
        )
        .unwrap_err();

        assert_eq!(error.outcome, Some(CoreStopOutcome::StillRunning));
        assert!(!error.proxy_lost);
        assert_eq!(applied_port.get(), Some(8891));
    }

    #[test]
    fn failed_stop_tracks_lost_proxy_and_aborts_if_original_proxy_cannot_be_restored() {
        let error = stop_with_proxy(
            true,
            || Ok(()),
            || CoreStopOutcome::Unconfirmed,
            || panic!("cannot read an unconfirmed controller"),
            |_| panic!("cannot re-enable the proxy without a live core"),
        )
        .unwrap_err();
        assert_eq!(error.outcome, Some(CoreStopOutcome::Unconfirmed));
        assert!(error.proxy_lost);

        let error = stop_with_proxy(
            true,
            || Ok(()),
            || CoreStopOutcome::StillRunning,
            || Err("cannot read configs".into()),
            |_| panic!("cannot use the configured port as a fallback"),
        )
        .unwrap_err();
        assert_eq!(error.outcome, Some(CoreStopOutcome::StillRunning));
        assert!(error.proxy_lost);
        assert!(error.message.contains("cannot read configs"));

        let error = stop_with_proxy(
            true,
            || Ok(()),
            || CoreStopOutcome::StillRunning,
            || Ok(8891),
            |_| Err("Windows proxy update failed".into()),
        )
        .unwrap_err();
        assert!(error.proxy_lost);
        assert!(error.message.contains("Windows proxy update failed"));

        let error = stop_with_proxy(
            true,
            || Err("registry unavailable".into()),
            || panic!("stopping would leave Windows pointing at a dead proxy"),
            || unreachable!(),
            |_| unreachable!(),
        )
        .unwrap_err();
        assert_eq!(error.outcome, None);
        assert!(error.message.contains("registry unavailable"));
    }

    #[gpui_kit::test]
    fn startup_and_manual_tun_enable_share_one_helper_install(cx: &mut TestAppContext) {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let directory = TestDataDir::new();
        let app = cx.new(|cx| AppState::new(false, true, cx));
        let attempts = Arc::new(AtomicUsize::new(0));
        app.update(cx, |state, cx| {
            state.settings.tun_enabled = true;
            state.settings.core_path = directory.path().join("missing.exe").display().to_string();
            state
                .profiles
                .import_raw_content(
                    "Startup",
                    b"rules:\n  - MATCH,DIRECT\n",
                    ProfileKind::Local,
                    "",
                    0,
                    None,
                )
                .unwrap();
            let startup_attempts = attempts.clone();
            state.start_on_launch_with(
                false,
                move || {
                    startup_attempts.fetch_add(1, Ordering::SeqCst);
                    Err("UAC canceled during startup".to_string())
                },
                cx,
            );

            state.set_tun_enabled_with(false, false, || unreachable!(), cx);
            let manual_attempts = attempts.clone();
            state.set_tun_enabled_with(
                true,
                false,
                move || {
                    manual_attempts.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
                cx,
            );
        });

        cx.run_until_parked();
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
        app.update(cx, |state, _| {
            assert!(!state.settings.tun_enabled);
            assert!(
                state
                    .logs
                    .iter()
                    .any(|entry| entry.message.contains("UAC canceled during startup"))
            );
            assert_eq!(state.core_state, CoreState::Failed);
        });
    }

    #[gpui_kit::test]
    fn repeated_tun_enable_shares_one_helper_install_and_allows_retry(cx: &mut TestAppContext) {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let _directory = TestDataDir::new();
        let app = cx.new(|cx| AppState::new(false, true, cx));
        let attempts = Arc::new(AtomicUsize::new(0));
        app.update(cx, |state, cx| {
            for result in [Err("UAC canceled".to_string()), Ok(())] {
                let attempts = attempts.clone();
                state.set_tun_enabled_with(
                    true,
                    false,
                    move || {
                        attempts.fetch_add(1, Ordering::SeqCst);
                        result
                    },
                    cx,
                );
            }
        });
        cx.run_until_parked();
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
        app.update(cx, |state, _| {
            assert!(!state.settings.tun_enabled);
            assert!(
                state
                    .logs
                    .iter()
                    .any(|entry| entry.message.contains("UAC canceled"))
            );
        });

        app.update(cx, |state, cx| {
            state.set_tun_enabled_with(true, false, || Ok(()), cx);
            state.set_tun_enabled(false, cx);
        });
        cx.run_until_parked();
        app.update(cx, |state, _| assert!(!state.settings.tun_enabled));

        app.update(cx, |state, cx| {
            let attempts = attempts.clone();
            state.set_tun_enabled_with(
                true,
                false,
                move || {
                    attempts.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
                cx,
            );
            state.set_tun_enabled_with(
                true,
                false,
                || panic!("a duplicate request must not run and overwrite a successful retry"),
                cx,
            );
        });
        cx.run_until_parked();
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
        assert!(SettingsStore::default_store().load().tun_enabled);
        app.update(cx, |state, _| assert!(state.settings.tun_enabled));
    }

    #[test]
    fn uncertain_or_confirmed_stop_does_not_restore_a_cached_proxy() {
        for outcome in [CoreStopOutcome::Stopped, CoreStopOutcome::Unconfirmed] {
            restore_proxy_on_failed_stop(
                outcome,
                true,
                || panic!("cannot use a controller after this stop outcome"),
                |_| panic!("Windows proxy must stay released"),
            )
            .unwrap();
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        assert!(
            restore_proxy_on_failed_stop(
                CoreStopOutcome::StillRunning,
                true,
                || read_live_proxy_port(&runtime, async {
                    Ok(serde_json::json!({"mixed-port": 0}))
                }),
                |_| panic!("must not use the saved port when the live lookup fails"),
            )
            .is_err()
        );
        restore_proxy_on_failed_stop(
            CoreStopOutcome::StillRunning,
            true,
            || {
                read_live_proxy_port(&runtime, async {
                    Ok(serde_json::json!({"mixed-port": 8891}))
                })
            },
            |port| {
                assert_eq!(port, 8891);
                Ok(())
            },
        )
        .unwrap();
    }

    #[test]
    fn unavailable_installer_relaunches_the_last_applied_session_with_its_proxy() {
        let directory = tempfile::tempdir().unwrap();
        let saved = CoreSession {
            executable: Some(directory.path().join("mihomo.exe")),
            data_dir: directory.path().to_path_buf(),
            runtime_path: directory.path().join("runtime.yaml"),
            controller_port: 19090,
            secret: "test-secret".into(),
            mixed_port: 17890,
            yaml: "# last accepted runtime configuration\nmode: rule\n".into(),
            mode_override: Some("global".into()),
        };
        std::fs::write(&saved.runtime_path, "# a later rejected config\n").unwrap();
        let mut active = None;
        let install_result = launch_update_or_recover(
            || UpdateChecker::launch_installer(&directory.path().join("unavailable.exe")),
            Some(saved),
            true,
            |session| {
                assert!(session.executable.as_ref().unwrap().ends_with("mihomo.exe"));
                assert_eq!(session.controller_port, 19090);
                assert!(session.yaml.contains("last accepted runtime configuration"));
                assert_eq!(session.mode_override.as_deref(), Some("global"));
                Ok(())
            },
            &mut active,
        );
        let Err(QuitError {
            message,
            recovery: QuitRecovery::Restarting(ready),
        }) = install_result
        else {
            panic!("failed update should recover the previous core");
        };
        assert!(message.contains("未找到安装包"));
        assert_eq!(ready.mixed_port, 17890);
        assert!(ready.restore_proxy);
        assert!(
            active
                .unwrap()
                .yaml
                .contains("last accepted runtime configuration")
        );
    }

    #[test]
    fn remote_rollback_preserves_a_later_local_version_and_recovers_the_matching_remote_version() {
        let directory = tempfile::tempdir().unwrap();
        let mut repository = ScriptRepository::open(directory.path());
        let initial = repository
            .create_script(
                "remote",
                "initial",
                ScriptSourceKind::Remote,
                "",
                "https://example.test/script.js",
                true,
                "",
                "",
            )
            .unwrap();
        let (remote, _) = repository
            .update_content(&initial.id, "remote change", "download", false)
            .unwrap();
        let rollback = ScriptRollback {
            previous_version: initial.current_version().unwrap().id.clone(),
            remote_version: remote.current_version().unwrap().id.clone(),
        };
        repository
            .update_content(&initial.id, "my edit", "save", true)
            .unwrap();
        assert!(!rollback.restore_if_current(&mut repository, &initial.id));
        assert_eq!(repository.read_content(&initial.id).unwrap(), "my edit");

        let (remote_retry, _) = repository
            .update_content(&initial.id, "retry", "download", false)
            .unwrap();
        let rollback = ScriptRollback {
            remote_version: remote_retry.current_version().unwrap().id.clone(),
            ..rollback
        };
        assert!(rollback.restore_if_current(&mut repository, &initial.id));
        assert_eq!(repository.read_content(&initial.id).unwrap(), "initial");
    }

    #[gpui_kit::test]
    fn missing_mihomo_path_cannot_replace_working_settings_or_stop_the_core(
        cx: &mut TestAppContext,
    ) {
        let directory = TestDataDir::new();
        let entity = cx.new(|cx| AppState::new(false, true, cx));
        entity.update(cx, |state, cx| {
            state.core_state = CoreState::Running;
            let applied = state.settings.clone();
            let store = SettingsStore::default_store();
            store.save(&applied).unwrap();

            let mut next = applied.clone();
            next.core_path = directory.path().join("missing.exe").display().to_string();
            assert!(state.update_settings(next, cx).is_err());
            assert_eq!(state.core_state, CoreState::Running);
            assert_eq!(state.settings.core_path, applied.core_path);
            assert_eq!(store.load(), applied);
        });
    }

    #[gpui_kit::test]
    fn selecting_another_profile_retries_the_failed_core(cx: &mut TestAppContext) {
        let directory = TestDataDir::new();
        let entity = cx.new(|cx| AppState::new(false, true, cx));
        entity.update(cx, |state, cx| {
            state.core_state = CoreState::Failed;
            state.settings.core_path = directory.path().join("missing.exe").display().to_string();
            let yaml = b"rules:\n  - MATCH,DIRECT\n";
            let previous = state
                .profiles
                .import_raw_content("Previous", yaml, ProfileKind::Local, "", 0, None)
                .unwrap();
            let other = state
                .profiles
                .import_raw_content("Other", yaml, ProfileKind::Local, "", 0, None)
                .unwrap();
            state.profiles.set_active(&previous.id).unwrap();

            state.activate_profile(other.id.clone(), cx);
            assert_eq!(state.profiles.active_id(), other.id);
            assert!(
                state
                    .logs
                    .iter()
                    .any(|entry| entry.message.contains("未找到 mihomo.exe"))
            );
        });
    }

    #[gpui_kit::test]
    fn controller_changes_invalidate_start_and_mode_changes_keep_the_pending_reload(
        cx: &mut TestAppContext,
    ) {
        let _directory = TestDataDir::new();
        AppPaths::ensure_directories().unwrap();
        let entity = cx.new(|cx| AppState::new(false, true, cx));
        entity.update(cx, |state, cx| {
            state.core_state = CoreState::Starting;
            let old_start = state.core_operations.begin_lifecycle();
            let mut settings = state.settings.clone();
            settings.controller_port = settings.controller_port.saturating_add(1);
            let port = settings.controller_port;
            state.update_settings(settings, cx).unwrap();
            assert_eq!(state.settings.controller_port, port);
            assert_eq!(state.core_state, CoreState::Stopping);
            assert!(!state.core_operations.is_current(old_start));

            state.core_state = CoreState::Running;
            state.schedule_config_reload(cx);
            state.set_mode("global", cx);
            assert!(state.pending_core_update.reload);
            assert!(state.pending_core_update.mode);
            assert_eq!(state.settings.mode, "global");
        });
        drop(entity);
    }

    #[gpui_kit::test]
    fn saving_the_active_yaml_invalidates_an_in_progress_start(cx: &mut TestAppContext) {
        let _directory = TestDataDir::new();
        let entity = cx.new(|cx| AppState::new(false, true, cx));
        entity.update(cx, |state, cx| {
            let active = state
                .profiles
                .import_raw_content(
                    "Active",
                    b"rules: [MATCH,DIRECT]\n",
                    ProfileKind::Local,
                    "",
                    0,
                    None,
                )
                .unwrap();
            state.core_state = CoreState::Starting;
            let old_start = state.core_operations.begin_lifecycle();

            assert!(
                state
                    .save_profile_content(&active.id, "rules: [MATCH,REJECT]\n", cx)
                    .unwrap()
            );
            assert!(!state.core_operations.is_current(old_start));
            assert_eq!(state.core_state, CoreState::Stopping);
        });
        drop(entity);
    }

    #[gpui_kit::test]
    fn deleting_a_failed_active_profile_attempts_to_start_its_replacement(cx: &mut TestAppContext) {
        let directory = TestDataDir::new();
        let entity = cx.new(|cx| AppState::new(false, true, cx));
        entity.update(cx, |state, cx| {
            let yaml = b"rules: [MATCH,DIRECT]\n";
            let fallback = state
                .profiles
                .import_raw_content("Fallback", yaml, ProfileKind::Local, "", 0, None)
                .unwrap();
            let active = state
                .profiles
                .import_raw_content("Active", yaml, ProfileKind::Local, "", 0, None)
                .unwrap();
            state.core_state = CoreState::Failed;
            state.settings.core_path = directory.path().join("missing.exe").display().to_string();

            state.delete_profile(active.id, cx);

            assert_eq!(state.profiles.active_id(), fallback.id);
            assert!(
                state
                    .logs
                    .iter()
                    .any(|entry| entry.message.contains("未找到 mihomo.exe"))
            );
        });
    }

    #[gpui_kit::test]
    fn equal_ports_leave_saved_settings_and_running_core_untouched(cx: &mut TestAppContext) {
        let _directory = TestDataDir::new();
        let entity = cx.new(|cx| AppState::new(false, true, cx));
        entity.update(cx, |state, cx| {
            state.core_state = CoreState::Running;
            let prev = state.settings.clone();
            let store = SettingsStore::default_store();
            store.save(&prev).unwrap();

            let mut next = prev.clone();
            next.mixed_port = 17890;
            next.controller_port = 17890;
            let error = state.update_settings(next, cx).unwrap_err();

            assert!(error.contains("端口不能相同"));
            assert_eq!(state.settings, prev);
            assert_eq!(state.core_state, CoreState::Running);
            assert_eq!(store.load(), prev);
        });
    }

    #[gpui_kit::test]
    fn failed_runtime_override_records_its_console_output_and_error(cx: &mut TestAppContext) {
        for starting in [true, false] {
            let directory = TestDataDir::new();
            let entity = cx.new(|cx| AppState::new(false, true, cx));
            let core_path = directory.path().join("mihomo.exe");
            // The script fails before the executable can be validated or launched.
            std::fs::write(&core_path, []).unwrap();
            let id = entity.update(cx, |state, cx| {
                state.settings.core_path = core_path.display().to_string();
                state.profiles.import_raw_content(
                    "Active", b"rules: [MATCH,DIRECT]\n", ProfileKind::Local, "", 0, None,
                ).unwrap();
                let script = state.scripts.create_script(
                    "Broken override",
                    "function main(config) { console.warn('runtime console output'); throw new Error('runtime test failure'); }",
                    ScriptSourceKind::Local, "", "", false, "", "",
                ).unwrap();
                if starting {
                    state.start_core(cx);
                } else {
                    state.core_state = CoreState::Running;
                    state.pending_core_update.reload = true;
                    let request = state.core_operations.begin_update();
                    state.perform_core_update(request, cx);
                }
                script.id
            });
            cx.run_until_parked();

            let persisted = ScriptRepository::open_default();
            drop(entity);
            let logs = persisted.logs();
            assert!(logs.iter().any(|entry| entry.script_id == id
                && entry.level == ScriptLogLevel::Warning
                && entry.message.contains("runtime console output")));
            assert!(logs.iter().any(|entry| entry.script_id == id
                && entry.level == ScriptLogLevel::Error
                && entry.message.contains("runtime test failure")
                && entry.message.contains("Active")));
        }
    }
}
