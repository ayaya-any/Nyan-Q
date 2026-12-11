use nyanq_core::mihomo_process::{MihomoProcess, ProcessExitReason};
use nyanq_core::service_protocol::{ServiceStatus, service_core_exe_path};
use std::collections::VecDeque;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const MAX_LOG_RING: usize = 500;
const CORE_LOG_ROTATE_BYTES: u64 = 2 * 1024 * 1024;

struct RuntimeState {
    logs: VecDeque<String>,
    log_base: u64,
    last_error: String,
    runtime_dir: Option<PathBuf>,
    start_id: Option<String>,
}

pub struct ServiceRuntime {
    process: MihomoProcess,
    commands: Mutex<()>,
    state: Arc<Mutex<RuntimeState>>,
}

impl Default for ServiceRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl ServiceRuntime {
    pub fn new() -> Self {
        let state = Arc::new(Mutex::new(RuntimeState {
            logs: VecDeque::with_capacity(MAX_LOG_RING),
            log_base: 0,
            last_error: String::new(),
            runtime_dir: None,
            start_id: None,
        }));

        let process = MihomoProcess::new();
        {
            let st_log = state.clone();
            let st_exit = state.clone();
            process.set_callbacks(
                Arc::new(move |line| {
                    if let Ok(mut g) = st_log.lock() {
                        if g.logs.len() >= MAX_LOG_RING {
                            g.logs.pop_front();
                            g.log_base = g.log_base.saturating_add(1);
                        }
                        g.logs.push_back(line.clone());
                        if let Some(ref rt_dir) = g.runtime_dir {
                            write_core_log_line(rt_dir, &line);
                        }
                    }
                }),
                Arc::new(move |reason| {
                    if let ProcessExitReason::Crashed(msg) = reason
                        && let Ok(mut g) = st_exit.lock()
                    {
                        g.last_error = msg;
                    }
                }),
            );
        }

        Self {
            process,
            commands: Mutex::new(()),
            state,
        }
    }

    pub fn start(
        &self,
        config_path_raw: &str,
        data_dir_raw: &str,
        controller_port: u16,
        secret: &str,
        start_id: Option<String>,
    ) -> Result<(), String> {
        let _command = self.commands.lock().map_err(|_| "Helper 内核命令锁异常")?;
        let (canonical_config, canonical_data) =
            validate_start_paths(config_path_raw, data_dir_raw, controller_port)?;

        let core_exe = service_core_exe_path();
        if !core_exe.is_file() {
            return Err(format!("Helper 未找到受信任内核：{}", core_exe.display()));
        }

        if self.process.is_running() && !self.process.stop_and_wait(4000) {
            return Err("未能停止上一个 Mihomo 内核".to_string());
        }

        let rt_dir = canonical_data.join("runtime");
        if rt_dir.exists() && is_reparse_point(&rt_dir) {
            return Err("runtime 目录不允许为符号链接或重解析点".to_string());
        }
        let _ = std::fs::create_dir_all(&rt_dir);
        let core_log = rt_dir.join("core.log");
        let core_log_1 = rt_dir.join("core.log.1");
        if is_reparse_point(&core_log) || is_reparse_point(&core_log_1) {
            return Err("core.log 不允许为符号链接或重解析点".to_string());
        }
        let _ = std::fs::remove_file(&core_log);
        let _ = std::fs::remove_file(&core_log_1);

        if let Ok(mut g) = self.state.lock() {
            g.logs.clear();
            g.log_base = 0;
            g.last_error.clear();
            g.runtime_dir = Some(rt_dir);
        }

        self.process.start_direct(
            &core_exe,
            &canonical_data,
            &canonical_config,
            controller_port,
            secret,
        )?;
        self.state
            .lock()
            .map_err(|_| "Helper 内核状态锁异常")?
            .start_id = start_id;
        Ok(())
    }

    pub fn stop(&self) -> Result<(), String> {
        let _command = self.commands.lock().map_err(|_| "Helper 内核命令锁异常")?;
        self.stop_process()
    }

    fn stop_process(&self) -> Result<(), String> {
        if !self.process.stop_and_wait(5000) {
            return Err("未能确认 Mihomo 内核已停止".to_string());
        }
        if let Ok(mut g) = self.state.lock() {
            g.runtime_dir = None;
            g.start_id = None;
        }
        Ok(())
    }

    pub fn stop_owned(&self, start_id: &str) -> Result<(), String> {
        let _command = self.commands.lock().map_err(|_| "Helper 内核命令锁异常")?;
        let matches = self
            .state
            .lock()
            .map_err(|_| "Helper 内核状态锁异常")?
            .start_id
            .as_deref()
            == Some(start_id);
        if matches {
            self.stop_process()?;
        }
        Ok(())
    }

    pub fn status(&self, since: u64) -> ServiceStatus {
        let running = self.process.is_running();
        let pid = self.process.pid();
        let mem = self.process.working_set_bytes();
        let (logs, next, error, start_id) = match self.state.lock() {
            Ok(g) => {
                let start_idx = if since <= g.log_base {
                    0
                } else {
                    (since - g.log_base) as usize
                };
                let slice: Vec<String> = g.logs.iter().skip(start_idx).cloned().collect();
                let next = g.log_base.saturating_add(g.logs.len() as u64);
                (
                    slice,
                    next,
                    g.last_error.clone(),
                    g.start_id.clone().filter(|_| running),
                )
            }
            Err(_) => (Vec::new(), since, String::new(), None),
        };

        ServiceStatus {
            running,
            pid,
            error,
            memory: mem.unwrap_or(0),
            memory_valid: mem.is_some(),
            logs,
            next,
            tracks_starts: true,
            start_id,
        }
    }
}

#[cfg(test)]
#[test]
fn stopping_a_lost_start_cannot_clear_a_different_helper_instance() {
    let runtime = ServiceRuntime::new();
    runtime.state.lock().unwrap().start_id = Some("second-start".into());

    runtime.stop_owned("first-start").unwrap();
    assert_eq!(
        runtime.state.lock().unwrap().start_id.as_deref(),
        Some("second-start")
    );
    runtime.stop_owned("second-start").unwrap();
    assert!(runtime.state.lock().unwrap().start_id.is_none());
    runtime.stop_owned("second-start").unwrap();
}

pub fn validate_start_paths(
    config_path_raw: &str,
    data_dir_raw: &str,
    controller_port: u16,
) -> Result<(PathBuf, PathBuf), String> {
    if controller_port == 0 {
        return Err("无效的控制器端口".to_string());
    }
    let cfg_trim = config_path_raw.trim();
    let data_trim = data_dir_raw.trim();
    if cfg_trim.is_empty() || data_trim.is_empty() {
        return Err("配置路径或数据目录不能为空".to_string());
    }
    if is_unc_path(cfg_trim) || is_unc_path(data_trim) {
        return Err("安全策略禁止使用 UNC 网络路径".to_string());
    }

    let data_path = PathBuf::from(data_trim);
    let cfg_path = PathBuf::from(cfg_trim);
    if !data_path.is_dir() {
        return Err("数据目录不存在".to_string());
    }
    if is_reparse_point(&data_path) {
        return Err("安全策略禁止数据目录为符号链接或目录联接".to_string());
    }
    if !cfg_path.is_file() {
        return Err("配置文件不存在".to_string());
    }

    // Check extension
    let ext_ok = cfg_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("yaml") || e.eq_ignore_ascii_case("yml"));
    if !ext_ok {
        return Err("配置文件必须以 .yaml 或 .yml 结尾".to_string());
    }

    let canonical_data = strip_verbatim_prefix(
        std::fs::canonicalize(&data_path).map_err(|_| "无法规范化数据目录路径".to_string())?,
    );
    let canonical_cfg = strip_verbatim_prefix(
        std::fs::canonicalize(&cfg_path).map_err(|_| "无法规范化配置文件路径".to_string())?,
    );

    if is_drive_root(&canonical_data) || is_protected_system_dir(&canonical_data) {
        return Err("安全策略禁止在系统目录或磁盘根目录运行".to_string());
    }

    // Check no reparse point on cfg_path walking up to data_path (max 32 levels)
    let mut cur = Some(cfg_path.as_path());
    for _ in 0..32 {
        let Some(p) = cur else {
            break;
        };
        if is_reparse_point(p) {
            return Err("安全策略禁止配置路径包含符号链接或目录联接".to_string());
        }
        if p == data_path.as_path() {
            break;
        }
        cur = p.parent();
    }

    // Ensure canonical_cfg lives strictly under canonical_data (case-insensitive on Windows)
    let data_norm = normalize_path_cmp(&canonical_data);
    let cfg_parent = canonical_cfg
        .parent()
        .ok_or_else(|| "无效的配置文件父目录".to_string())?;
    let parent_norm = normalize_path_cmp(cfg_parent);
    let prefix = format!("{data_norm}/");
    if parent_norm != data_norm && !parent_norm.starts_with(&prefix) {
        return Err("安全策略要求配置文件必须位于数据目录之内".to_string());
    }

    Ok((canonical_cfg, canonical_data))
}

fn is_unc_path(raw: &str) -> bool {
    raw.starts_with(r"\\") || raw.starts_with("//")
}

fn strip_verbatim_prefix(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        p
    }
}

fn is_drive_root(p: &Path) -> bool {
    p.parent().is_none()
}

fn normalize_path_cmp(p: &Path) -> String {
    p.to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

fn is_protected_system_dir(p: &Path) -> bool {
    let target = normalize_path_cmp(p);
    for var in ["SystemRoot", "WINDIR", "ProgramFiles", "ProgramFiles(x86)"] {
        if let Ok(val) = std::env::var(var)
            && !val.trim().is_empty()
        {
            let prot = normalize_path_cmp(Path::new(val.trim()));
            if target == prot || target.starts_with(&format!("{prot}/")) {
                return true;
            }
        }
    }
    false
}

#[cfg(windows)]
pub fn is_reparse_point(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, GetFileAttributesW, INVALID_FILE_ATTRIBUTES,
    };
    let w: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let attrs = unsafe { GetFileAttributesW(w.as_ptr()) };
    attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

#[cfg(not(windows))]
pub fn is_reparse_point(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

fn write_core_log_line(runtime_dir: &Path, line: &str) {
    if is_reparse_point(runtime_dir) {
        return;
    }
    let log_path = runtime_dir.join("core.log");
    let rotated = runtime_dir.join("core.log.1");
    if is_reparse_point(&log_path) || is_reparse_point(&rotated) {
        return;
    }
    if let Ok(meta) = std::fs::metadata(&log_path)
        && meta.len() >= CORE_LOG_ROTATE_BYTES
    {
        let _ = std::fs::remove_file(&rotated);
        let _ = std::fs::rename(&log_path, &rotated);
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&log_path) {
        let _ = writeln!(file, "{line}");
        let _ = file.flush();
    }
}
