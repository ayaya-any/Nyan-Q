use crate::service_protocol::{ServiceClient, ServiceStatus};
use regex::Regex;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub fn strip_ansi(line: &str) -> String {
    static ANSI_RE: OnceLock<Regex> = OnceLock::new();
    let re =
        ANSI_RE.get_or_init(|| Regex::new(r"\x1B\[[0-9;?]*[ -/]*[@-~]").expect("valid ANSI regex"));
    re.replace_all(line, "").into_owned()
}

/// Callback invoked for each stripped stdout/stderr line from Mihomo.
pub type LogCallback = Arc<dyn Fn(String) + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessExitReason {
    Normal(i32),
    Crashed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KernelHandleState {
    Running,
    Exited,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreStopOutcome {
    Stopped,
    StillRunning,
    Unconfirmed,
}

/// Manages Mihomo in either direct child-process mode (with Windows Job Object & graceful CTRL_BREAK)
/// or privileged Helper Service mode (with disconnect backoff & independent controller/PID verification).
pub struct MihomoProcess {
    inner: Arc<Mutex<Inner>>,
    running: Arc<AtomicBool>,
    service_mode: Arc<AtomicBool>,
    pid: Arc<AtomicU32>,
    service_memory: Arc<AtomicU64>,
    service_memory_valid: Arc<AtomicBool>,
    stopping: Arc<AtomicBool>,
}

struct Inner {
    child: Option<Child>,
    #[cfg(windows)]
    job_handle: isize,
    #[cfg(windows)]
    watched_service_pid_handle: isize,
    service_log_seq: u64,
    service_failures: u32,
    service_last_warn: Option<Instant>,
    helper_reported_stopped: bool,
    service_run: Option<ServiceRun>,
    controller_port: u16,
    secret: String,
    log_cb: Option<LogCallback>,
    exit_cb: Option<Arc<dyn Fn(ProcessExitReason) + Send + Sync>>,
}

#[derive(Clone)]
enum ServiceRun {
    Tracked(String),
    Legacy {
        previous_pid: u32,
        acknowledged: bool,
    },
}

#[derive(Debug, PartialEq, Eq)]
enum StartObservation {
    Owned,
    Absent,
    Unverified,
}

impl ServiceRun {
    fn observe(
        &self,
        status: &ServiceStatus,
        verify_controller: impl FnOnce() -> bool,
    ) -> StartObservation {
        if !status.running {
            return StartObservation::Absent;
        }
        match self {
            Self::Tracked(id) if status.start_id.as_ref() == Some(id) => StartObservation::Owned,
            Self::Tracked(_) => StartObservation::Absent,
            Self::Legacy { previous_pid, .. } if status.pid != 0 && status.pid == *previous_pid => {
                StartObservation::Absent
            }
            Self::Legacy { .. } if status.pid != 0 && verify_controller() => {
                StartObservation::Owned
            }
            Self::Legacy { .. } => StartObservation::Unverified,
        }
    }

    fn confirm_stop(
        &self,
        response: Result<(), String>,
        status: impl FnOnce() -> Result<ServiceStatus, String>,
        process_state: impl FnOnce() -> KernelHandleState,
        controller_alive: impl FnOnce() -> bool,
    ) -> CoreStopOutcome {
        if response.is_ok() {
            return CoreStopOutcome::Stopped;
        }
        match status() {
            Ok(status) if !status.running => CoreStopOutcome::Stopped,
            Ok(status) if status.tracks_starts && matches!(self, Self::Tracked(_)) => {
                match self.observe(&status, || false) {
                    StartObservation::Absent => CoreStopOutcome::Stopped,
                    StartObservation::Owned if controller_alive() => CoreStopOutcome::StillRunning,
                    _ => CoreStopOutcome::Unconfirmed,
                }
            }
            Ok(status) if matches!(self, Self::Legacy { .. }) => {
                match self.observe(&status, controller_alive) {
                    StartObservation::Owned => CoreStopOutcome::StillRunning,
                    _ => CoreStopOutcome::Unconfirmed,
                }
            }
            _ if process_state() == KernelHandleState::Exited => CoreStopOutcome::Stopped,
            _ => CoreStopOutcome::Unconfirmed,
        }
    }
}

impl Default for MihomoProcess {
    fn default() -> Self {
        Self::new()
    }
}

impl MihomoProcess {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                child: None,
                #[cfg(windows)]
                job_handle: create_kill_on_close_job(),
                #[cfg(windows)]
                watched_service_pid_handle: 0,
                service_log_seq: 0,
                service_failures: 0,
                service_last_warn: None,
                helper_reported_stopped: false,
                service_run: None,
                controller_port: 9090,
                secret: String::new(),
                log_cb: None,
                exit_cb: None,
            })),
            running: Arc::new(AtomicBool::new(false)),
            service_mode: Arc::new(AtomicBool::new(false)),
            pid: Arc::new(AtomicU32::new(0)),
            service_memory: Arc::new(AtomicU64::new(0)),
            service_memory_valid: Arc::new(AtomicBool::new(false)),
            stopping: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn set_callbacks(
        &self,
        on_log: LogCallback,
        on_exit: Arc<dyn Fn(ProcessExitReason) + Send + Sync>,
    ) {
        if let Ok(mut g) = self.inner.lock() {
            g.log_cb = Some(on_log);
            g.exit_cb = Some(on_exit);
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn is_service_mode(&self) -> bool {
        self.service_mode.load(Ordering::SeqCst)
    }

    pub fn has_pending_service_start(&self) -> bool {
        !self.is_running()
            && self
                .inner
                .lock()
                .is_ok_and(|state| state.service_run.is_some())
    }

    pub fn pid(&self) -> u32 {
        self.pid.load(Ordering::SeqCst)
    }

    pub fn working_set_bytes(&self) -> Option<u64> {
        if !self.is_running() {
            return None;
        }
        if self.is_service_mode() {
            if self.service_memory_valid.load(Ordering::SeqCst) {
                return Some(self.service_memory.load(Ordering::SeqCst));
            }
            return None;
        }
        let pid = self.pid();
        if pid == 0 {
            return None;
        }
        process_working_set_bytes(pid)
    }

    pub fn start_direct(
        &self,
        core_path: &Path,
        data_dir: &Path,
        config_path: &Path,
        controller_port: u16,
        secret: &str,
    ) -> Result<u32, String> {
        if !self.stop_and_wait(3000) {
            return Err("未能确认旧的 Mihomo 内核已停止".to_string());
        }
        self.stopping.store(false, Ordering::SeqCst);

        let mut cmd = Command::new(core_path);
        cmd.current_dir(data_dir)
            .arg("-d")
            .arg(data_dir)
            .arg("-f")
            .arg(config_path)
            .arg("-ext-ctl")
            .arg(format!("127.0.0.1:{controller_port}"))
            .arg("-secret")
            .arg(secret)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        configure_windows_spawn(&mut cmd);

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("无法启动 Mihomo 内核（{}）：{e}", core_path.display()))?;

        let pid = child.id();
        #[cfg(windows)]
        let exit_handle = {
            use std::os::windows::io::AsHandle;
            child.as_handle().try_clone_to_owned().ok()
        };
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let (log_cb, exit_cb) = {
            let mut g = self
                .inner
                .lock()
                .map_err(|_| "Mihomo 进程锁异常".to_string())?;
            #[cfg(windows)]
            {
                assign_child_to_job(g.job_handle, &child);
            }
            g.controller_port = controller_port;
            g.secret = secret.to_string();
            g.child = Some(child);
            self.service_mode.store(false, Ordering::SeqCst);
            self.pid.store(pid, Ordering::SeqCst);
            self.running.store(true, Ordering::SeqCst);
            (g.log_cb.clone(), g.exit_cb.clone())
        };

        if let Some(out) = stdout {
            let cb = log_cb.clone();
            std::thread::Builder::new()
                .name("mihomo-stdout".into())
                .spawn(move || pump_reader(out, cb))
                .ok();
        }
        if let Some(err) = stderr {
            let cb = log_cb.clone();
            std::thread::Builder::new()
                .name("mihomo-stderr".into())
                .spawn(move || pump_reader(err, cb))
                .ok();
        }

        // Watch process exit asynchronously
        let running_flag = self.running.clone();
        let pid_atomic = self.pid.clone();
        let inner = Arc::downgrade(&self.inner);
        std::thread::Builder::new()
            .name("mihomo-exit-watcher".into())
            .spawn(move || {
                // Wait outside the mutex so stop_and_confirm can take the child.
                #[cfg(windows)]
                if let Some(handle) = exit_handle {
                    use std::os::windows::io::AsRawHandle;
                    use windows_sys::Win32::System::Threading::{INFINITE, WaitForSingleObject};
                    unsafe { WaitForSingleObject(handle.as_raw_handle(), INFINITE) };
                }
                loop {
                    {
                        let Some(inner) = inner.upgrade() else {
                            break;
                        };
                        let Ok(mut state) = inner.lock() else {
                            break;
                        };
                        let Some(child) = state.child.as_mut().filter(|child| child.id() == pid)
                        else {
                            break;
                        };
                        match child.try_wait() {
                            Ok(None) => {}
                            Ok(Some(_)) => {
                                state.child.take();
                                pid_atomic.store(0, Ordering::SeqCst);
                                running_flag.store(false, Ordering::SeqCst);
                                drop(state);
                                if let Some(cb) = exit_cb {
                                    cb(ProcessExitReason::Crashed(
                                        "Mihomo 内核进程意外退出".into(),
                                    ));
                                }
                                break;
                            }
                            Err(_) => break,
                        }
                    }
                    // Fallback if the OS handle could not be duplicated or waited on.
                    std::thread::sleep(Duration::from_millis(100));
                }
            })
            .ok();

        Ok(pid)
    }

    pub fn start_via_service(
        &self,
        data_dir: &Path,
        config_path: &Path,
        controller_port: u16,
        secret: &str,
    ) -> Result<(), String> {
        if !self.stop_and_wait(3000) {
            return Err("未能确认旧的 Mihomo 内核已停止".to_string());
        }
        self.stopping.store(false, Ordering::SeqCst);

        let before = ServiceClient::status(0)?;
        let service_run = if before.tracks_starts {
            ServiceRun::Tracked(uuid::Uuid::new_v4().simple().to_string())
        } else {
            ServiceRun::Legacy {
                previous_pid: before.pid,
                acknowledged: false,
            }
        };

        {
            let mut g = self
                .inner
                .lock()
                .map_err(|_| "Mihomo 进程锁异常".to_string())?;
            g.service_log_seq = 0;
            g.service_failures = 0;
            g.service_last_warn = None;
            g.helper_reported_stopped = false;
            g.service_run = Some(service_run.clone());
            g.controller_port = controller_port;
            g.secret = secret.to_string();
            #[cfg(windows)]
            close_handle_if_valid(&mut g.watched_service_pid_handle);
        }

        self.service_mode.store(true, Ordering::SeqCst);
        self.pid.store(0, Ordering::SeqCst);
        self.service_memory.store(0, Ordering::SeqCst);
        self.service_memory_valid.store(false, Ordering::SeqCst);

        let start_id = match &service_run {
            ServiceRun::Tracked(id) => Some(id.as_str()),
            ServiceRun::Legacy { .. } => None,
        };
        match ServiceClient::start_instance(
            config_path,
            data_dir,
            controller_port,
            secret,
            start_id,
        ) {
            Ok(()) => {}
            Err(error) => {
                match ServiceClient::status(0).map(|status| {
                    service_run.observe(&status, || {
                        !secret.is_empty() && probe_controller_sync(controller_port, secret)
                    })
                }) {
                    Ok(StartObservation::Owned) => {}
                    Ok(StartObservation::Absent) => {
                        self.clear_service_run();
                        return Err(error);
                    }
                    _ => {
                        return Err(format!(
                            "{error}。Helper 启动结果待确认，将继续检查并清理本次实例"
                        ));
                    }
                }
            }
        }
        if let Ok(mut g) = self.inner.lock()
            && let Some(ServiceRun::Legacy { acknowledged, .. }) = &mut g.service_run
        {
            *acknowledged = true;
        }
        self.running.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Performs one Helper service poll tick. Returns recommended delay in ms before next poll.
    pub fn poll_service_tick(&self) -> u64 {
        if self.has_pending_service_start() {
            self.stop_and_wait(4000);
            return 1000;
        }
        if !self.is_running() || !self.is_service_mode() {
            return 1000;
        }
        let (since, port, secret, log_cb, exit_cb, service_run) = {
            let Ok(g) = self.inner.lock() else {
                return 1000;
            };
            (
                g.service_log_seq,
                g.controller_port,
                g.secret.clone(),
                g.log_cb.clone(),
                g.exit_cb.clone(),
                g.service_run.clone(),
            )
        };

        match ServiceClient::status(since) {
            Ok(status) => {
                if let Some(ServiceRun::Tracked(id)) = service_run
                    && status.running
                    && status.start_id.as_ref() != Some(&id)
                {
                    self.clear_service_run();
                    if let Some(cb) = exit_cb {
                        cb(ProcessExitReason::Crashed(
                            "Helper 已切换到另一个 Mihomo 实例".to_string(),
                        ));
                    }
                    return 1000;
                }
                let mut prev_failures = 0;
                {
                    if let Ok(mut g) = self.inner.lock() {
                        prev_failures = g.service_failures;
                        g.service_failures = 0;
                        g.service_log_seq = status.next;
                        g.helper_reported_stopped = !status.running;
                        if status.pid > 0 && self.pid.load(Ordering::SeqCst) != status.pid {
                            self.pid.store(status.pid, Ordering::SeqCst);
                            #[cfg(windows)]
                            {
                                close_handle_if_valid(&mut g.watched_service_pid_handle);
                                g.watched_service_pid_handle = open_sync_handle(status.pid);
                            }
                        }
                    }
                }
                if prev_failures > 0
                    && let Some(ref cb) = log_cb
                {
                    cb(format!(
                        "Helper 通信已恢复（此前连续失败 {prev_failures} 次）"
                    ));
                }
                if let Some(ref cb) = log_cb {
                    for line in status.logs {
                        cb(strip_ansi(&line));
                    }
                }
                self.service_memory.store(status.memory, Ordering::SeqCst);
                self.service_memory_valid
                    .store(status.memory_valid, Ordering::SeqCst);

                if !status.running && !self.stopping.load(Ordering::SeqCst) {
                    // Verify independently before treating as crashed
                    if self.verify_service_kernel_dead(port, &secret) {
                        self.running.store(false, Ordering::SeqCst);
                        self.pid.store(0, Ordering::SeqCst);
                        if let Some(cb) = exit_cb {
                            let msg = if status.error.is_empty() {
                                "Helper 托管的 Mihomo 内核已退出".to_string()
                            } else {
                                status.error
                            };
                            cb(ProcessExitReason::Crashed(msg));
                        }
                    }
                }
                1000
            }
            Err(err) => {
                self.service_memory_valid.store(false, Ordering::SeqCst);
                let (failures, should_warn) = {
                    let Ok(mut g) = self.inner.lock() else {
                        return 2000;
                    };
                    g.service_failures = g.service_failures.saturating_add(1).min(1_000_000);
                    let warn = g
                        .service_last_warn
                        .map(|t| t.elapsed() >= Duration::from_secs(15))
                        .unwrap_or(true);
                    if warn {
                        g.service_last_warn = Some(Instant::now());
                    }
                    (g.service_failures, warn)
                };
                if should_warn && let Some(ref cb) = log_cb {
                    cb(format!("Helper 状态轮询失败：{err}"));
                }

                if !self.stopping.load(Ordering::SeqCst)
                    && self.verify_service_kernel_dead(port, &secret)
                {
                    self.running.store(false, Ordering::SeqCst);
                    self.pid.store(0, Ordering::SeqCst);
                    if let Some(cb) = exit_cb {
                        cb(ProcessExitReason::Crashed(
                            "Helper 失联且内核控制器与进程均已停止".to_string(),
                        ));
                    }
                }
                (1000 * (1 + failures.min(4) as u64)).min(5000)
            }
        }
    }

    fn verify_service_kernel_dead(&self, port: u16, secret: &str) -> bool {
        let controller_alive = probe_controller_sync(port, secret);
        if controller_alive {
            return false;
        }
        let (handle_state, helper_stopped) = {
            let Ok(g) = self.inner.lock() else {
                return false;
            };
            #[cfg(windows)]
            let state = check_sync_handle_state(g.watched_service_pid_handle, self.pid());
            #[cfg(not(windows))]
            let state = KernelHandleState::Unknown;
            (state, g.helper_reported_stopped)
        };
        state_means_terminated(controller_alive, handle_state, helper_stopped)
    }

    pub fn stop_and_wait(&self, timeout_ms: u64) -> bool {
        self.stop_and_confirm(timeout_ms) == CoreStopOutcome::Stopped
    }

    pub fn stop_and_confirm(&self, timeout_ms: u64) -> CoreStopOutcome {
        let Ok(state) = self.inner.lock() else {
            return CoreStopOutcome::Unconfirmed;
        };
        let owned_service = state.service_run.clone();
        let port = state.controller_port;
        let secret = state.secret.clone();
        drop(state);
        if !self.is_running() && owned_service.is_none() {
            return CoreStopOutcome::Stopped;
        }
        self.stopping.store(true, Ordering::SeqCst);

        if let Some(instance) = owned_service {
            let result = match &instance {
                ServiceRun::Tracked(id) => ServiceClient::stop_owned(id),
                ServiceRun::Legacy {
                    acknowledged: true, ..
                } => ServiceClient::stop(),
                ServiceRun::Legacy { .. } => ServiceClient::status(0).and_then(|status| {
                    match instance.observe(&status, || {
                        !secret.is_empty() && probe_controller_sync(port, &secret)
                    }) {
                        StartObservation::Owned => ServiceClient::stop(),
                        StartObservation::Absent => Ok(()),
                        StartObservation::Unverified => {
                            Err("旧版 Helper 尚未确认本次启动的实例".into())
                        }
                    }
                }),
            };
            let outcome = instance.confirm_stop(
                result,
                || ServiceClient::status(0),
                || self.service_process_state(),
                || probe_controller_sync(port, &secret),
            );
            if outcome == CoreStopOutcome::Stopped {
                self.clear_service_run();
            }
            self.stopping.store(false, Ordering::SeqCst);
            return outcome;
        }

        let mut child_opt = {
            let Ok(mut g) = self.inner.lock() else {
                self.stopping.store(false, Ordering::SeqCst);
                return CoreStopOutcome::Unconfirmed;
            };
            g.child.take()
        };

        let Some(ref mut child) = child_opt else {
            self.running.store(false, Ordering::SeqCst);
            self.pid.store(0, Ordering::SeqCst);
            return CoreStopOutcome::Stopped;
        };

        let pid = child.id();
        let graceful_sent = send_ctrl_break(pid);
        if !graceful_sent {
            let _ = child.kill();
        }

        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => {
                    self.running.store(false, Ordering::SeqCst);
                    self.pid.store(0, Ordering::SeqCst);
                    return CoreStopOutcome::Stopped;
                }
                Ok(None) => {
                    if Instant::now() >= deadline {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(40));
                }
                Err(_) => break,
            }
        }

        let _ = child.kill();
        let _ = child.wait();
        self.running.store(false, Ordering::SeqCst);
        self.pid.store(0, Ordering::SeqCst);
        CoreStopOutcome::Stopped
    }

    #[cfg(windows)]
    fn service_process_state(&self) -> KernelHandleState {
        self.inner
            .lock()
            .map_or(KernelHandleState::Unknown, |state| {
                check_sync_handle_state(state.watched_service_pid_handle, self.pid())
            })
    }

    #[cfg(not(windows))]
    fn service_process_state(&self) -> KernelHandleState {
        KernelHandleState::Unknown
    }

    fn clear_service_run(&self) {
        if let Ok(mut state) = self.inner.lock() {
            state.service_run = None;
            #[cfg(windows)]
            close_handle_if_valid(&mut state.watched_service_pid_handle);
        }
        self.pid.store(0, Ordering::SeqCst);
        self.service_memory_valid.store(false, Ordering::SeqCst);
        self.running.store(false, Ordering::SeqCst);
    }
}

impl Drop for MihomoProcess {
    fn drop(&mut self) {
        let _ = self.stop_and_wait(2500);
        #[cfg(windows)]
        if let Ok(mut g) = self.inner.lock() {
            close_handle_if_valid(&mut g.watched_service_pid_handle);
            close_handle_if_valid(&mut g.job_handle);
        }
    }
}

pub fn state_means_terminated(
    controller_alive: bool,
    handle_state: KernelHandleState,
    helper_reported_stopped: bool,
) -> bool {
    !controller_alive
        && (handle_state == KernelHandleState::Exited
            || (helper_reported_stopped && handle_state != KernelHandleState::Running))
}

fn pump_reader<R: std::io::Read>(reader: R, cb: Option<LogCallback>) {
    let buf = BufReader::new(reader);
    for line in buf.lines().map_while(Result::ok) {
        let cleaned = strip_ansi(&line);
        if !cleaned.trim().is_empty()
            && let Some(ref f) = cb
        {
            f(cleaned);
        }
    }
}

fn probe_controller_sync(port: u16, secret: &str) -> bool {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(1500)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(1500)));
    let req = format!(
        "GET /version HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {secret}\r\nConnection: close\r\n\r\n"
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut resp = String::new();
    let _ = stream.read_to_string(&mut resp);
    if !resp.starts_with("HTTP/1.1 200") && !resp.starts_with("HTTP/1.0 200") {
        return false;
    }
    if let Some((_, body)) = resp.split_once("\r\n\r\n")
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(body.trim())
    {
        return val
            .get("version")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.is_empty());
    }
    false
}

pub fn current_process_working_set_bytes() -> u64 {
    process_working_set_bytes(std::process::id()).unwrap_or(0)
}

#[cfg(windows)]
pub fn process_working_set_bytes(pid: u32) -> Option<u64> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
    };

    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, 0, pid);
        let handle = if handle.is_null() {
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid)
        } else {
            handle
        };
        if handle.is_null() {
            return None;
        }
        let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let ok = K32GetProcessMemoryInfo(handle, &mut counters, counters.cb);
        CloseHandle(handle);
        if ok != 0 {
            Some(counters.WorkingSetSize as u64)
        } else {
            None
        }
    }
}

#[cfg(not(windows))]
pub fn process_working_set_bytes(_pid: u32) -> Option<u64> {
    None
}

#[cfg(windows)]
fn configure_windows_spawn(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW};
    // Always run Mihomo without a console window; keep its own process group so
    // CTRL_BREAK_EVENT shutdown stays isolated when no parent console is attached.
    cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
}

#[cfg(windows)]
fn create_kill_on_close_job() -> isize {
    use windows_sys::Win32::System::JobObjects::{
        CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return 0;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        job as isize
    }
}

#[cfg(windows)]
fn assign_child_to_job(job: isize, child: &Child) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
    if job == 0 {
        return;
    }
    unsafe {
        AssignProcessToJobObject(job as HANDLE, child.as_raw_handle() as HANDLE);
    }
}

#[cfg(windows)]
fn send_ctrl_break(pid: u32) -> bool {
    use windows_sys::Win32::System::Console::{
        AttachConsole, CTRL_BREAK_EVENT, FreeConsole, GenerateConsoleCtrlEvent, GetConsoleWindow,
        SetConsoleCtrlHandler,
    };
    unsafe {
        // If this process is already attached to a different console, do not detach it;
        // Mihomo runs in its own hidden CREATE_NO_WINDOW console, so fall back to kill.
        if !GetConsoleWindow().is_null() {
            return false;
        }
        if AttachConsole(pid) == 0 {
            return false;
        }
        SetConsoleCtrlHandler(None, 1);
        let ok = GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid) != 0;
        std::thread::sleep(Duration::from_millis(20));
        SetConsoleCtrlHandler(None, 0);
        FreeConsole();
        ok
    }
}

#[cfg(not(windows))]
fn send_ctrl_break(_pid: u32) -> bool {
    false
}

#[cfg(windows)]
const PROCESS_SYNCHRONIZE: u32 = 0x0010_0000;

#[cfg(windows)]
fn open_sync_handle(pid: u32) -> isize {
    use windows_sys::Win32::System::Threading::OpenProcess;
    unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) as isize }
}

#[cfg(windows)]
fn check_sync_handle_state(handle: isize, pid: u32) -> KernelHandleState {
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_INVALID_PARAMETER, GetLastError, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject};
    unsafe {
        if handle != 0 {
            return match WaitForSingleObject(handle as HANDLE, 0) {
                WAIT_OBJECT_0 => KernelHandleState::Exited,
                WAIT_TIMEOUT => KernelHandleState::Running,
                _ => KernelHandleState::Unknown,
            };
        }
        if pid == 0 {
            return KernelHandleState::Unknown;
        }
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if h.is_null() {
            if GetLastError() == ERROR_INVALID_PARAMETER {
                return KernelHandleState::Exited;
            }
            return KernelHandleState::Unknown;
        }
        let state = match WaitForSingleObject(h, 0) {
            WAIT_OBJECT_0 => KernelHandleState::Exited,
            WAIT_TIMEOUT => KernelHandleState::Running,
            _ => KernelHandleState::Unknown,
        };
        CloseHandle(h);
        state
    }
}

#[cfg(windows)]
fn close_handle_if_valid(handle: &mut isize) {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    if *handle != 0 {
        unsafe {
            CloseHandle(*handle as HANDLE);
        }
        *handle = 0;
    }
}

pub fn mihomo_config_path_canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod service_run_tests {
    use super::*;

    #[test]
    fn a_lost_start_response_only_adopts_the_matching_service_instance() {
        let request = ServiceRun::Tracked("this-start".to_string());
        let mut status = ServiceStatus {
            running: true,
            pid: 42,
            start_id: Some("other-start".into()),
            ..Default::default()
        };
        assert_eq!(
            request.observe(&status, || panic!("tracked starts use the Helper identity")),
            StartObservation::Absent
        );
        status.start_id = Some("this-start".into());
        assert_eq!(
            request.observe(&status, || panic!("tracked starts use the Helper identity")),
            StartObservation::Owned
        );
        status.running = false;
        assert_eq!(request.observe(&status, || false), StartObservation::Absent);
    }

    #[test]
    fn a_legacy_helper_requires_a_new_pid_and_the_expected_controller() {
        let request = ServiceRun::Legacy {
            previous_pid: 21,
            acknowledged: false,
        };
        let mut status = ServiceStatus {
            running: true,
            pid: 21,
            ..Default::default()
        };
        assert_eq!(request.observe(&status, || true), StartObservation::Absent);
        status.pid = 42;
        assert_eq!(
            request.observe(&status, || false),
            StartObservation::Unverified
        );
        assert_eq!(request.observe(&status, || true), StartObservation::Owned);
    }

    #[test]
    fn lost_stop_response_is_recovered_from_the_helpers_current_instance() {
        let run = ServiceRun::Tracked("start-a".into());
        let after_stop = ServiceStatus {
            tracks_starts: true,
            ..Default::default()
        };
        let lost = || Err("read timed out".into());
        assert_eq!(
            run.confirm_stop(
                lost(),
                || Ok(after_stop),
                || panic!("Helper confirmed stop"),
                || panic!("stopped core has no controller")
            ),
            CoreStopOutcome::Stopped,
        );

        let foreign = ServiceStatus {
            running: true,
            tracks_starts: true,
            start_id: Some("start-b".into()),
            ..Default::default()
        };
        assert_eq!(
            run.confirm_stop(
                lost(),
                || Ok(foreign),
                || KernelHandleState::Unknown,
                || panic!("foreign controller must not be accepted")
            ),
            CoreStopOutcome::Stopped,
        );

        let owned = ServiceStatus {
            running: true,
            tracks_starts: true,
            start_id: Some("start-a".into()),
            ..Default::default()
        };
        assert_eq!(
            run.confirm_stop(
                lost(),
                || Ok(owned.clone()),
                || KernelHandleState::Unknown,
                || false
            ),
            CoreStopOutcome::Unconfirmed
        );
        assert_eq!(
            run.confirm_stop(lost(), || Ok(owned), || KernelHandleState::Unknown, || true),
            CoreStopOutcome::StillRunning
        );
    }

    #[test]
    fn an_unreachable_helper_never_reuses_cached_liveness_after_stop() {
        let run = ServiceRun::Tracked("start-a".into());
        assert_eq!(
            run.confirm_stop(
                Err("stop response lost".into()),
                || Err("status unavailable".into()),
                || KernelHandleState::Running,
                || true
            ),
            CoreStopOutcome::Unconfirmed,
        );
        assert_eq!(
            run.confirm_stop(
                Err("stop response lost".into()),
                || Err("status unavailable".into()),
                || KernelHandleState::Exited,
                || false
            ),
            CoreStopOutcome::Stopped,
        );
    }
}
