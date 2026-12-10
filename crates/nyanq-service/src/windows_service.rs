#[cfg(windows)]
pub mod imp {
    use crate::runtime::ServiceRuntime;
    use crate::server::ServiceServer;
    use nyanq_core::paths::AppPaths;
    use nyanq_core::service_protocol::{
        DEFAULT_PIPE_NAME, SERVICE_DESCRIPTION, SERVICE_DISPLAY_NAME, SERVICE_NAME, install_dir,
        is_valid_token, service_core_dir, service_exe_path, token_path,
    };
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::sync::{Arc, OnceLock};
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_CALL_NOT_IMPLEMENTED, ERROR_FILE_NOT_FOUND,
        ERROR_SERVICE_MARKED_FOR_DELETE, ERROR_SERVICE_NOT_ACTIVE, GetLastError,
        INVALID_HANDLE_VALUE, LocalFree, NO_ERROR,
    };
    use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
    use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows_sys::Win32::Storage::FileSystem::{
        CREATE_NEW, CreateFileW, DeleteFileW, FILE_ATTRIBUTE_NORMAL, WriteFile,
    };
    use windows_sys::Win32::System::Services::{
        ChangeServiceConfig2W, CloseServiceHandle, ControlService, CreateServiceW, DeleteService,
        OpenSCManagerW, OpenServiceW, QueryServiceStatus, RegisterServiceCtrlHandlerExW,
        SC_MANAGER_CONNECT, SC_MANAGER_CREATE_SERVICE, SERVICE_ACCEPT_SHUTDOWN,
        SERVICE_ACCEPT_STOP, SERVICE_ALL_ACCESS, SERVICE_AUTO_START, SERVICE_CONFIG_DESCRIPTION,
        SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP,
        SERVICE_DESCRIPTIONW, SERVICE_ERROR_NORMAL, SERVICE_RUNNING, SERVICE_START_PENDING,
        SERVICE_STATUS, SERVICE_STATUS_HANDLE, SERVICE_STOP, SERVICE_STOP_PENDING, SERVICE_STOPPED,
        SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS, SetServiceStatus,
        StartServiceCtrlDispatcherW, StartServiceW,
    };

    const GENERIC_WRITE_ACCESS: u32 = 0x4000_0000;
    const SERVICE_DELETE_ACCESS: u32 = 0x0001_0000;
    const SERVICE_QUERY_STATUS_ACCESS: u32 = 0x0004;

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    pub fn is_valid_owner_sid(sid: &str) -> bool {
        if !sid.starts_with("S-1-") || sid.len() > 128 {
            return false;
        }
        let bytes = sid.as_bytes();
        bytes.last().is_some_and(u8::is_ascii_digit)
            && bytes
                .iter()
                .all(|&b| b.is_ascii_digit() || b == b'-' || b == b'S')
            && sid[2..].bytes().all(|b| b.is_ascii_digit() || b == b'-')
    }

    pub fn write_protected_token(path: &Path, token: &str, owner_sid: &str) -> Result<(), String> {
        if !is_valid_token(token) {
            return Err("服务令牌格式无效（必须为 64 位十六进制）".to_string());
        }
        if !is_valid_owner_sid(owner_sid) {
            return Err("owner-sid 格式无效".to_string());
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建服务目录失败：{e}"))?;
        }

        // Protected DACL: SYSTEM full, Administrators full, owner SID read-only
        let sddl = format!("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GR;;;{owner_sid})");
        let sddl_w = wide(&sddl);
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl_w.as_ptr(),
                1,
                &mut sd,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(format!(
                "构造令牌文件 DACL 失败（错误码 {}）",
                unsafe { GetLastError() }
            ));
        }

        let path_w = wide(&path.to_string_lossy());
        unsafe {
            DeleteFileW(path_w.as_ptr());
        }

        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };

        let handle = unsafe {
            CreateFileW(
                path_w.as_ptr(),
                GENERIC_WRITE_ACCESS,
                0,
                &sa,
                CREATE_NEW,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        unsafe {
            LocalFree(sd);
        }
        if handle == INVALID_HANDLE_VALUE {
            return Err(format!(
                "原子创建 service.token 失败（错误码 {}）",
                unsafe { GetLastError() }
            ));
        }

        let bytes = token.as_bytes();
        let mut written = 0u32;
        let write_ok = unsafe {
            WriteFile(
                handle,
                bytes.as_ptr(),
                bytes.len() as u32,
                &mut written,
                std::ptr::null_mut(),
            )
        };
        unsafe {
            CloseHandle(handle);
        }
        if write_ok == 0 || written as usize != bytes.len() {
            unsafe {
                DeleteFileW(path_w.as_ptr());
            }
            return Err("写入 service.token 失败".to_string());
        }
        Ok(())
    }

    fn copy_with_retry(src: &Path, dst: &Path) -> Result<(), String> {
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
        }
        for _ in 0..20 {
            if dst.exists() {
                let _ = std::fs::remove_file(dst);
            }
            if std::fs::copy(src, dst).is_ok() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err(format!(
            "复制文件失败：{} -> {}",
            src.display(),
            dst.display()
        ))
    }

    pub fn stop_and_delete_service() {
        let scm = unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT) };
        if scm.is_null() {
            return;
        }
        let name_w = wide(SERVICE_NAME);
        let svc = unsafe {
            OpenServiceW(
                scm,
                name_w.as_ptr(),
                SERVICE_STOP | SERVICE_DELETE_ACCESS | SERVICE_QUERY_STATUS_ACCESS,
            )
        };
        if !svc.is_null() {
            let mut status: SERVICE_STATUS = unsafe { std::mem::zeroed() };
            unsafe {
                ControlService(svc, SERVICE_CONTROL_STOP, &mut status);
            }
            for _ in 0..50 {
                if unsafe { QueryServiceStatus(svc, &mut status) } == 0
                    || status.dwCurrentState == SERVICE_STOPPED
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            unsafe {
                DeleteService(svc);
                CloseServiceHandle(svc);
            }
        }
        unsafe {
            CloseServiceHandle(scm);
        }
    }

    pub fn install(token_file: &Path, owner_sid: &str) -> Result<(), String> {
        let raw_token = std::fs::read_to_string(token_file)
            .map_err(|e| format!("无法读取临时令牌文件：{e}"))?;
        let token = raw_token.trim();

        let src_dir = AppPaths::exe_dir();
        let src_svc = src_dir.join("nyanq-service.exe");
        let src_mihomo = src_dir.join("mihomo.exe");
        let src_wintun = src_dir.join("wintun.dll");

        for req in [&src_svc, &src_mihomo, &src_wintun] {
            if !req.is_file() {
                return Err(format!("安装目录缺少必需文件：{}", req.display()));
            }
        }

        stop_and_delete_service();

        let dst_dir = install_dir();
        let dst_core = service_core_dir();
        std::fs::create_dir_all(&dst_core).map_err(|e| format!("创建服务目录失败：{e}"))?;

        copy_with_retry(&src_svc, &service_exe_path())?;
        copy_with_retry(&src_mihomo, &dst_core.join("mihomo.exe"))?;
        copy_with_retry(&src_wintun, &dst_core.join("wintun.dll"))?;
        write_protected_token(&token_path(), token, owner_sid)?;

        let scm = unsafe {
            OpenSCManagerW(
                std::ptr::null(),
                std::ptr::null(),
                SC_MANAGER_CREATE_SERVICE,
            )
        };
        if scm.is_null() {
            return Err("无法打开 Windows 服务控制管理器（需要管理员权限）".to_string());
        }

        let svc_name_w = wide(SERVICE_NAME);
        let disp_name_w = wide(SERVICE_DISPLAY_NAME);
        let bin_cmd = format!("\"{}\" --service", service_exe_path().display());
        let bin_cmd_w = wide(&bin_cmd);

        let mut svc = std::ptr::null_mut();
        for _ in 0..20 {
            svc = unsafe {
                CreateServiceW(
                    scm,
                    svc_name_w.as_ptr(),
                    disp_name_w.as_ptr(),
                    SERVICE_ALL_ACCESS,
                    SERVICE_WIN32_OWN_PROCESS,
                    SERVICE_AUTO_START,
                    SERVICE_ERROR_NORMAL,
                    bin_cmd_w.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                )
            };
            if !svc.is_null() {
                break;
            }
            if unsafe { GetLastError() } == ERROR_SERVICE_MARKED_FOR_DELETE {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            break;
        }

        if svc.is_null() {
            let err = unsafe { GetLastError() };
            unsafe {
                CloseServiceHandle(scm);
            }
            return Err(format!("创建服务 {SERVICE_NAME} 失败（错误码 {err}）"));
        }

        let mut desc_w = wide(SERVICE_DESCRIPTION);
        let mut desc = SERVICE_DESCRIPTIONW {
            lpDescription: desc_w.as_mut_ptr(),
        };
        unsafe {
            ChangeServiceConfig2W(
                svc,
                SERVICE_CONFIG_DESCRIPTION,
                (&mut desc as *mut SERVICE_DESCRIPTIONW).cast(),
            );
        }

        let started = unsafe { StartServiceW(svc, 0, std::ptr::null()) };
        if started == 0 {
            let err = unsafe { GetLastError() };
            unsafe {
                DeleteService(svc);
                CloseServiceHandle(svc);
                CloseServiceHandle(scm);
            }
            return Err(format!(
                "启动服务 {SERVICE_NAME} 失败（错误码 {err}），已回滚注册（安装目录：{}）",
                dst_dir.display()
            ));
        }

        unsafe {
            CloseServiceHandle(svc);
            CloseServiceHandle(scm);
        }
        Ok(())
    }

    pub fn uninstall() -> Result<(), String> {
        stop_and_delete_service();
        let _ = std::fs::remove_dir_all(install_dir());
        Ok(())
    }

    // ---- SCM Service Dispatcher ----

    static ACTIVE_SERVER: OnceLock<Arc<ServiceServer>> = OnceLock::new();
    static mut STATUS_HANDLE: SERVICE_STATUS_HANDLE = std::ptr::null_mut();

    fn report_status(state: u32, exit_code: u32, wait_hint: u32) {
        let accepted = if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
        } else {
            0
        };
        let status = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwControlsAccepted: accepted,
            dwWin32ExitCode: exit_code,
            dwServiceSpecificExitCode: 0,
            dwCheckPoint: 0,
            dwWaitHint: wait_hint,
        };
        unsafe {
            if !STATUS_HANDLE.is_null() {
                SetServiceStatus(STATUS_HANDLE, &status);
            }
        }
    }

    unsafe extern "system" fn control_handler(
        control: u32,
        _event_type: u32,
        _event_data: *mut std::ffi::c_void,
        _context: *mut std::ffi::c_void,
    ) -> u32 {
        match control {
            SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
                report_status(SERVICE_STOP_PENDING, NO_ERROR, 10_000);
                if let Some(srv) = ACTIVE_SERVER.get() {
                    srv.signal_stop();
                }
                NO_ERROR
            }
            SERVICE_CONTROL_INTERROGATE => NO_ERROR,
            _ => ERROR_CALL_NOT_IMPLEMENTED,
        }
    }

    unsafe extern "system" fn service_main(_argc: u32, _argv: *mut *mut u16) {
        let name_w = wide(SERVICE_NAME);
        unsafe {
            STATUS_HANDLE = RegisterServiceCtrlHandlerExW(
                name_w.as_ptr(),
                Some(control_handler),
                std::ptr::null(),
            );
            if STATUS_HANDLE.is_null() {
                return;
            }
        }

        report_status(SERVICE_START_PENDING, NO_ERROR, 5_000);

        let token = match std::fs::read_to_string(token_path()) {
            Ok(raw) if is_valid_token(raw.trim()) => raw.trim().to_string(),
            _ => {
                report_status(SERVICE_STOPPED, ERROR_FILE_NOT_FOUND, 0);
                return;
            }
        };

        let runtime = Arc::new(ServiceRuntime::new());
        let server = Arc::new(ServiceServer::new(
            DEFAULT_PIPE_NAME,
            token,
            runtime.clone(),
        ));
        let _ = ACTIVE_SERVER.set(server.clone());

        report_status(SERVICE_RUNNING, NO_ERROR, 0);

        let res = server.run_blocking();
        let _ = runtime.stop();

        if res.is_ok() {
            report_status(SERVICE_STOPPED, NO_ERROR, 0);
        } else {
            report_status(SERVICE_STOPPED, ERROR_SERVICE_NOT_ACTIVE, 0);
        }
    }

    pub fn run_as_service() -> Result<(), String> {
        let mut name_w = wide(SERVICE_NAME);
        let table = [
            SERVICE_TABLE_ENTRYW {
                lpServiceName: name_w.as_mut_ptr(),
                lpServiceProc: Some(service_main),
            },
            SERVICE_TABLE_ENTRYW {
                lpServiceName: std::ptr::null_mut(),
                lpServiceProc: None,
            },
        ];
        let ok = unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
        if ok == 0 {
            return Err(format!(
                "StartServiceCtrlDispatcherW 失败（错误码 {}）",
                unsafe { GetLastError() }
            ));
        }
        Ok(())
    }
}
