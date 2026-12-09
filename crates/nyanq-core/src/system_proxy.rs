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

#[derive(Debug, Default)]
struct Inner {
    applied_by_us: bool,
    snapshot: ProxySnapshot,
}

impl Inner {
    fn restore(
        &mut self,
        restore: impl FnOnce(&ProxySnapshot) -> Result<(), String>,
    ) -> Result<(), String> {
        restore(&self.snapshot)?;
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

    pub fn enable(&self, port: u16) -> Result<(), String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "系统代理锁状态异常".to_string())?;
        if !inner.snapshot.captured {
            inner.snapshot = capture_original();
        }
        apply_system_proxy(port)?;
        inner.applied_by_us = true;
        Ok(())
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
fn capture_original() -> ProxySnapshot {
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
        return ProxySnapshot {
            captured: true,
            ..Default::default()
        };
    }

    let enable = reg_read_dword(hkey, "ProxyEnable");
    let server = reg_read_string(hkey, "ProxyServer");
    let override_list = reg_read_string(hkey, "ProxyOverride");
    unsafe {
        RegCloseKey(hkey);
    }

    let mut snap = ProxySnapshot {
        captured: true,
        enable_exists: enable.is_some(),
        enable: enable.unwrap_or(0),
        server_exists: server.is_some(),
        server: server.unwrap_or_default(),
        override_exists: override_list.is_some(),
        override_list: override_list.unwrap_or_default(),
    };

    // Crash leftover guard: if previous run left loopback proxy active, treat original as disabled.
    if snap.enable != 0 && is_loopback_proxy(&snap.server) {
        snap.enable_exists = true;
        snap.enable = 0;
        snap.server_exists = false;
        snap.server.clear();
        snap.override_exists = false;
        snap.override_list.clear();
    }

    snap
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
        return Err(format!("写入系统代理注册表失败（错误码 {rc1}/{rc2}/{rc3}）"));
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
fn capture_original() -> ProxySnapshot {
    ProxySnapshot {
        captured: true,
        ..Default::default()
    }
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
}
