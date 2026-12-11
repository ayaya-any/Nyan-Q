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
    stop_flag: AtomicBool,
    #[cfg(windows)]
    stop_notify: tokio::sync::Notify,
}

impl ServiceServer {
    pub fn new(pipe_name: &str, token: String, runtime: Arc<ServiceRuntime>) -> Self {
        Self {
            pipe_path: format!(r"\\.\pipe\{pipe_name}"),
            token: token.into_bytes(),
            runtime,
            stop_flag: AtomicBool::new(false),
            #[cfg(windows)]
            stop_notify: tokio::sync::Notify::new(),
        }
    }

    pub fn signal_stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        #[cfg(windows)]
        self.stop_notify.notify_one();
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
            | ServiceRequest::StopOwned { token, .. }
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
                start_id,
                ..
            } => match self
                .runtime
                .start(&config, &data, controller_port, &secret, start_id)
            {
                Ok(()) => ServiceResponse::ok_empty(),
                Err(e) => ServiceResponse::err(e),
            },
            ServiceRequest::Stop { .. } => match self.runtime.stop() {
                Ok(()) => ServiceResponse::ok_empty(),
                Err(e) => ServiceResponse::err(e),
            },
            ServiceRequest::StopOwned { start_id, .. } => {
                match self.runtime.stop_owned(&start_id) {
                    Ok(()) => ServiceResponse::ok_empty(),
                    Err(e) => ServiceResponse::err(e),
                }
            }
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
                    tracks_starts: Some(st.tracks_starts),
                    start_id: st.start_id,
                    ..ServiceResponse::ok_empty()
                }
            }
        }
    }

    #[cfg(windows)]
    pub fn run_blocking(self: Arc<Self>) -> Result<(), String> {
        self.run_with_timeout(std::time::Duration::from_millis(
            nyanq_core::service_protocol::CLIENT_TIMEOUT_MS,
        ))
    }

    #[cfg(windows)]
    fn run_with_timeout(&self, io_timeout: std::time::Duration) -> Result<(), String> {
        use tokio::net::windows::named_pipe::ServerOptions;
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
        use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};

        let executor = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("无法初始化 Helper 命名管道：{e}"))?;
        // The pipe ACL permits local clients to connect. The request token authorizes commands.
        let sddl: Vec<u16> = "D:(A;;GRGW;;;WD)".encode_utf16().chain(Some(0)).collect();
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err("无法创建命名管道安全描述符".to_string());
        }
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let result = executor.block_on(async {
            while !self.stop_flag.load(Ordering::SeqCst) {
                let mut pipe = unsafe {
                    ServerOptions::new()
                        .in_buffer_size(65_536)
                        .out_buffer_size(65_536)
                        .create_with_security_attributes_raw(
                            &self.pipe_path,
                            std::ptr::from_mut(&mut attributes).cast(),
                        )
                }
                .map_err(|e| format!("创建 Helper 命名管道失败：{e}"))?;
                tokio::select! {
                    biased;
                    _ = self.stop_notify.notified() => break,
                    connected = pipe.connect() => {
                        if connected.is_err() {
                            continue;
                        }
                    }
                }
                tokio::select! {
                    biased;
                    _ = self.stop_notify.notified() => break,
                    _ = self.serve_connection(&mut pipe, io_timeout) => {}
                }
            }
            Ok(())
        });
        unsafe {
            LocalFree(descriptor);
        }
        result
    }

    #[cfg(windows)]
    async fn serve_connection(
        &self,
        pipe: &mut tokio::net::windows::named_pipe::NamedPipeServer,
        io_timeout: std::time::Duration,
    ) {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        use tokio::time::timeout;

        let mut request = Vec::with_capacity(512);
        let read = {
            // Allow one extra byte for the newline and one for detecting overlong frames.
            let mut reader = BufReader::new((&mut *pipe).take((MAX_REQUEST_BYTES + 2) as u64));
            timeout(io_timeout, reader.read_until(b'\n', &mut request)).await
        };
        if !matches!(read, Ok(Ok(1..))) {
            return;
        }
        if request.last() == Some(&b'\n') {
            request.pop();
        }
        let response = self.handle_raw_frame(&request);
        if let Ok(mut out) = serde_json::to_vec(&response) {
            out.push(b'\n');
            let _ = timeout(io_timeout, async {
                pipe.write_all(&out).await?;
                // Protocol clients close after reading one response. Keep the pipe alive until
                // then so Windows can deliver pending output.
                tokio::io::copy(pipe, &mut tokio::io::sink()).await
            })
            .await;
        }
    }

    #[cfg(not(windows))]
    pub fn run_blocking(self: Arc<Self>) -> Result<(), String> {
        Err("仅支持 Windows 命名管道服务".to_string())
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
    use tokio::time::{sleep, timeout};

    async fn connect(path: &str) -> NamedPipeClient {
        use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY};

        timeout(Duration::from_secs(3), async {
            loop {
                match ClientOptions::new().open(path) {
                    Ok(pipe) => return pipe,
                    Err(e)
                        if matches!(
                            e.raw_os_error().map(|code| code as u32),
                            Some(ERROR_FILE_NOT_FOUND | ERROR_PIPE_BUSY)
                        ) => {}
                    Err(e) => panic!("failed to connect to test pipe: {e}"),
                }
                sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .unwrap()
    }

    #[test]
    fn pipe_server_recovers_from_an_incomplete_request_and_stops_with_an_open_client() {
        let pipe_name = format!("NyanQ-server-test-{}", std::process::id());
        let token = nyanq_core::service_protocol::generate_token();
        let server = Arc::new(ServiceServer::new(
            &pipe_name,
            token.clone(),
            Arc::new(ServiceRuntime::new()),
        ));
        let (finished, stop_result) = std::sync::mpsc::channel();
        let worker = std::thread::spawn({
            let server = server.clone();
            move || {
                let result = server.run_with_timeout(Duration::from_millis(400));
                if let Err(error) = &result {
                    eprintln!("failed to start test pipe server: {error}");
                }
                let _ = finished.send(result);
            }
        });

        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let mut idle = connect(&server.pipe_path).await;
                idle.write_all(b"{").await.unwrap();
                let read = timeout(Duration::from_secs(2), idle.read_u8())
                    .await
                    .unwrap();
                assert!(read.is_err(), "incomplete client should have been closed");

                let mut pipe = connect(&server.pipe_path).await;
                let mut request = serde_json::to_vec(&ServiceRequest::Ping { token }).unwrap();
                request.push(b'\n');
                pipe.write_all(&request).await.unwrap();
                {
                    let mut reader = BufReader::new(&mut pipe);
                    let mut line = Vec::new();
                    timeout(Duration::from_secs(2), reader.read_until(b'\n', &mut line))
                        .await
                        .unwrap()
                        .unwrap();
                    let response: ServiceResponse = serde_json::from_slice(&line).unwrap();
                    assert!(response.ok);
                    assert_eq!(response.protocol, PROTOCOL_VERSION);
                }
                server.signal_stop();
                stop_result
                    .recv_timeout(Duration::from_secs(2))
                    .unwrap()
                    .unwrap();
            });
        worker.join().unwrap();
    }
}
