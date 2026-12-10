use crate::formatters::write_file_atomic;
use crate::paths::AppPaths;
use crate::types::{Profile, ProfileKind};
use base64::Engine;
use chrono::Utc;
use futures_util::StreamExt;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;
use url::Url;

pub const MAX_PROFILE_SIZE: usize = 16 * 1024 * 1024;
pub const MAX_UPDATE_INTERVAL_HOURS: u32 = 24 * 30;
const SUBSCRIPTION_USER_AGENT: &str = "clash-verge/v2.0.3";

const CATALOG_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct ProfilesCatalog {
    version: u32,
    active_id: String,
    profiles: Vec<Profile>,
}

/// Manages the profile catalog and per-profile YAML files in the profiles directory.
#[derive(Debug, Clone)]
pub struct ProfileStore {
    dir: PathBuf,
    profiles: Vec<Profile>,
    active_id: String,
    load_error: Option<String>,
}

impl ProfileStore {
    pub fn open(dir: impl Into<PathBuf>) -> Self {
        let mut store = Self {
            dir: dir.into(),
            profiles: Vec::new(),
            active_id: String::new(),
            load_error: None,
        };
        let _ = store.load();
        store
    }

    pub fn open_default() -> Self {
        Self::open(AppPaths::profiles_dir())
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn metadata_path(&self) -> PathBuf {
        self.dir.join("catalog.json")
    }

    pub fn profile_path(&self, profile: &Profile) -> PathBuf {
        self.dir.join(&profile.file_name)
    }

    pub fn profiles(&self) -> &[Profile] {
        &self.profiles
    }

    pub fn active_id(&self) -> &str {
        &self.active_id
    }

    pub fn active_profile(&self) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == self.active_id)
    }

    pub fn find(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    pub fn load(&mut self) -> Result<(), String> {
        let result = self.load_catalog();
        self.load_error = result.as_ref().err().cloned();
        result
    }

    fn load_catalog(&mut self) -> Result<(), String> {
        let raw = match std::fs::read(self.metadata_path()) {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.profiles.clear();
                self.active_id.clear();
                return Ok(());
            }
            Err(error) => return Err(format!("读取配置目录索引失败：{error}")),
        };
        let catalog: ProfilesCatalog = serde_json::from_slice(&raw)
            .map_err(|error| format!("解析配置目录索引失败：{error}"))?;
        if catalog.version != CATALOG_VERSION {
            return Err(format!("不支持的配置目录索引版本：{}", catalog.version));
        }

        let mut profiles = Vec::with_capacity(catalog.profiles.len());
        for mut profile in catalog.profiles {
            if profile.id.is_empty() || profile.file_name.is_empty() {
                continue;
            }
            match std::fs::metadata(self.profile_path(&profile)) {
                Ok(metadata) if metadata.is_file() => {}
                Ok(_) => continue,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(format!("检查配置文件失败：{error}")),
            }
            profile.name = sanitize_name(&profile.name);
            profile.update_interval_hours = clamp_interval(profile.update_interval_hours);
            profiles.push(profile);
        }
        self.active_id = catalog.active_id;
        self.profiles = profiles;
        self.ensure_active();
        Ok(())
    }

    fn ensure_catalog_loaded(&mut self) -> Result<(), String> {
        if self.load_error.is_some() {
            self.load()?;
        }
        Ok(())
    }

    fn ensure_active(&mut self) {
        if self.find(&self.active_id).is_none() {
            self.active_id = self
                .profiles
                .first()
                .map_or_else(String::new, |p| p.id.clone());
        }
        for p in &mut self.profiles {
            p.active = p.id == self.active_id;
        }
    }

    fn commit_catalog<T>(&mut self, edit: impl FnOnce(&mut Self) -> T) -> Result<T, String> {
        let mut draft = self.clone();
        let result = edit(&mut draft);
        let catalog = ProfilesCatalog {
            version: CATALOG_VERSION,
            active_id: draft.active_id.clone(),
            profiles: draft.profiles.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&catalog)
            .map_err(|e| format!("序列化配置元数据失败：{e}"))?;
        write_file_atomic(&self.metadata_path(), &bytes)
            .map_err(|e| format!("写入配置目录索引失败：{e}"))?;
        *self = draft;
        Ok(result)
    }

    pub fn unique_name(&self, desired: &str, exclude_id: Option<&str>) -> String {
        let base = sanitize_name(desired);
        let exists = |candidate: &str| {
            self.profiles.iter().any(|p| {
                exclude_id != Some(p.id.as_str()) && p.name.eq_ignore_ascii_case(candidate)
            })
        };
        if !exists(&base) {
            return base;
        }
        for idx in 2..1000 {
            let suffix = format!(" ({idx})");
            let truncated: String = base
                .chars()
                .take(80usize.saturating_sub(suffix.len()))
                .collect();
            let candidate = format!("{truncated}{suffix}");
            if !exists(&candidate) {
                return candidate;
            }
        }
        format!("{base} ({})", uuid::Uuid::new_v4().simple())
    }

    pub fn validate_content(data: &[u8]) -> Result<(), String> {
        if data.is_empty() {
            return Err("配置文件为空".to_string());
        }
        if data.len() > MAX_PROFILE_SIZE {
            return Err("配置文件超过 16 MB 限制".to_string());
        }
        let text =
            std::str::from_utf8(data).map_err(|_| "配置文件不是有效的 UTF-8 文本".to_string())?;
        let trimmed = text.trim_start_matches('\u{FEFF}').trim();
        if trimmed.is_empty() {
            return Err("配置文件内容为空".to_string());
        }
        if trimmed.starts_with('<') {
            return Err("返回内容疑似 HTML 页面，而非 Clash/Mihomo YAML 配置".to_string());
        }
        static ROOT_KEY_RE: OnceLock<Regex> = OnceLock::new();
        let re = ROOT_KEY_RE.get_or_init(|| {
            Regex::new(r"(?m)^\s*(proxies|proxy-groups|proxy-providers|rules|mixed-port|port)\s*:")
                .expect("valid profile regex")
        });
        if !re.is_match(trimmed) {
            return Err(
                "未检测到 Clash / Mihomo YAML 配置字段（不支持纯 Base64 节点列表）".to_string(),
            );
        }
        Ok(())
    }

    pub fn import_local_file(
        &mut self,
        source: &Path,
        custom_name: Option<&str>,
    ) -> Result<Profile, String> {
        let data = std::fs::read(source).map_err(|e| format!("读取本地文件失败：{e}"))?;
        let fallback = source
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("本地配置");
        let desired = custom_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback);
        self.import_raw_content(desired, &data, ProfileKind::Local, "", 0, None)
    }

    pub fn import_raw_content(
        &mut self,
        name: &str,
        data: &[u8],
        kind: ProfileKind,
        url: &str,
        update_interval_hours: u32,
        user_info: Option<SubscriptionUserInfo>,
    ) -> Result<Profile, String> {
        self.ensure_catalog_loaded()?;
        Self::validate_content(data)?;
        std::fs::create_dir_all(&self.dir).map_err(|e| format!("创建配置目录失败：{e}"))?;

        let id = uuid::Uuid::new_v4().simple().to_string()[..12].to_string();
        let file_name = format!("profile-{id}.yaml");
        let target = self.dir.join(&file_name);
        write_file_atomic(&target, data).map_err(|e| format!("保存配置文件失败：{e}"))?;

        let unique = self.unique_name(name, None);
        let ui = user_info.unwrap_or_default();
        let profile = Profile {
            id: id.clone(),
            name: unique,
            kind,
            url: url.trim().to_string(),
            file_name,
            updated_at: Some(Utc::now()),
            upload: ui.upload,
            download: ui.download,
            total: ui.total,
            expire_at: ui.expire_at,
            update_interval_hours: if kind == ProfileKind::Remote {
                clamp_interval(update_interval_hours)
            } else {
                0
            },
            active: false,
        };
        let result = self.commit_catalog(|draft| {
            draft.profiles.push(profile);
            draft.active_id = id;
            draft.ensure_active();
            draft.profiles.last().cloned().expect("inserted profile")
        });
        if result.is_err() {
            let _ = std::fs::remove_file(&target);
        }
        result
    }

    pub fn set_active(&mut self, id: &str) -> Result<Profile, String> {
        self.ensure_catalog_loaded()?;
        let index = self.profile_index(id)?;
        self.commit_catalog(|draft| {
            draft.active_id = id.to_string();
            draft.ensure_active();
            draft.profiles[index].clone()
        })
    }

    fn profile_index(&self, id: &str) -> Result<usize, String> {
        self.profiles
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| "未找到指定配置".to_string())
    }

    fn commit_profile(
        &mut self,
        index: usize,
        edit: impl FnOnce(&mut Profile),
    ) -> Result<Profile, String> {
        self.commit_catalog(|draft| {
            let profile = &mut draft.profiles[index];
            edit(profile);
            profile.clone()
        })
    }

    pub fn rename_profile(&mut self, id: &str, new_name: &str) -> Result<Profile, String> {
        self.ensure_catalog_loaded()?;
        let cleaned = sanitize_name(new_name);
        if cleaned.is_empty() || new_name.trim().is_empty() {
            return Err("配置名称不能为空".to_string());
        }
        if self
            .profiles
            .iter()
            .any(|p| p.id != id && p.name.eq_ignore_ascii_case(&cleaned))
        {
            return Err(format!("已存在名为“{cleaned}”的配置"));
        }
        let index = self.profile_index(id)?;
        self.commit_profile(index, |p| p.name = cleaned)
    }

    pub fn update_remote_settings(
        &mut self,
        id: &str,
        new_name: &str,
        new_url: &str,
        update_interval_hours: u32,
    ) -> Result<Profile, String> {
        self.ensure_catalog_loaded()?;
        validate_subscription_url(new_url)?;
        let cleaned = sanitize_name(new_name);
        if new_name.trim().is_empty() {
            return Err("配置名称不能为空".to_string());
        }
        if self
            .profiles
            .iter()
            .any(|p| p.id != id && p.name.eq_ignore_ascii_case(&cleaned))
        {
            return Err(format!("已存在名为“{cleaned}”的配置"));
        }
        let index = self.profile_index(id)?;
        self.commit_profile(index, |p| {
            p.name = cleaned;
            p.url = new_url.trim().to_string();
            p.update_interval_hours = clamp_interval(update_interval_hours);
        })
    }

    pub fn set_update_interval(&mut self, id: &str, hours: u32) -> Result<Profile, String> {
        self.ensure_catalog_loaded()?;
        let index = self.profile_index(id)?;
        self.commit_profile(index, |p| p.update_interval_hours = clamp_interval(hours))
    }

    pub fn read_config_content(&self, id: &str) -> Result<String, String> {
        let Some(profile) = self.find(id) else {
            return Err("未找到指定配置".to_string());
        };
        let path = self.profile_path(profile);
        std::fs::read_to_string(&path).map_err(|e| format!("读取配置文件失败：{e}"))
    }

    pub fn save_config_content(&mut self, id: &str, content: &str) -> Result<Profile, String> {
        self.ensure_catalog_loaded()?;
        let normalized = if content.ends_with('\n') {
            content.to_string()
        } else {
            format!("{content}\n")
        };
        Self::validate_content(normalized.as_bytes())?;
        let index = self.profile_index(id)?;
        self.replace_yaml(index, normalized.as_bytes(), |_| {})
    }

    pub fn apply_remote_download(
        &mut self,
        id: &str,
        data: &[u8],
        user_info: Option<SubscriptionUserInfo>,
    ) -> Result<Profile, String> {
        self.ensure_catalog_loaded()?;
        Self::validate_content(data)?;
        let index = self.profile_index(id)?;
        // A successful subscription refresh replaces the local YAML, including any edits saved while downloading.
        self.replace_yaml(index, data, |p| {
            if let Some(ui) = user_info {
                p.upload = ui.upload;
                p.download = ui.download;
                p.total = ui.total;
                p.expire_at = ui.expire_at;
            }
        })
    }

    fn replace_yaml(
        &mut self,
        index: usize,
        data: &[u8],
        edit: impl FnOnce(&mut Profile),
    ) -> Result<Profile, String> {
        let previous_file = self.profiles[index].file_name.clone();
        let file_name = format!("profile-{}.yaml", uuid::Uuid::new_v4().simple());
        let candidate = self.dir.join(&file_name);
        // Publishing the catalog switches the YAML and its metadata together.
        write_file_atomic(&candidate, data).map_err(|e| format!("写入配置文件失败：{e}"))?;
        let result = self.commit_profile(index, |profile| {
            profile.file_name = file_name;
            profile.updated_at = Some(Utc::now());
            edit(profile);
        });
        if result.is_err() {
            let _ = std::fs::remove_file(candidate);
        } else if self.profiles.iter().all(|p| p.file_name != previous_file) {
            let _ = std::fs::remove_file(self.dir.join(previous_file));
        }
        result
    }

    pub fn delete_profile(&mut self, id: &str) -> Result<(), String> {
        self.ensure_catalog_loaded()?;
        let index = self.profile_index(id)?;
        let removed = self.commit_catalog(|draft| {
            let removed = draft.profiles.remove(index);
            draft.ensure_active();
            removed
        })?;
        let _ = std::fs::remove_file(self.profile_path(&removed));
        Ok(())
    }

    pub fn sorted_profiles(&self) -> Vec<Profile> {
        let mut items = self.profiles.clone();
        items.sort_by(|a, b| {
            b.active
                .cmp(&a.active)
                .then_with(|| b.updated_at.cmp(&a.updated_at))
        });
        items
    }
}

#[derive(Debug, Clone, Default)]
pub struct SubscriptionUserInfo {
    pub upload: i64,
    pub download: i64,
    pub total: i64,
    pub expire_at: i64,
}

#[derive(Debug, Clone)]
pub struct DownloadedSubscription {
    pub bytes: Vec<u8>,
    pub title: Option<String>,
    pub user_info: Option<SubscriptionUserInfo>,
}

pub fn validate_subscription_url(raw: &str) -> Result<Url, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请输入订阅地址".to_string());
    }
    let url = Url::parse(trimmed).map_err(|_| "订阅地址格式无效".to_string())?;
    match url.scheme() {
        "http" | "https" if url.host_str().is_some() => Ok(url),
        _ => Err("仅支持 http 或 https 订阅地址".to_string()),
    }
}

pub async fn download_subscription(raw_url: &str) -> Result<DownloadedSubscription, String> {
    let url = validate_subscription_url(raw_url)?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .user_agent(SUBSCRIPTION_USER_AGENT)
        .redirect(reqwest::redirect::Policy::limited(5))
        .build()
        .map_err(|e| format!("初始化网络客户端失败：{e}"))?;

    let resp = client
        .get(url)
        .header(
            reqwest::header::ACCEPT,
            "application/yaml, text/yaml, text/plain, */*",
        )
        .send()
        .await
        .map_err(|e| format!("下载订阅失败：{e}"))?;

    let status = resp.status();
    if !status.is_success() {
        return Err(format!("订阅服务器返回 HTTP {}", status.as_u16()));
    }

    let title = resp
        .headers()
        .get("profile-title")
        .and_then(|v| v.to_str().ok())
        .and_then(parse_profile_title);

    let user_info = resp
        .headers()
        .get("subscription-userinfo")
        .and_then(|v| v.to_str().ok())
        .map(parse_subscription_userinfo);

    let mut bytes = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("读取订阅数据失败：{e}"))?;
        if bytes.len() + chunk.len() > MAX_PROFILE_SIZE {
            return Err("订阅内容超过 16 MB 限制".to_string());
        }
        bytes.extend_from_slice(&chunk);
    }

    ProfileStore::validate_content(&bytes)?;
    Ok(DownloadedSubscription {
        bytes,
        title,
        user_info,
    })
}

pub fn parse_profile_title(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed
        .strip_prefix("base64:")
        .or_else(|| trimmed.strip_prefix("BASE64:"))
        .or_else(|| {
            if trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("base64:") {
                Some(&trimmed[7..])
            } else {
                None
            }
        })
    {
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(rest.trim())
            .ok()?;
        let s = String::from_utf8(decoded).ok()?;
        let cleaned = sanitize_name(&s);
        if cleaned.is_empty() {
            None
        } else {
            Some(cleaned)
        }
    } else {
        let cleaned = sanitize_name(trimmed);
        if cleaned.is_empty() {
            None
        } else {
            Some(cleaned)
        }
    }
}

pub fn parse_subscription_userinfo(raw: &str) -> SubscriptionUserInfo {
    let mut info = SubscriptionUserInfo::default();
    for part in raw.split(';') {
        if let Some((k, v)) = part.split_once('=') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().parse::<i64>().unwrap_or(0);
            match key.as_str() {
                "upload" => info.upload = val,
                "download" => info.download = val,
                "total" => info.total = val,
                "expire" => info.expire_at = val,
                _ => {}
            }
        }
    }
    info
}

fn sanitize_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|&c| c != '\r' && c != '\n')
        .collect::<String>()
        .trim()
        .chars()
        .take(80)
        .collect();
    if cleaned.is_empty() {
        "未命名配置".to_string()
    } else {
        cleaned
    }
}

fn clamp_interval(hours: u32) -> u32 {
    if hours == 0 {
        0
    } else {
        hours.clamp(1, MAX_UPDATE_INTERVAL_HOURS)
    }
}
