use std::path::{Path, PathBuf};
use std::sync::RwLock;

static DATA_DIR_OVERRIDE: RwLock<Option<PathBuf>> = RwLock::new(None);

pub const APP_NAME: &str = "Nyan-Q";
pub const REPOSITORY_URL: &str = "https://github.com/ayaya-any/Nyan-Q";
pub const KERNEL_REPOSITORY_URL: &str = "https://github.com/MetaCubeX/mihomo";
pub const LATEST_RELEASE_API_URL: &str =
    "https://api.github.com/repos/ayaya-any/Nyan-Q/releases/latest";

pub struct AppPaths;

impl AppPaths {
    pub fn set_data_dir_override(path: impl Into<PathBuf>) {
        let p = path.into();
        if let Ok(mut guard) = DATA_DIR_OVERRIDE.write() {
            *guard = Some(p);
        }
    }

    pub fn clear_data_dir_override() {
        if let Ok(mut guard) = DATA_DIR_OVERRIDE.write() {
            *guard = None;
        }
    }

    pub fn exe_dir() -> PathBuf {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
    }

    pub fn is_portable() -> bool {
        Self::exe_dir().join("portable.flag").exists()
    }

    pub fn data_dir() -> PathBuf {
        if let Ok(guard) = DATA_DIR_OVERRIDE.read()
            && let Some(overridden) = guard.as_ref()
        {
            return overridden.clone();
        }

        if let Ok(env_dir) = std::env::var("NYANQ_DATA_DIR") {
            let trimmed = env_dir.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
        if let Ok(env_dir) = std::env::var("CLASHQ_DATA_DIR") {
            let trimmed = env_dir.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }

        let exe_dir = Self::exe_dir();
        if exe_dir.join("portable.flag").exists() {
            return exe_dir.join("data");
        }

        let base = local_app_data_dir();
        let target = base.join("Nyan-Q");
        let legacy = base.join("Clash-Q");
        if !target.exists() && legacy.exists() {
            if std::fs::rename(&legacy, &target).is_ok() {
                return target;
            }
            return legacy;
        }
        target
    }

    pub fn profiles_dir() -> PathBuf {
        Self::data_dir().join("profiles")
    }

    pub fn scripts_dir() -> PathBuf {
        Self::data_dir().join("scripts")
    }

    pub fn runtime_dir() -> PathBuf {
        Self::data_dir().join("runtime")
    }

    pub fn runtime_config_file() -> PathBuf {
        Self::runtime_dir().join("config.yaml")
    }

    pub fn candidate_config_file() -> PathBuf {
        Self::runtime_dir().join("config.candidate.yaml")
    }

    pub fn core_log_file() -> PathBuf {
        Self::runtime_dir().join("core.log")
    }

    pub fn updates_dir() -> PathBuf {
        Self::data_dir().join("updates")
    }

    pub fn settings_file() -> PathBuf {
        Self::data_dir().join("settings.ini")
    }

    pub fn log_file() -> PathBuf {
        Self::data_dir().join("nyan-q.log")
    }

    pub fn instance_lock_file() -> PathBuf {
        Self::data_dir().join("instance.lock")
    }

    pub fn ensure_directories() -> std::io::Result<()> {
        std::fs::create_dir_all(Self::data_dir())?;
        std::fs::create_dir_all(Self::profiles_dir())?;
        std::fs::create_dir_all(Self::scripts_dir())?;
        std::fs::create_dir_all(Self::runtime_dir())?;
        Ok(())
    }

    pub fn bundled_core_path() -> Option<PathBuf> {
        let exe_candidate = Self::exe_dir().join("mihomo.exe");
        if exe_candidate.is_file() {
            return Some(exe_candidate);
        }
        // Development fallback: repo third_party/mihomo/mihomo.exe
        if let Ok(cwd) = std::env::current_dir() {
            let dev_candidate = cwd.join("third_party").join("mihomo").join("mihomo.exe");
            if dev_candidate.is_file() {
                return Some(dev_candidate);
            }
        }
        None
    }

    pub fn resolve_core_path(preferred: &str) -> Option<PathBuf> {
        let trimmed = preferred.trim();
        if !trimmed.is_empty() {
            let path = PathBuf::from(trimmed);
            if path.is_file() {
                return std::fs::canonicalize(&path).ok().or(Some(path));
            }
            // Do not silently fall back when user explicitly specified an invalid path
            return None;
        }

        if let Some(bundled) = Self::bundled_core_path() {
            return Some(bundled);
        }

        find_in_path("mihomo.exe").or_else(|| find_in_path("mihomo"))
    }
}

fn local_app_data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("LOCALAPPDATA")
        && !dir.trim().is_empty()
    {
        return PathBuf::from(dir);
    }
    if let Ok(home) = std::env::var("USERPROFILE")
        && !home.trim().is_empty()
    {
        return PathBuf::from(home).join("AppData").join("Local");
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return PathBuf::from(home);
    }
    PathBuf::from(".")
}

fn find_in_path(exe_name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}
