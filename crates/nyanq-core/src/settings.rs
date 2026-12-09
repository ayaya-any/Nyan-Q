use crate::formatters::write_file_atomic;
use crate::paths::AppPaths;
use crate::types::{
    AppSettings, DEFAULT_CONTROLLER_PORT, DEFAULT_DELAY_TEST_URL, DEFAULT_MIXED_PORT,
};
use rand::RngCore;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// QSettings::IniFormat-compatible reader/writer for `settings.ini`.
#[derive(Debug, Clone)]
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn default_store() -> Self {
        Self::new(AppPaths::settings_file())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn create_secret() -> String {
        let mut bytes = [0u8; 24];
        rand::rng().fill_bytes(&mut bytes);
        hex::encode(bytes)
    }

    pub fn load(&self) -> AppSettings {
        let map = parse_ini_file(&self.path);

        let mixed_port = get_u16(&map, "network", "mixedPort")
            .filter(|&p| p > 0)
            .unwrap_or(DEFAULT_MIXED_PORT);

        let mut controller_port = get_u16(&map, "network", "controllerPort")
            .filter(|&p| p > 0)
            .unwrap_or(DEFAULT_CONTROLLER_PORT);
        if controller_port == mixed_port {
            controller_port = if mixed_port == 9090 { 9091 } else { 9090 };
        }

        let raw_secret = get_str(&map, "network", "secret")
            .map(|v| v.trim().to_string())
            .unwrap_or_default();
        let secret = if raw_secret.is_empty() {
            Self::create_secret()
        } else {
            raw_secret
        };

        let raw_delay = get_str(&map, "core", "delayTestUrl")
            .unwrap_or(DEFAULT_DELAY_TEST_URL)
            .trim()
            .to_string();
        let delay_test_url = if raw_delay.is_empty() {
            DEFAULT_DELAY_TEST_URL.to_string()
        } else {
            raw_delay
        };

        AppSettings {
            mixed_port,
            controller_port,
            secret,
            allow_lan: get_bool(&map, "network", "allowLan").unwrap_or(false),
            system_proxy_enabled: get_bool(&map, "network", "systemProxy").unwrap_or(false),
            ipv6: get_bool(&map, "network", "ipv6").unwrap_or(false),
            mode: normalize_mode(get_str(&map, "network", "mode").unwrap_or("rule")),
            tun_enabled: get_bool(&map, "network", "tun").unwrap_or(false),
            log_level: normalize_core_log_level(get_str(&map, "core", "logLevel").unwrap_or("info")),
            core_path: get_str(&map, "core", "path")
                .unwrap_or_default()
                .trim()
                .to_string(),
            delay_test_url,
            app_log_level: normalize_app_log_level(
                get_str(&map, "logging", "level").unwrap_or("info"),
            ),
            app_log_to_file: get_bool(&map, "logging", "toFile").unwrap_or(true),
            auto_launch: get_bool(&map, "behavior", "autoLaunch").unwrap_or(false),
            start_minimized: get_bool(&map, "behavior", "startMinimized").unwrap_or(false),
            close_to_tray: get_bool(&map, "behavior", "closeToTray").unwrap_or(true),
            auto_check_update: get_bool(&map, "update", "autoCheck").unwrap_or(true),
            skipped_update_version: get_str(&map, "update", "skippedVersion")
                .unwrap_or_default()
                .trim()
                .to_string(),
            update_etag: get_str(&map, "update", "etag")
                .unwrap_or_default()
                .trim()
                .to_string(),
            last_update_check_at: get_i64(&map, "update", "lastCheckAt").unwrap_or(0),
            theme: normalize_theme(get_str(&map, "appearance", "theme").unwrap_or("dark")),
        }
    }

    pub fn save(&self, settings: &AppSettings) -> std::io::Result<()> {
        let mut map = parse_ini_file(&self.path);

        let mixed_port = if settings.mixed_port == 0 {
            DEFAULT_MIXED_PORT
        } else {
            settings.mixed_port
        };
        let mut controller_port = if settings.controller_port == 0 {
            DEFAULT_CONTROLLER_PORT
        } else {
            settings.controller_port
        };
        if controller_port == mixed_port {
            controller_port = if mixed_port == 9090 { 9091 } else { 9090 };
        }
        let secret = if settings.secret.trim().is_empty() {
            Self::create_secret()
        } else {
            settings.secret.trim().to_string()
        };
        let delay_url = if settings.delay_test_url.trim().is_empty() {
            DEFAULT_DELAY_TEST_URL.to_string()
        } else {
            settings.delay_test_url.trim().to_string()
        };

        set_val(&mut map, "network", "mixedPort", mixed_port.to_string());
        set_val(
            &mut map,
            "network",
            "controllerPort",
            controller_port.to_string(),
        );
        set_val(&mut map, "network", "secret", secret);
        set_val(
            &mut map,
            "network",
            "allowLan",
            bool_str(settings.allow_lan).to_string(),
        );
        set_val(
            &mut map,
            "network",
            "systemProxy",
            bool_str(settings.system_proxy_enabled).to_string(),
        );
        set_val(
            &mut map,
            "network",
            "ipv6",
            bool_str(settings.ipv6).to_string(),
        );
        set_val(&mut map, "network", "mode", normalize_mode(&settings.mode));
        set_val(
            &mut map,
            "network",
            "tun",
            bool_str(settings.tun_enabled).to_string(),
        );

        set_val(
            &mut map,
            "core",
            "logLevel",
            normalize_core_log_level(&settings.log_level),
        );
        set_val(&mut map, "core", "path", settings.core_path.trim().to_string());
        set_val(&mut map, "core", "delayTestUrl", delay_url);

        set_val(
            &mut map,
            "logging",
            "level",
            normalize_app_log_level(&settings.app_log_level),
        );
        set_val(
            &mut map,
            "logging",
            "toFile",
            bool_str(settings.app_log_to_file).to_string(),
        );

        set_val(
            &mut map,
            "behavior",
            "autoLaunch",
            bool_str(settings.auto_launch).to_string(),
        );
        set_val(
            &mut map,
            "behavior",
            "startMinimized",
            bool_str(settings.start_minimized).to_string(),
        );
        set_val(
            &mut map,
            "behavior",
            "closeToTray",
            bool_str(settings.close_to_tray).to_string(),
        );

        set_val(
            &mut map,
            "update",
            "autoCheck",
            bool_str(settings.auto_check_update).to_string(),
        );
        set_val(
            &mut map,
            "update",
            "skippedVersion",
            settings.skipped_update_version.trim().to_string(),
        );
        set_val(
            &mut map,
            "update",
            "etag",
            settings.update_etag.trim().to_string(),
        );
        set_val(
            &mut map,
            "update",
            "lastCheckAt",
            settings.last_update_check_at.to_string(),
        );

        set_val(
            &mut map,
            "appearance",
            "theme",
            normalize_theme(&settings.theme),
        );

        let serialized = serialize_ini(&map);
        write_file_atomic(&self.path, serialized.as_bytes())
    }

    pub fn load_window_bounds(&self) -> Option<(f32, f32, f32, f32)> {
        let map = parse_ini_file(&self.path);
        let raw = get_str(&map, "window", "rect")?;
        let parts: Vec<f32> = raw
            .split(',')
            .filter_map(|p| p.trim().parse::<f32>().ok())
            .collect();
        if parts.len() == 4 && parts[2] >= 600.0 && parts[3] >= 400.0 {
            Some((parts[0], parts[1], parts[2], parts[3]))
        } else {
            None
        }
    }

    pub fn save_window_bounds(&self, x: f32, y: f32, w: f32, h: f32) -> std::io::Result<()> {
        let mut map = parse_ini_file(&self.path);
        set_val(
            &mut map,
            "window",
            "rect",
            format!("{x:.0},{y:.0},{w:.0},{h:.0}"),
        );
        let serialized = serialize_ini(&map);
        write_file_atomic(&self.path, serialized.as_bytes())
    }

    pub fn apply_launch_at_login(enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Registry::{
                HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW,
                RegOpenKeyExW, RegSetValueExW,
            };

            let subkey = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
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
                return Err(format!("无法打开开机启动注册表项（错误码 {rc}）"));
            }

            // Always remove legacy Clash-Q entry for clean migration
            let legacy = wide("Clash-Q");
            unsafe {
                RegDeleteValueW(hkey, legacy.as_ptr());
            }

            let name = wide("Nyan-Q");
            let result = if enabled {
                let exe = std::env::current_exe()
                    .map_err(|e| format!("无法获取当前程序路径：{e}"))?;
                let cmd = format!("\"{}\" --autostart", exe.to_string_lossy());
                let cmd_w = wide(&cmd);
                let byte_len = (cmd_w.len() * 2) as u32;
                let rc = unsafe {
                    RegSetValueExW(
                        hkey,
                        name.as_ptr(),
                        0,
                        REG_SZ,
                        cmd_w.as_ptr().cast(),
                        byte_len,
                    )
                };
                if rc == 0 {
                    Ok(())
                } else {
                    Err(format!("写入开机启动失败（错误码 {rc}）"))
                }
            } else {
                unsafe {
                    RegDeleteValueW(hkey, name.as_ptr());
                }
                Ok(())
            };

            unsafe {
                RegCloseKey(hkey);
            }
            result
        }

        #[cfg(not(windows))]
        {
            let _ = enabled;
            Ok(())
        }
    }

    pub fn is_elevated() -> bool {
        #[cfg(windows)]
        {
            use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
            use windows_sys::Win32::Security::{
                GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
            };
            use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

            unsafe {
                let mut token: HANDLE = std::ptr::null_mut();
                if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                    return false;
                }
                let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
                let mut ret_len = 0u32;
                let ok = GetTokenInformation(
                    token,
                    TokenElevation,
                    (&mut elevation as *mut TOKEN_ELEVATION).cast(),
                    std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                    &mut ret_len,
                );
                CloseHandle(token);
                ok != 0 && elevation.TokenIsElevated != 0
            }
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

pub fn normalize_mode(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "global" => "global".to_string(),
        "direct" => "direct".to_string(),
        _ => "rule".to_string(),
    }
}

pub fn normalize_core_log_level(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "trace" => "trace".to_string(),
        "debug" => "debug".to_string(),
        "warning" | "warn" => "warning".to_string(),
        "error" => "error".to_string(),
        _ => "info".to_string(),
    }
}

pub fn normalize_app_log_level(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "error" => "error".to_string(),
        "warning" | "warn" => "warning".to_string(),
        "debug" => "debug".to_string(),
        _ => "info".to_string(),
    }
}

pub fn normalize_theme(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "light" => "light".to_string(),
        "system" => "system".to_string(),
        _ => "dark".to_string(),
    }
}

type IniMap = BTreeMap<String, BTreeMap<String, String>>;

fn parse_ini_file(path: &Path) -> IniMap {
    let mut map: IniMap = BTreeMap::new();
    let Ok(content) = std::fs::read_to_string(path) else {
        return map;
    };
    let mut section = String::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_string();
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim().to_string();
            let val = unquote_ini_value(v.trim());
            map.entry(section.clone()).or_default().insert(key, val);
        }
    }
    map
}

fn unquote_ini_value(v: &str) -> String {
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        let inner = &v[1..v.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        out
    } else {
        v.to_string()
    }
}

fn quote_ini_value(v: &str) -> String {
    let needs_quote = v.starts_with(' ')
        || v.ends_with(' ')
        || v.contains(['\n', '\r', '\t', ';', '#', '=']);
    if !needs_quote {
        return v.to_string();
    }
    let mut out = String::with_capacity(v.len() + 2);
    out.push('"');
    for c in v.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

fn serialize_ini(map: &IniMap) -> String {
    let mut out = String::new();
    for (section, entries) in map {
        if entries.is_empty() {
            continue;
        }
        if !section.is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push('[');
            out.push_str(section);
            out.push_str("]\n");
        }
        for (k, v) in entries {
            out.push_str(k);
            out.push('=');
            out.push_str(&quote_ini_value(v));
            out.push('\n');
        }
    }
    out
}

fn get_str<'a>(map: &'a IniMap, section: &str, key: &str) -> Option<&'a str> {
    map.get(section)
        .and_then(|s| s.get(key))
        .map(String::as_str)
}

fn get_bool(map: &IniMap, section: &str, key: &str) -> Option<bool> {
    match get_str(map, section, key)?.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn get_u16(map: &IniMap, section: &str, key: &str) -> Option<u16> {
    get_str(map, section, key)?.trim().parse::<u16>().ok()
}

fn get_i64(map: &IniMap, section: &str, key: &str) -> Option<i64> {
    get_str(map, section, key)?.trim().parse::<i64>().ok()
}

fn set_val(map: &mut IniMap, section: &str, key: &str, value: String) {
    map.entry(section.to_string())
        .or_default()
        .insert(key.to_string(), value);
}

fn bool_str(b: bool) -> &'static str {
    if b { "true" } else { "false" }
}
