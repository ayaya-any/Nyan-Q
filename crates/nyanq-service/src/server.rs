use crate::runtime::ServiceRuntime;
use nyanq_core::service_protocol::{
    MAX_REQUEST_BYTES, PROTOCOL_VERSION, ServiceRequest, ServiceResponse, constant_time_eq,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub struct ServiceServer {
    pipe_path: String,
    token: Vec<u8>,
    runtime: Arc<ServiceRuntime>,
    stop_flag: Arc<AtomicBool>,
}

impl ServiceServer {
    pub fn new(pipe_name: &str, token: String, runtime: Arc<ServiceRuntime>) -> Self {
        Self {
            pipe_path: format!(r"\\.\pipe\{pipe_name}"),
            token: token.into_bytes(),
            runtime,
            stop_flag: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn signal_stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        // Connect once to unblock ConnectNamedPipe cleanly
        #[cfg(windows)]
        {
            let _ = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&self.pipe_path);
        }
    }

    pub fn handle_raw_frame(&self, raw: &[u8]) -> ServiceResponse {
        if raw.len() > MAX_REQUEST_BYTES {
            return ServiceResponse::err("请求体过大");
        }
        let req: ServiceRequest = match serde_json::from_slice(raw) {
            Ok(r) => r,
            Err(_) => return ServiceResponse::err("无效请求"),
        };

        let supplied_token = match &req {
            ServiceRequest::Ping { token }
            | ServiceRequest::Start { token, .. }
            | ServiceRequest::Stop { token }
            | ServiceRequest::Status { token, .. } => token.as_bytes(),
        };

        if !constant_time_eq(supplied_token, &self.token) {
            return ServiceResponse::err("未授权");
        }

        match req {
            ServiceRequest::Ping { .. } => ServiceResponse {
                protocol: PROTOCOL_VERSION,
                ok: true,
                version: Some(nyanq_core::VERSION.to_string()),
                ..ServiceResponse::ok_empty()
            },
            ServiceRequest::Start {
                config,
                data,
                controller_port,
                secret,
                ..
            } => match self.runtime.start(&config, &data, controller_port, &secret) {
                Ok(()) => ServiceResponse::ok_empty(),
                Err(e) => ServiceResponse::err(e),
            },
            ServiceRequest::Stop { .. } => match self.runtime.stop() {
                Ok(()) => ServiceResponse::ok_empty(),
                Err(e) => ServiceResponse::err(e),
            },
            ServiceRequest::Status { since, .. } => {
                let st = self.runtime.status(since);
                ServiceResponse {
                    protocol: PROTOCOL_VERSION,
                    ok: true,
                    error: Some(st.error),
                    running: Some(st.running),
                    pid: Some(st.pid),
                    memory: Some(st.memory),
                    memory_valid: Some(st.memory_valid),
                    logs: Some(st.logs),
                    next: Some(st.next),
                    version: None,
                }
            }
        }
    }

    #[cfg(windows)]
    pub fn run_blocking(self: Arc<Self>) -> Result<(), String> {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::{
            CloseHandle, ERROR_PIPE_CONNECTED, GetLastError, INVALID_HANDLE_VALUE, LocalFree,
        };
        use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
        use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
        use windows_sys::Win32::Storage::FileSystem::{
            FlushFileBuffers, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
        };
        use windows_sys::Win32::System::Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
            PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
        };

        let pipe_w: Vec<u16> = OsStr::new(&self.pipe_path)
            .encode_wide()
            .chain(Some(0))
            .collect();
        // World read/write access on pipe; per-request 256-bit constant-time token enforces authorization.
        let sddl_w: Vec<u16> = OsStr::new("D:(A;;GRGW;;;WD)")
            .encode_wide()
            .chain(Some(0))
            .collect();

        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let sd_ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl_w.as_ptr(),
                1, // SDDL_REVISION_1
                &mut sd,
                std::ptr::null_mut(),
            )
        };
        if sd_ok == 0 {
            return Err("无法创建命名管道安全描述符".to_string());
        }

        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };

        while !self.stop_flag.load(Ordering::SeqCst) {
            let handle = unsafe {
                CreateNamedPipeW(
                    pipe_w.as_ptr(),
                    PIPE_ACCESS_DUPLEX,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                    PIPE_UNLIMITED_INSTANCES,
                    65536,
                    65536,
                    5000,
                    &sa,
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                unsafe {
                    LocalFree(sd);
                }
                return Err(format!("CreateNamedPipeW 失败（错误码 {}）", unsafe {
                    GetLastError()
                }));
            }

            let connected = unsafe { ConnectNamedPipe(handle, std::ptr::null_mut()) };
            if connected == 0 && unsafe { GetLastError() } != ERROR_PIPE_CONNECTED {
                unsafe {
                    CloseHandle(handle);
                }
                continue;
            }

            if self.stop_flag.load(Ordering::SeqCst) {
                unsafe {
                    DisconnectNamedPipe(handle);
                    CloseHandle(handle);
                }
                break;
            }

            // Read one NDJSON request line (capped at MAX_REQUEST_BYTES + 1)
            let mut req_buf = Vec::with_capacity(512);
            let mut chunk = [0u8; 4096];
            let mut too_large = false;
            loop {
                let mut read = 0u32;
                let ok = unsafe {
                    ReadFile(
                        handle,
                        chunk.as_mut_ptr(),
                        chunk.len() as u32,
                        &mut read,
                        std::ptr::null_mut(),
                    )
                };
                if ok == 0 || read == 0 {
                    break;
                }
                req_buf.extend_from_slice(&chunk[..read as usize]);
                if let Some(pos) = req_buf.iter().position(|&b| b == b'\n') {
                    req_buf.truncate(pos);
                    break;
                }
                if req_buf.len() > MAX_REQUEST_BYTES {
                    too_large = true;
                    break;
                }
            }

            let resp = if too_large {
                ServiceResponse::err("请求体过大")
            } else {
                self.handle_raw_frame(&req_buf)
            };

            if let Ok(mut out) = serde_json::to_vec(&resp) {
                out.push(b'\n');
                let mut written = 0u32;
                unsafe {
                    WriteFile(
                        handle,
                        out.as_ptr(),
                        out.len() as u32,
                        &mut written,
                        std::ptr::null_mut(),
                    );
                    FlushFileBuffers(handle);
                }
            }

            unsafe {
                DisconnectNamedPipe(handle);
                CloseHandle(handle);
            }
        }

        unsafe {
            LocalFree(sd);
        }
        Ok(())
    }

    #[cfg(not(windows))]
    pub fn run_blocking(self: Arc<Self>) -> Result<(), String> {
        Err("仅支持 Windows 命名管道服务".to_string())
    }
}
