use std::sync::Mutex;

const PROXY_BYPASS_LIST: &str = "<local>;localhost;127.*;10.*;172.16.*;172.17.*;172.18.*;172.19.*;172.20.*;172.21.*;172.22.*;172.23.*;172.24.*;172.25.*;172.26.*;172.27.*;172.28.*;172.29.*;172.30.*;172.31.*;192.168.*";

#[derive(Debug, Clone, Default)]
struct ProxySnapshot {
    captured: bool,
    enable_exists: bool,
    enable: u32,
    server_exists: bool,
    server: String,
    override_exists: bool,
    override_list: String,
}

impl ProxySnapshot {
    fn original_after_success(mut self) -> Self {
        // Keep the crash-recovery policy for the eventual disable. A failed enable restores
        // the exact values seen before the attempt.
        if self.enable != 0 && is_loopback_proxy(&self.server) {
            self.enable_exists = true;
            self.enable = 0;
            self.server_exists = false;
            self.server.clear();
            self.override_exists = false;
            self.override_list.clear();
        }
        self
    }
}

#[derive(Debug, Default)]
struct Inner {
    applied_by_us: bool,
    applied_port: Option<u16>,
    snapshot: ProxySnapshot,
}

impl Inner {
    fn apply(
        &mut self,
        port: u16,
        before_attempt: ProxySnapshot,
        apply: impl FnOnce() -> Result<(), String>,
        restore: impl FnOnce(&ProxySnapshot) -> Result<(), String>,
    ) -> Result<(), String> {
        if let Err(error) = apply() {
            return match restore(&before_attempt) {
                Ok(()) => Err(error),
                Err(recovery) => {
                    if !self.applied_by_us {
                        self.snapshot = before_attempt;
                    }
                    self.applied_by_us = true;
                    self.applied_port = None;
                    Err(format!(
                        "{error}。恢复系统代理失败，将保留原设置以供重试：{recovery}"
                    ))
                }
            };
        }
        if !self.applied_by_us {
            self.snapshot = before_attempt.original_after_success();
        }
        self.applied_by_us = true;
        self.applied_port = Some(port);
        Ok(())
    }

    fn rebind(
        &mut self,
        port: u16,
        capture: impl FnOnce() -> Result<ProxySnapshot, String>,
        apply: impl FnOnce() -> Result<(), String>,
        restore: impl Fn(&ProxySnapshot) -> Result<(), String>,
    ) -> Result<(), String> {
        if self.applied_port.is_none_or(|current| current == port) {
            return Ok(());
        }
        if let Err(error) =
            capture().and_then(|snapshot| self.apply(port, snapshot, apply, &restore))
        {
            // The old local listener may already be gone. Release our proxy instead of
            // leaving Windows pointed at it after the registry update failed.
            self.applied_port = None;
            return match self.restore(&restore) {
                Ok(()) => Err(format!(
                    "更新 Windows 系统代理端口失败，已恢复接管前的代理设置：{error}"
                )),
                Err(recovery) => Err(format!(
                    "更新 Windows 系统代理端口失败：{error}。恢复原代理设置失败，将保留快照供重试：{recovery}"
                )),
            };
        }
        Ok(())
    }

    fn restore(
        &mut self,
        restore: impl FnOnce(&ProxySnapshot) -> Result<(), String>,
    ) -> Result<(), String> {
        if let Err(error) = restore(&self.snapshot) {
            self.applied_port = None;
            return Err(error);
        }
        *self = Self::default();
        Ok(())
    }
}

/// Manages Windows per-user Internet Settings system proxy with snapshot/restore.
#[derive(Debug, Default)]
pub struct SystemProxy {
    inner: Mutex<Inner>,
}

impl SystemProxy {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn applied_by_us(&self) -> bool {
        self.inner.lock().map(|g| g.applied_by_us).unwrap_or(false)
    }

    pub fn applied_port(&self) -> Option<u16> {
        self.inner.lock().ok().and_then(|state| state.applied_port)
    }

    pub fn enable(&self, port: u16) -> Result<(), String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "系统代理锁状态异常".to_string())?;
        let before_attempt = capture_proxy_settings()?;
        inner.apply(
            port,
            before_attempt,
            || apply_system_proxy(port),
            restore_snapshot,
        )
    }

    /// Moves an active Windows proxy to the new listener after a core reload.
    pub fn rebind(&self, port: u16) -> Result<(), String> {
        self.inner
            .lock()
            .map_err(|_| "系统代理锁状态异常".to_string())?
            .rebind(
                port,
                capture_proxy_settings,
                || apply_system_proxy(port),
                restore_snapshot,
            )
    }

    pub fn disable(&self) -> Result<(), String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "系统代理锁状态异常".to_string())?;
        inner.restore(restore_snapshot)
    }

    pub fn restore_original(&self) {
        if self.applied_by_us() {
            let _ = self.disable();
        }
    }
}

impl Drop for SystemProxy {
    fn drop(&mut self) {
        self.restore_original();
    }
}

fn is_loopback_proxy(server: &str) -> bool {
    let trimmed = server.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return false;
    }
    for segment in trimmed.split(';') {
        let value = segment.split('=').next_back().unwrap_or("").trim();
        let host = value
            .strip_prefix("http://")
            .or_else(|| value.strip_prefix("https://"))
            .or_else(|| value.strip_prefix("socks="))
            .or_else(|| value.strip_prefix("socks5://"))
            .unwrap_or(value);
        if host.starts_with("127.0.0.1")
            || host.starts_with("localhost")
            || host.starts_with("[::1]")
        {
            return true;
        }
    }
    false
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

#[cfg(windows)]
fn notify_wininet() {
    use windows_sys::Win32::Networking::WinInet::{
        INTERNET_OPTION_REFRESH, INTERNET_OPTION_SETTINGS_CHANGED, InternetSetOptionW,
    };
    unsafe {
        InternetSetOptionW(
            std::ptr::null_mut(),
            INTERNET_OPTION_SETTINGS_CHANGED,
            std::ptr::null_mut(),
            0,
        );
        InternetSetOptionW(
            std::ptr::null_mut(),
            INTERNET_OPTION_REFRESH,
            std::ptr::null_mut(),
            0,
        );
    }
}

#[cfg(windows)]
fn reg_read_dword(hkey: windows_sys::Win32::System::Registry::HKEY, name: &str) -> Option<u32> {
    use windows_sys::Win32::System::Registry::{REG_DWORD, RegQueryValueExW};
    let name_w = wide(name);
    let mut ty = 0u32;
    let mut val = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            name_w.as_ptr(),
            std::ptr::null_mut(),
            &mut ty,
            (&mut val as *mut u32).cast(),
            &mut size,
        )
    };
    if rc == 0 && ty == REG_DWORD {
        Some(val)
    } else {
        None
    }
}

#[cfg(windows)]
fn reg_read_string(hkey: windows_sys::Win32::System::Registry::HKEY, name: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{REG_EXPAND_SZ, REG_SZ, RegQueryValueExW};
    let name_w = wide(name);
    let mut ty = 0u32;
    let mut size = 0u32;
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            name_w.as_ptr(),
            std::ptr::null_mut(),
            &mut ty,
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if rc != 0 || (ty != REG_SZ && ty != REG_EXPAND_SZ) || size == 0 {
        return None;
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2)];
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            name_w.as_ptr(),
            std::ptr::null_mut(),
            &mut ty,
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if rc != 0 {
        return None;
    }
    while buf.last() == Some(&0) {
        buf.pop();
    }
    Some(String::from_utf16_lossy(&buf))
}

#[cfg(windows)]
fn capture_proxy_settings() -> Result<ProxySnapshot, String> {
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, RegCloseKey, RegOpenKeyExW,
    };

    let subkey = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings");
    let mut hkey: HKEY = std::ptr::null_mut();
    let rc = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
    };
    if rc != 0 {
        return Err(format!("无法读取系统代理注册表项（错误码 {rc}）"));
    }

    let enable = reg_read_dword(hkey, "ProxyEnable");
    let server = reg_read_string(hkey, "ProxyServer");
    let override_list = reg_read_string(hkey, "ProxyOverride");
    unsafe {
        RegCloseKey(hkey);
    }

    Ok(ProxySnapshot {
        captured: true,
        enable_exists: enable.is_some(),
        enable: enable.unwrap_or(0),
        server_exists: server.is_some(),
        server: server.unwrap_or_default(),
        override_exists: override_list.is_some(),
        override_list: override_list.unwrap_or_default(),
    })
}

#[cfg(windows)]
fn apply_system_proxy(port: u16) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_DWORD, REG_SZ, RegCloseKey, RegOpenKeyExW,
        RegSetValueExW,
    };

    let subkey = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings");
    let mut hkey: HKEY = std::ptr::null_mut();
    let rc = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        )
    };
    if rc != 0 {
        return Err(format!("无法打开系统代理注册表项（错误码 {rc}）"));
    }

    let enable: u32 = 1;
    let server_str = format!("127.0.0.1:{port}");
    let enable_name = wide("ProxyEnable");
    let server_name = wide("ProxyServer");
    let override_name = wide("ProxyOverride");
    let server_w = wide(&server_str);
    let override_w = wide(PROXY_BYPASS_LIST);

    let rc1 = unsafe {
        RegSetValueExW(
            hkey,
            enable_name.as_ptr(),
            0,
            REG_DWORD,
            (&enable as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    let rc2 = unsafe {
        RegSetValueExW(
            hkey,
            server_name.as_ptr(),
            0,
            REG_SZ,
            server_w.as_ptr().cast(),
            (server_w.len() * 2) as u32,
        )
    };
    let rc3 = unsafe {
        RegSetValueExW(
            hkey,
            override_name.as_ptr(),
            0,
            REG_SZ,
            override_w.as_ptr().cast(),
            (override_w.len() * 2) as u32,
        )
    };
    unsafe {
        RegCloseKey(hkey);
    }

    if rc1 != 0 || rc2 != 0 || rc3 != 0 {
        return Err(format!(
            "写入系统代理注册表失败（错误码 {rc1}/{rc2}/{rc3}）"
        ));
    }
    notify_wininet();
    Ok(())
}

#[cfg(windows)]
fn restore_snapshot(snap: &ProxySnapshot) -> Result<(), String> {
    use windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_DWORD, REG_SZ, RegCloseKey,
        RegDeleteValueW, RegOpenKeyExW, RegSetValueExW,
    };

    let subkey = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings");
    let mut hkey: HKEY = std::ptr::null_mut();
    let rc = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_QUERY_VALUE | KEY_SET_VALUE,
            &mut hkey,
        )
    };
    if rc != 0 {
        return Err(format!("无法打开系统代理注册表项（错误码 {rc}）"));
    }

    let set_enable = |enable: u32| {
        let name = wide("ProxyEnable");
        unsafe {
            RegSetValueExW(
                hkey,
                name.as_ptr(),
                0,
                REG_DWORD,
                (&enable as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            )
        }
    };
    let restore_string = |key: &str, exists: bool, value: &str| {
        let key = wide(key);
        if exists {
            let value = wide(value);
            unsafe {
                RegSetValueExW(
                    hkey,
                    key.as_ptr(),
                    0,
                    REG_SZ,
                    value.as_ptr().cast(),
                    (value.len() * 2) as u32,
                )
            }
        } else {
            match unsafe { RegDeleteValueW(hkey, key.as_ptr()) } {
                ERROR_FILE_NOT_FOUND => 0,
                rc => rc,
            }
        }
    };
    let results = if snap.captured {
        [
            restore_string("ProxyServer", snap.server_exists, &snap.server),
            restore_string("ProxyOverride", snap.override_exists, &snap.override_list),
            set_enable(if snap.enable_exists { snap.enable } else { 0 }),
        ]
    } else if reg_read_string(hkey, "ProxyServer").is_some_and(|server| is_loopback_proxy(&server))
    {
        [0, 0, set_enable(0)]
    } else {
        [0; 3]
    };

    unsafe {
        RegCloseKey(hkey);
    }
    notify_wininet();
    if let Some(rc) = results.into_iter().find(|rc| *rc != 0) {
        return Err(format!("无法恢复系统代理注册表项（错误码 {rc}）"));
    }
    Ok(())
}

#[cfg(not(windows))]
fn capture_proxy_settings() -> Result<ProxySnapshot, String> {
    Ok(ProxySnapshot {
        captured: true,
        ..Default::default()
    })
}

#[cfg(not(windows))]
fn apply_system_proxy(_port: u16) -> Result<(), String> {
    Ok(())
}

#[cfg(not(windows))]
fn restore_snapshot(_snap: &ProxySnapshot) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_is_retained_for_retry_and_cleared_after_restore() {
        let mut active = Inner {
            applied_by_us: true,
            applied_port: Some(7890),
            snapshot: ProxySnapshot {
                captured: true,
                server: "original:3128".into(),
                ..Default::default()
            },
        };
        assert!(
            active
                .restore(|_| Err("registry unavailable".into()))
                .is_err()
        );
        assert!(active.applied_by_us);
        assert!(active.snapshot.captured);
        active
            .restore(|snapshot| {
                assert_eq!(snapshot.server, "original:3128");
                Ok(())
            })
            .unwrap();
        assert!(!active.applied_by_us);
        assert!(!active.snapshot.captured);
    }

    #[test]
    fn first_enable_rolls_back_partial_application_and_retries_failed_restore() {
        let mut state = Inner::default();
        let original = ProxySnapshot {
            captured: true,
            server: "original:3128".into(),
            ..Default::default()
        };
        let apply = || Err("failed to write ProxyServer".to_string());
        assert!(
            state
                .apply(7890, original.clone(), apply, |snapshot| {
                    assert_eq!(snapshot.server, "original:3128");
                    Ok(())
                })
                .is_err()
        );
        assert!(!state.applied_by_us);

        assert!(
            state
                .apply(7890, original, apply, |_| Err("registry busy".into()))
                .is_err()
        );
        assert!(state.applied_by_us);
        state
            .restore(|snapshot| {
                assert_eq!(snapshot.server, "original:3128");
                Ok(())
            })
            .unwrap();
        assert!(!state.applied_by_us);
    }

    #[test]
    fn failed_port_change_restores_the_live_proxy_and_preserves_the_original() {
        let mut state = Inner {
            applied_by_us: true,
            applied_port: Some(7890),
            snapshot: ProxySnapshot {
                captured: true,
                server: "original:3128".into(),
                ..Default::default()
            },
        };
        let current = ProxySnapshot {
            captured: true,
            server: "127.0.0.1:7890".into(),
            ..Default::default()
        };
        assert!(
            state
                .apply(
                    7891,
                    current,
                    || Err("failed to write ProxyOverride".into()),
                    |snapshot| {
                        assert_eq!(snapshot.server, "127.0.0.1:7890");
                        Ok(())
                    }
                )
                .is_err()
        );
        assert!(state.applied_by_us);
        assert_eq!(state.snapshot.server, "original:3128");
    }

    #[test]
    fn a_failed_rebind_releases_the_proxy_to_the_previous_windows_settings() {
        let original = ProxySnapshot {
            captured: true,
            server: "original:3128".into(),
            ..Default::default()
        };
        let mut state = Inner {
            applied_by_us: true,
            applied_port: Some(7890),
            snapshot: original,
        };
        let old_listener = ProxySnapshot {
            captured: true,
            server: "127.0.0.1:7890".into(),
            ..Default::default()
        };
        let writes = std::cell::RefCell::new(Vec::new());
        let failure = state
            .rebind(
                8890,
                || Ok(old_listener),
                || Err("cannot write new port".into()),
                |snapshot| {
                    writes.borrow_mut().push(snapshot.server.clone());
                    Ok(())
                },
            )
            .unwrap_err();
        assert_eq!(writes.into_inner(), ["127.0.0.1:7890", "original:3128"]);
        assert!(failure.contains("已恢复接管前"));
        assert!(!state.applied_by_us);
        assert_eq!(state.applied_port, None);
    }

    #[test]
    fn a_failed_rebind_with_failed_restore_keeps_the_snapshot_for_retry() {
        let original = ProxySnapshot {
            captured: true,
            server: "original:3128".into(),
            ..Default::default()
        };
        let mut state = Inner {
            applied_by_us: true,
            applied_port: Some(7890),
            snapshot: original,
        };
        let failure = state
            .rebind(
                8890,
                || Err("cannot query current proxy".into()),
                || panic!("capture failed"),
                |_| Err("registry is locked".into()),
            )
            .unwrap_err();
        assert!(failure.contains("恢复原代理设置失败"));
        assert!(state.applied_by_us);
        assert_eq!(state.applied_port, None);
        assert_eq!(state.snapshot.server, "original:3128");
    }
}
