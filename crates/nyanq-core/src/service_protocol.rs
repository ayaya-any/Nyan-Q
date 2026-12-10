use crate::paths::AppPaths;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const SERVICE_NAME: &str = "NyanQHelperService";
pub const SERVICE_DISPLAY_NAME: &str = "Nyan-Q Helper";
pub const SERVICE_DESCRIPTION: &str = "Nyan-Q TUN/Core privileged helper";
pub const DEFAULT_PIPE_NAME: &str = "nyanq-service";
pub const PROTOCOL_VERSION: u32 = 1;
pub const MAX_REQUEST_BYTES: usize = 64 * 1024;
pub const CLIENT_TIMEOUT_MS: u64 = 5_000;

static CACHED_TOKEN: Mutex<Option<String>> = Mutex::new(None);
static PIPE_NAME_OVERRIDE: Mutex<Option<String>> = Mutex::new(None);

pub fn set_pipe_name_override(name: Option<String>) {
    if let Ok(mut g) = PIPE_NAME_OVERRIDE.lock() {
        *g = name;
    }
}

pub fn pipe_name() -> String {
    if let Ok(g) = PIPE_NAME_OVERRIDE.lock()
        && let Some(ref custom) = *g
    {
        return custom.clone();
    }
    DEFAULT_PIPE_NAME.to_string()
}

pub fn full_pipe_path() -> String {
    format!(r"\\.\pipe\{}", pipe_name())
}

pub fn install_dir() -> PathBuf {
    if let Ok(env_dir) = std::env::var("NYANQ_SERVICE_DIR")
        && !env_dir.trim().is_empty()
    {
        return PathBuf::from(env_dir.trim());
    }
    if let Ok(program_data) = std::env::var("ProgramData")
        && !program_data.trim().is_empty()
    {
        return PathBuf::from(program_data).join("Nyan-Q");
    }
    AppPaths::data_dir()
}

pub fn token_path() -> PathBuf {
    install_dir().join("service.token")
}

pub fn service_exe_path() -> PathBuf {
    install_dir().join("nyanq-service.exe")
}

pub fn service_core_dir() -> PathBuf {
    install_dir().join("core")
}

pub fn service_core_exe_path() -> PathBuf {
    service_core_dir().join("mihomo.exe")
}

pub fn service_wintun_path() -> PathBuf {
    service_core_dir().join("wintun.dll")
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn is_valid_token(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "lowercase")]
pub enum ServiceRequest {
    Ping {
        token: String,
    },
    Start {
        config: String,
        data: String,
        #[serde(rename = "controllerPort")]
        controller_port: u16,
        secret: String,
        #[serde(rename = "startId", default, skip_serializing_if = "Option::is_none")]
        start_id: Option<String>,
        token: String,
    },
    Stop {
        token: String,
    },
    #[serde(rename = "stopOwned")]
    StopOwned {
        #[serde(rename = "startId")]
        start_id: String,
        token: String,
    },
    Status {
        since: u64,
        token: String,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ServiceStatus {
    pub running: bool,
    pub pid: u32,
    pub error: String,
    pub memory: u64,
    pub memory_valid: bool,
    pub logs: Vec<String>,
    pub next: u64,
    #[serde(default)]
    pub tracks_starts: bool,
    #[serde(default)]
    pub start_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceResponse {
    pub protocol: u32,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<u64>,
    #[serde(
        rename = "memoryValid",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub memory_valid: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logs: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<u64>,
    #[serde(
        rename = "tracksStarts",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub tracks_starts: Option<bool>,
    #[serde(rename = "startId", default, skip_serializing_if = "Option::is_none")]
    pub start_id: Option<String>,
}

impl ServiceResponse {
    pub fn ok_empty() -> Self {
        Self {
            protocol: PROTOCOL_VERSION,
            ok: true,
            error: None,
            version: None,
            running: None,
            pid: None,
            memory: None,
            memory_valid: None,
            logs: None,
            next: None,
            tracks_starts: None,
            start_id: None,
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            protocol: PROTOCOL_VERSION,
            ok: false,
            error: Some(msg.into()),
            version: None,
            running: None,
            pid: None,
            memory: None,
            memory_valid: None,
            logs: None,
            next: None,
            tracks_starts: None,
            start_id: None,
        }
    }
}

pub struct ServiceClient;

impl ServiceClient {
    pub fn invalidate_token() {
        if let Ok(mut g) = CACHED_TOKEN.lock() {
            *g = None;
        }
    }

    pub fn read_token() -> Result<String, String> {
        if let Ok(g) = CACHED_TOKEN.lock()
            && let Some(ref tok) = *g
        {
            return Ok(tok.clone());
        }
        let path = token_path();
        let raw = std::fs::read_to_string(&path)
            .map_err(|e| format!("无法读取 Helper 令牌文件（{}）：{e}", path.display()))?;
        let trimmed = raw.trim().to_string();
        if !is_valid_token(&trimmed) {
            return Err("Helper 令牌文件格式无效".to_string());
        }
        if let Ok(mut g) = CACHED_TOKEN.lock() {
            *g = Some(trimmed.clone());
        }
        Ok(trimmed)
    }

    pub fn is_available() -> bool {
        Self::ping().is_ok()
    }

    pub fn wait_until_available(timeout_ms: u64) -> bool {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while let remaining @ 1.. = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
        {
            if Self::request_with_retry("ping", remaining.min(1200) as u64, 2, |token| {
                ServiceRequest::Ping { token }
            })
            .is_ok()
            {
                return true;
            }
            std::thread::sleep(
                Duration::from_millis(150).min(deadline.saturating_duration_since(Instant::now())),
            );
        }
        false
    }

    pub fn ping() -> Result<String, String> {
        let resp =
            Self::request_with_retry("ping", 1200, 2, |token| ServiceRequest::Ping { token })?;
        Ok(resp.version.unwrap_or_default())
    }

    pub fn start(
        config_path: &Path,
        data_dir: &Path,
        controller_port: u16,
        secret: &str,
    ) -> Result<(), String> {
        Self::start_instance(config_path, data_dir, controller_port, secret, None)
    }

    pub(crate) fn start_instance(
        config_path: &Path,
        data_dir: &Path,
        controller_port: u16,
        secret: &str,
        start_id: Option<&str>,
    ) -> Result<(), String> {
        let config = config_path.to_string_lossy().into_owned();
        let data = data_dir.to_string_lossy().into_owned();
        let secret = secret.to_string();
        Self::request_with_retry("start", 5000, 1, |token| ServiceRequest::Start {
            config: config.clone(),
            data: data.clone(),
            controller_port,
            secret: secret.clone(),
            start_id: start_id.map(str::to_owned),
            token,
        })?;
        Ok(())
    }

    pub fn stop() -> Result<(), String> {
        Self::request_with_retry("stop", 7000, 1, |token| ServiceRequest::Stop { token })?;
        Ok(())
    }

    pub(crate) fn stop_owned(start_id: &str) -> Result<(), String> {
        Self::request_with_retry("stopOwned", 7000, 1, |token| ServiceRequest::StopOwned {
            start_id: start_id.to_owned(),
            token,
        })?;
        Ok(())
    }

    pub fn status(since: u64) -> Result<ServiceStatus, String> {
        let resp = Self::request_with_retry("status", 800, 2, |token| ServiceRequest::Status {
            since,
            token,
        })?;
        let Some(running) = resp.running else {
            return Err("Helper 状态响应缺少 running 字段".to_string());
        };
        Ok(ServiceStatus {
            running,
            pid: resp.pid.unwrap_or(0),
            error: resp.error.unwrap_or_default(),
            memory: resp.memory.unwrap_or(0),
            memory_valid: resp.memory_valid.unwrap_or(false),
            logs: resp.logs.unwrap_or_default(),
            next: resp.next.unwrap_or(since),
            tracks_starts: resp.tracks_starts.unwrap_or(false),
            start_id: resp.start_id,
        })
    }

    fn request_with_retry<F>(
        cmd_name: &str,
        total_timeout_ms: u64,
        max_attempts: u32,
        build: F,
    ) -> Result<ServiceResponse, String>
    where
        F: Fn(String) -> ServiceRequest,
    {
        let start = Instant::now();
        let deadline = Duration::from_millis(total_timeout_ms);
        let mut errors = Vec::new();

        for attempt in 1..=max_attempts {
            if attempt > 1 {
                Self::invalidate_token();
            }
            let remaining = deadline.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                errors.push(format!(
                    "Helper 通信超时 [command={cmd_name} stage=connect attempt={attempt}/{max_attempts} elapsedMs={} timeoutMs={total_timeout_ms}]",
                    start.elapsed().as_millis()
                ));
                break;
            }
            let token = match Self::read_token() {
                Ok(t) => t,
                Err(e) => {
                    return Err(format!(
                        "{e} [command={cmd_name} stage=token attempt={attempt}/{max_attempts} elapsedMs={} timeoutMs={total_timeout_ms}]",
                        start.elapsed().as_millis()
                    ));
                }
            };
            let req = build(token);
            let mut payload =
                serde_json::to_vec(&req).map_err(|e| format!("序列化 Helper 请求失败：{e}"))?;
            payload.push(b'\n');

            match send_pipe_roundtrip(&full_pipe_path(), &payload, start + deadline) {
                Ok(line) => {
                    let resp: ServiceResponse = match serde_json::from_slice(&line) {
                        Ok(r) => r,
                        Err(_) => {
                            return Err(format!(
                                "无法解析 Helper 响应 JSON [command={cmd_name} stage=parse attempt={attempt}/{max_attempts} elapsedMs={} timeoutMs={total_timeout_ms} receivedBytes={}]",
                                start.elapsed().as_millis(),
                                line.len()
                            ));
                        }
                    };
                    if resp.protocol != PROTOCOL_VERSION {
                        return Err(format!(
                            "Helper 协议版本不兼容（收到 {}，期望 {}）",
                            resp.protocol, PROTOCOL_VERSION
                        ));
                    }
                    if resp.ok {
                        return Ok(resp);
                    }
                    let err_msg = resp.error.unwrap_or_else(|| "Helper 返回失败".to_string());
                    if err_msg == "未授权" && attempt < max_attempts {
                        errors.push(format!(
                            "{err_msg} [command={cmd_name} stage=response attempt={attempt}/{max_attempts} elapsedMs={} timeoutMs={total_timeout_ms}]",
                            start.elapsed().as_millis()
                        ));
                        continue;
                    }
                    return Err(err_msg);
                }
                Err((stage, detail, pending, received)) => {
                    errors.push(format!(
                        "Helper 通信失败 [command={cmd_name} stage={stage} attempt={attempt}/{max_attempts} elapsedMs={} timeoutMs={total_timeout_ms} pendingBytes={pending} receivedBytes={received} detail={detail}]",
                        start.elapsed().as_millis()
                    ));
                    if attempt < max_attempts {
                        std::thread::sleep(
                            Duration::from_millis(50).min(deadline.saturating_sub(start.elapsed())),
                        );
                    }
                }
            }
        }
        Err(errors.join("；重连后："))
    }
}

#[cfg(windows)]
fn send_pipe_roundtrip(
    pipe_path: &str,
    payload: &[u8],
    deadline: Instant,
) -> Result<Vec<u8>, (&'static str, String, usize, usize)> {
    use std::sync::OnceLock;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::windows::named_pipe::ClientOptions;
    use tokio::runtime::{Builder, Runtime};
    use tokio::time::{Instant as TokioInstant, sleep, timeout_at};
    use windows_sys::Win32::Foundation::{
        ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY,
    };

    static PIPE_RUNTIME: OnceLock<Result<Runtime, String>> = OnceLock::new();
    let pending = payload.len();
    let runtime = PIPE_RUNTIME
        .get_or_init(|| {
            Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(|e| ("connect", e.clone(), pending, 0))?;
    let path = pipe_path.to_owned();
    let payload = payload.to_vec();
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    runtime.spawn(async move {
        let roundtrip = async {
            let deadline = TokioInstant::from_std(deadline);
            let mut pipe = timeout_at(deadline, async {
                loop {
                    match ClientOptions::new().open(&path) {
                        Ok(pipe) => return Ok(pipe),
                        Err(e)
                            if matches!(
                                e.raw_os_error().map(|code| code as u32),
                                Some(ERROR_FILE_NOT_FOUND | ERROR_PIPE_BUSY)
                            ) =>
                        {
                            sleep(Duration::from_millis(25)).await;
                        }
                        Err(e) => return Err(e),
                    }
                }
            })
            .await
            .map_err(|_| ("connect", "timeout".to_string(), pending, 0))?
            .map_err(|e| ("connect", e.to_string(), pending, 0))?;

            timeout_at(deadline, pipe.write_all(&payload))
                .await
                .map_err(|_| ("write", "timeout".to_string(), pending, 0))?
                .map_err(|e| ("write", e.to_string(), pending, 0))?;

            const MAX_RESPONSE_BYTES: usize = MAX_REQUEST_BYTES * 8;
            let mut response = Vec::with_capacity(512);
            let mut reader = BufReader::new(pipe.take((MAX_RESPONSE_BYTES + 1) as u64));
            let read = timeout_at(deadline, reader.read_until(b'\n', &mut response))
                .await
                .map_err(|_| ("read", "timeout".to_string(), 0, response.len()))?;
            if let Err(e) = read
                && (response.is_empty() || e.raw_os_error() != Some(ERROR_BROKEN_PIPE as i32))
            {
                return Err(("read", e.to_string(), 0, response.len()));
            }
            if response.last() == Some(&b'\n') {
                response.pop();
            }
            if response.len() > MAX_RESPONSE_BYTES {
                return Err(("read", "response too large".to_string(), 0, response.len()));
            }
            if response.is_empty() {
                return Err(("read", "empty response".to_string(), 0, 0));
            }
            Ok(response)
        };
        let _ = send.send(roundtrip.await);
    });
    receive
        .recv()
        .map_err(|e| ("io", e.to_string(), pending, 0))?
}

#[cfg(not(windows))]
fn send_pipe_roundtrip(
    _pipe_path: &str,
    payload: &[u8],
    _deadline: Instant,
) -> Result<Vec<u8>, (&'static str, String, usize, usize)> {
    Err((
        "connect",
        "unsupported platform".to_string(),
        payload.len(),
        0,
    ))
}

#[cfg(all(test, windows))]
#[test]
fn pipe_client_times_out_when_connected_peer_never_replies() {
    use tokio::io::AsyncReadExt;
    use tokio::net::windows::named_pipe::ServerOptions;

    let path = format!(r"\\.\pipe\NyanQ-client-test-{}", uuid::Uuid::new_v4());
    let (ready, listening) = std::sync::mpsc::channel();
    let (release, finish) = tokio::sync::oneshot::channel();
    let worker = std::thread::spawn({
        let path = path.clone();
        move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    let mut pipe = ServerOptions::new().create(&path).unwrap();
                    ready.send(()).unwrap();
                    pipe.connect().await.unwrap();
                    let mut frame = [0u8; 5];
                    pipe.read_exact(&mut frame).await.unwrap();
                    assert_eq!(&frame, b"ping\n");
                    let _ = tokio::time::timeout(Duration::from_secs(3), finish).await;
                });
        }
    });
    listening.recv_timeout(Duration::from_secs(3)).unwrap();
    let started = Instant::now();
    let response = send_pipe_roundtrip(&path, b"ping\n", started + Duration::from_millis(350));
    let elapsed = started.elapsed();
    let _ = release.send(());
    worker.join().unwrap();
    assert!(
        matches!(response, Err(("read", ref detail, 0, 0)) if detail == "timeout"),
        "{response:?}"
    );
    assert!(elapsed < Duration::from_secs(2), "{elapsed:?}");
}

pub struct ServiceInstaller;

impl ServiceInstaller {
    pub fn install() -> Result<(), String> {
        #[cfg(windows)]
        {
            let source_exe = AppPaths::exe_dir().join("nyanq-service.exe");
            if !source_exe.is_file() {
                return Err(format!("未找到 Helper 服务程序：{}", source_exe.display()));
            }
            let sid = current_user_sid()?;
            let token = generate_token();
            let temp_token = std::env::temp_dir()
                .join(format!("nyanq-service-token-{}.txt", std::process::id()));
            std::fs::write(&temp_token, token.as_bytes())
                .map_err(|e| format!("无法写入临时令牌文件：{e}"))?;

            let args = format!(
                "--install --token-file \"{}\" --owner-sid \"{}\"",
                temp_token.display(),
                sid
            );
            let run_res = run_elevated(&source_exe, &args, 120_000);
            let _ = std::fs::remove_file(&temp_token);
            run_res?;

            ServiceClient::invalidate_token();
            if ServiceClient::wait_until_available(10_000) {
                Ok(())
            } else {
                Err(
                    "Helper 服务安装完成但未能响应，请检查 Windows 服务 NyanQHelperService"
                        .to_string(),
                )
            }
        }
        #[cfg(not(windows))]
        {
            Err("当前平台不支持 Windows Helper 服务".to_string())
        }
    }

    pub fn uninstall() -> Result<(), String> {
        #[cfg(windows)]
        {
            let installed_exe = service_exe_path();
            if !installed_exe.is_file() {
                return Err("未检测到已安装的 Helper 服务程序".to_string());
            }
            run_elevated(&installed_exe, "--uninstall", 30_000)?;
            ServiceClient::invalidate_token();
            Ok(())
        }
        #[cfg(not(windows))]
        {
            Err("当前平台不支持 Windows Helper 服务".to_string())
        }
    }
}

#[cfg(windows)]
pub fn current_user_sid() -> Result<String, String> {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err("无法打开当前进程令牌".to_string());
        }
        let mut needed = 0u32;
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed);
        if needed == 0 {
            CloseHandle(token);
            return Err("无法查询当前用户 SID 长度".to_string());
        }
        let mut buf = vec![0u8; needed as usize];
        let ok = GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr().cast(),
            needed,
            &mut needed,
        );
        CloseHandle(token);
        if ok == 0 {
            return Err("无法读取当前用户 SID".to_string());
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut sid_ptr: *mut u16 = std::ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut sid_ptr) == 0 || sid_ptr.is_null() {
            return Err("无法转换当前用户 SID 字符串".to_string());
        }
        let mut len = 0usize;
        while *sid_ptr.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(sid_ptr, len);
        let sid = String::from_utf16_lossy(slice);
        LocalFree(sid_ptr.cast());
        Ok(sid)
    }
}

#[cfg(windows)]
fn run_elevated(exe: &Path, args: &str, timeout_ms: u32) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_CANCELLED, GetLastError, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    let verb: Vec<u16> = OsStr::new("runas").encode_wide().chain(Some(0)).collect();
    let file: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let params: Vec<u16> = OsStr::new(args).encode_wide().chain(Some(0)).collect();
    let dir: Vec<u16> = exe
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();

    let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI;
    sei.lpVerb = verb.as_ptr();
    sei.lpFile = file.as_ptr();
    sei.lpParameters = params.as_ptr();
    sei.lpDirectory = dir.as_ptr();
    sei.nShow = SW_HIDE;

    let ok = unsafe { ShellExecuteExW(&mut sei) };
    if ok == 0 {
        let code = unsafe { GetLastError() };
        if code == ERROR_CANCELLED {
            return Err("已取消管理员授权".to_string());
        }
        return Err(format!("请求管理员授权失败（错误码 {code}）"));
    }

    if sei.hProcess.is_null() {
        return Err("未能获取 Helper 安装进程句柄".to_string());
    }

    let wait = unsafe { WaitForSingleObject(sei.hProcess, timeout_ms) };
    let mut exit_code = 1u32;
    let got_code = unsafe { GetExitCodeProcess(sei.hProcess, &mut exit_code) };
    unsafe {
        CloseHandle(sei.hProcess);
    }

    if wait != WAIT_OBJECT_0 {
        return Err("等待 Helper 服务安装超时".to_string());
    }
    if got_code == 0 || exit_code != 0 {
        return Err(format!("Helper 服务安装进程失败（退出码 {exit_code}）"));
    }
    Ok(())
}
