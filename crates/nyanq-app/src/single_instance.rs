use nyanq_core::paths::AppPaths;
use sha1::{Digest, Sha1};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Data-directory-scoped single-instance guard for the GPUI app.
pub struct SingleInstanceGuard {
    pipe_name: String,
    stop: Arc<AtomicBool>,
    wake_flag: Arc<AtomicBool>,
}

impl SingleInstanceGuard {
    pub fn acquire(wait_ms: u64) -> Option<Self> {
        let data_dir = AppPaths::data_dir().to_string_lossy().into_owned();
        let mut hasher = Sha1::new();
        hasher.update(data_dir.as_bytes());
        let hex_hash = hex::encode(hasher.finalize());
        let pipe_name = format!(r"\\.\pipe\Nyan-Q-{}", &hex_hash[..16]);

        #[cfg(windows)]
        {
            let deadline = Instant::now() + Duration::from_millis(wait_ms);
            loop {
                match try_create_instance_pipe(&pipe_name) {
                    Ok(handle) => {
                        let stop = Arc::new(AtomicBool::new(false));
                        let wake_flag = Arc::new(AtomicBool::new(false));
                        spawn_pipe_listener(
                            pipe_name.clone(),
                            handle,
                            stop.clone(),
                            wake_flag.clone(),
                        );
                        return Some(Self {
                            pipe_name,
                            stop,
                            wake_flag,
                        });
                    }
                    Err(_) => {
                        if Instant::now() >= deadline {
                            notify_existing_instance(&pipe_name);
                            return None;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            }
        }

        #[cfg(not(windows))]
        {
            let _ = wait_ms;
            Some(Self {
                pipe_name,
                stop: Arc::new(AtomicBool::new(false)),
                wake_flag: Arc::new(AtomicBool::new(false)),
            })
        }
    }

    pub fn take_wake_request(&self) -> bool {
        self.wake_flag.swap(false, Ordering::SeqCst)
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        #[cfg(windows)]
        {
            let _ = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&self.pipe_name);
        }
    }
}

#[cfg(windows)]
fn try_create_instance_pipe(pipe_path: &str) -> Result<isize, u32> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{GetLastError, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX,
    };
    use windows_sys::Win32::System::Pipes::{
        CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE, PIPE_WAIT,
    };

    let w: Vec<u16> = OsStr::new(pipe_path).encode_wide().chain(Some(0)).collect();
    let handle = unsafe {
        CreateNamedPipeW(
            w.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
            1,
            256,
            256,
            0,
            std::ptr::null(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        Err(unsafe { GetLastError() })
    } else {
        Ok(handle as isize)
    }
}

#[cfg(windows)]
fn notify_existing_instance(pipe_path: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(pipe_path)
    {
        let _ = f.write_all(b"show");
        let _ = f.flush();
    }
}

#[cfg(windows)]
fn spawn_pipe_listener(
    _pipe_name: String,
    handle: isize,
    stop: Arc<AtomicBool>,
    wake_flag: Arc<AtomicBool>,
) {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_PIPE_CONNECTED, GetLastError, HANDLE};
    use windows_sys::Win32::Storage::FileSystem::ReadFile;
    use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, DisconnectNamedPipe};

    std::thread::Builder::new()
        .name("nyanq-single-instance".into())
        .spawn(move || {
            let h = handle as HANDLE;
            while !stop.load(Ordering::SeqCst) {
                let ok = unsafe { ConnectNamedPipe(h, std::ptr::null_mut()) };
                if ok == 0 && unsafe { GetLastError() } != ERROR_PIPE_CONNECTED {
                    continue;
                }
                if stop.load(Ordering::SeqCst) {
                    unsafe {
                        DisconnectNamedPipe(h);
                    }
                    break;
                }
                let mut buf = [0u8; 64];
                let mut read = 0u32;
                let _ = unsafe {
                    ReadFile(
                        h,
                        buf.as_mut_ptr(),
                        buf.len() as u32,
                        &mut read,
                        std::ptr::null_mut(),
                    )
                };
                if read > 0 {
                    wake_flag.store(true, Ordering::SeqCst);
                }
                unsafe {
                    DisconnectNamedPipe(h);
                }
            }
            unsafe {
                CloseHandle(h);
            }
        })
        .ok();
}
