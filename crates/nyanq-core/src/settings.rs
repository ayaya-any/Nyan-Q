use crate::formatters::write_file_atomic;
use crate::paths::AppPaths;
use crate::types::{
    AppSettings, DEFAULT_CONTROLLER_PORT, DEFAULT_DELAY_TEST_URL, DEFAULT_MIXED_PORT,
};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Default, Serialize, Deserialize)]
struct StoredSettings {
    settings: AppSettings,
    window_bounds: Option<(f32, f32, f32, f32)>,
}

/// Application settings and window placement stored in `settings.json`.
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

    fn read_saved(&self) -> io::Result<StoredSettings> {
        let bytes = std::fs::read(&self.path)?;
        serde_json::from_slice(&bytes).map_err(io::Error::from)
    }

    fn read(&self) -> io::Result<StoredSettings> {
        match self.read_saved() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(StoredSettings::default()),
            result => result,
        }
    }

    fn write(&self, stored: &StoredSettings) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(stored)?;
        write_file_atomic(&self.path, &bytes)
    }

    pub fn load(&self) -> AppSettings {
        normalize_settings(self.read().unwrap_or_default().settings)
    }

    pub fn load_for_startup(&self, sync_registry: bool) -> (AppSettings, Option<String>) {
        self.load_for_startup_with(|enabled| {
            if sync_registry {
                Self::apply_launch_at_login(enabled)?;
            }
            Ok(())
        })
    }

    fn load_for_startup_with(
        &self,
        sync_login: impl FnOnce(bool) -> Result<(), String>,
    ) -> (AppSettings, Option<String>) {
        match self.read_saved() {
            Ok(saved) => {
                let settings = normalize_settings(saved.settings);
                let error = sync_login(settings.auto_launch).err();
                (settings, error)
            }
            Err(error) => {
                let message = (error.kind() != io::ErrorKind::NotFound)
                    .then(|| format!("读取设置失败：{error}"));
                (normalize_settings(AppSettings::default()), message)
            }
        }
    }

    pub fn save(&self, settings: &AppSettings) -> io::Result<()> {
        let mut stored = self.read()?;
        stored.settings = normalize_settings(settings.clone());
        self.write(&stored)
    }

    pub fn load_window_bounds(&self) -> Option<(f32, f32, f32, f32)> {
        let (x, y, w, h) = self.read().ok()?.window_bounds?;
        ([x, y, w, h].into_iter().all(f32::is_finite) && w >= 600.0 && h >= 400.0)
            .then_some((x, y, w, h))
    }

    pub fn save_window_bounds(&self, x: f32, y: f32, w: f32, h: f32) -> io::Result<()> {
        let mut stored = self.read()?;
        stored.window_bounds = Some((x, y, w, h));
        self.write(&stored)
    }

    pub fn apply_launch_at_login(enabled: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            let exe = std::env::current_exe().map_err(|e| format!("无法获取当前程序路径：{e}"))?;
            crate::windows_startup::reconcile(&exe, Some(enabled)).map_err(|e| {
                let action = if enabled { "启用" } else { "关闭" };
                format!("{action}开机启动失败：{e}")
            })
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

fn normalize_settings(mut settings: AppSettings) -> AppSettings {
    if settings.mixed_port == 0 {
        settings.mixed_port = DEFAULT_MIXED_PORT;
    }
    if settings.controller_port == 0 {
        settings.controller_port = DEFAULT_CONTROLLER_PORT;
    }
    if settings.controller_port == settings.mixed_port {
        settings.controller_port = if settings.mixed_port == DEFAULT_CONTROLLER_PORT {
            DEFAULT_CONTROLLER_PORT + 1
        } else {
            DEFAULT_CONTROLLER_PORT
        };
    }

    settings.secret = settings.secret.trim().to_string();
    if settings.secret.is_empty() {
        settings.secret = SettingsStore::create_secret();
    }
    settings.delay_test_url = settings.delay_test_url.trim().to_string();
    if settings.delay_test_url.is_empty() {
        settings.delay_test_url = DEFAULT_DELAY_TEST_URL.to_string();
    }
    settings.core_path = settings.core_path.trim().to_string();
    settings.skipped_update_version = settings.skipped_update_version.trim().to_string();
    settings.update_etag = settings.update_etag.trim().to_string();
    settings.mode = normalize_mode(&settings.mode);
    settings.log_level = normalize_core_log_level(&settings.log_level);
    settings.app_log_level = normalize_app_log_level(&settings.app_log_level);
    settings.theme = normalize_theme(&settings.theme);
    settings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_sync_requires_saved_settings_and_reports_registry_failures() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let store = SettingsStore::new(&path);

        let (settings, error) = store.load_for_startup_with(|_| panic!("settings file missing"));
        assert!(!settings.auto_launch);
        assert!(error.is_none());

        let malformed = b"{unfinished";
        std::fs::write(&path, malformed).unwrap();
        let (settings, error) = store.load_for_startup_with(|_| panic!("settings file unreadable"));
        assert!(!settings.auto_launch);
        assert!(error.unwrap().contains("读取设置失败"));
        assert_eq!(std::fs::read(&path).unwrap(), malformed);

        std::fs::remove_file(&path).unwrap();
        store
            .save(&AppSettings {
                auto_launch: true,
                ..Default::default()
            })
            .unwrap();
        let (settings, error) = store.load_for_startup_with(|enabled| {
            assert!(enabled);
            Err("无法更新注册表".to_string())
        });
        assert!(settings.auto_launch);
        assert_eq!(error.as_deref(), Some("无法更新注册表"));
    }
}
