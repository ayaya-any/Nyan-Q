use crate::formatters::write_file_atomic;
use crate::paths::AppPaths;
use crate::types::{Profile, ProfileKind};
use base64::Engine;
use chrono::{DateTime, Utc};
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

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredProfile {
    id: String,
    name: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    url: String,
    #[serde(rename = "fileName")]
    file_name: String,
    #[serde(rename = "updatedAt", default)]
    updated_at: Option<String>,
    #[serde(default)]
    upload: f64,
    #[serde(default)]
    download: f64,
    #[serde(default)]
    total: f64,
    #[serde(rename = "expireAt", default)]
    expire_at: f64,
    #[serde(rename = "updateIntervalHours", default)]
    update_interval_hours: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProfilesCatalog {
    version: u32,
    active: String,
    profiles: Vec<StoredProfile>,
}

/// Manages profiles stored in `<dataDir>/profiles/profiles.json` and `profile-<id>.yaml`.
#[derive(Debug, Clone)]
pub struct ProfileStore {
    dir: PathBuf,
    profiles: Vec<Profile>,
    active_id: String,
}

impl ProfileStore {
    pub fn open(dir: impl Into<PathBuf>) -> Self {
        let mut store = Self {
            dir: dir.into(),
            profiles: Vec::new(),
            active_id: String::new(),
        };
        store.load();
        store
    }

    pub fn open_default() -> Self {
        Self::open(AppPaths::profiles_dir())
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn metadata_path(&self) -> PathBuf {
        self.dir.join("profiles.json")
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

    pub fn load(&mut self) {
        self.profiles.clear();
        self.active_id.clear();
        let meta_path = self.metadata_path();
        let Ok(raw) = std::fs::read_to_string(&meta_path) else {
            return;
        };
        let Ok(catalog) = serde_json::from_str::<ProfilesCatalog>(&raw) else {
            return;
        };

        let mut dirty = false;
        self.active_id = catalog.active;

        for item in catalog.profiles {
            if item.id.trim().is_empty() || item.file_name.trim().is_empty() {
                dirty = true;
                continue;
            }
            let file_path = self.dir.join(&item.file_name);
            if item.kind.eq_ignore_ascii_case("builtin") {
                let _ = std::fs::remove_file(&file_path);
                if self.active_id == item.id {
                    self.active_id.clear();
                }
                dirty = true;
                continue;
            }
            if !file_path.is_file() {
                dirty = true;
                continue;
            }
            let kind = if item.kind.eq_ignore_ascii_case("remote") {
                ProfileKind::Remote
            } else {
                ProfileKind::Local
            };
            let updated_at = item
                .updated_at
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.with_timezone(&Utc));
            let interval = clamp_interval(item.update_interval_hours);
            let active = item.id == self.active_id;
            self.profiles.push(Profile {
                id: item.id,
                name: sanitize_name(&item.name),
                kind,
                url: item.url,
                file_name: item.file_name,
                updated_at,
                upload: item.upload as i64,
                download: item.download as i64,
                total: item.total as i64,
                expire_at: item.expire_at as i64,
                update_interval_hours: interval,
                active,
            });
        }

        if self.ensure_active() || dirty {
            let _ = self.save_metadata();
        }
    }

    fn ensure_active(&mut self) -> bool {
        let mut changed = false;
        let has_active = !self.active_id.is_empty()
            && self.profiles.iter().any(|p| p.id == self.active_id);
        if !has_active {
            if let Some(first) = self.profiles.first() {
                self.active_id = first.id.clone();
            } else {
                self.active_id.clear();
            }
            changed = true;
        }
        for p in &mut self.profiles {
            p.active = p.id == self.active_id;
        }
        changed
    }

    pub fn save_metadata(&self) -> Result<(), String> {
        let catalog = ProfilesCatalog {
            version: 1,
            active: self.active_id.clone(),
            profiles: self
                .profiles
                .iter()
                .map(|p| StoredProfile {
                    id: p.id.clone(),
                    name: p.name.clone(),
                    kind: match p.kind {
                        ProfileKind::Remote => "remote".to_string(),
                        ProfileKind::Local => "local".to_string(),
                    },
                    url: p.url.clone(),
                    file_name: p.file_name.clone(),
                    updated_at: p
                        .updated_at
                        .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
                    upload: p.upload as f64,
                    download: p.download as f64,
                    total: p.total as f64,
                    expire_at: p.expire_at as f64,
                    update_interval_hours: p.update_interval_hours,
                })
                .collect(),
        };
        let bytes = serde_json::to_vec_pretty(&catalog)
            .map_err(|e| format!("序列化配置元数据失败：{e}"))?;
        write_file_atomic(&self.metadata_path(), &bytes)
            .map_err(|e| format!("写入 profiles.json 失败：{e}"))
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
            let truncated: String = base.chars().take(80usize.saturating_sub(suffix.len())).collect();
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
        let text = std::str::from_utf8(data).map_err(|_| "配置文件不是有效的 UTF-8 文本".to_string())?;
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
            return Err("未检测到 Clash / Mihomo YAML 配置字段（不支持纯 Base64 节点列表）".to_string());
        }
        Ok(())
    }

    pub fn import_local_file(&mut self, source: &Path, custom_name: Option<&str>) -> Result<Profile, String> {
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
        Self::validate_content(data)?;
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| format!("创建配置目录失败：{e}"))?;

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
        self.profiles.push(profile);
        if self.active_id.is_empty() {
            self.active_id = id.clone();
        }
        self.ensure_active();
        self.save_metadata()?;
        Ok(self.find(&id).cloned().expect("inserted profile"))
    }

    pub fn set_active(&mut self, id: &str) -> Result<Profile, String> {
        if !self.profiles.iter().any(|p| p.id == id) {
            return Err("未找到指定配置".to_string());
        }
        self.active_id = id.to_string();
        self.ensure_active();
        self.save_metadata()?;
        Ok(self.find(id).cloned().expect("active profile"))
    }

    pub fn rename_profile(&mut self, id: &str, new_name: &str) -> Result<Profile, String> {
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
        let Some(p) = self.profiles.iter_mut().find(|p| p.id == id) else {
            return Err("未找到指定配置".to_string());
        };
        p.name = cleaned;
        let cloned = p.clone();
        self.save_metadata()?;
        Ok(cloned)
    }

    pub fn update_remote_settings(
        &mut self,
        id: &str,
        new_name: &str,
        new_url: &str,
        update_interval_hours: u32,
    ) -> Result<Profile, String> {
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
        let Some(p) = self.profiles.iter_mut().find(|p| p.id == id) else {
            return Err("未找到指定配置".to_string());
        };
        p.name = cleaned;
        p.url = new_url.trim().to_string();
        p.update_interval_hours = clamp_interval(update_interval_hours);
        let cloned = p.clone();
        self.save_metadata()?;
        Ok(cloned)
    }

    pub fn set_update_interval(&mut self, id: &str, hours: u32) -> Result<Profile, String> {
        let Some(p) = self.profiles.iter_mut().find(|p| p.id == id) else {
            return Err("未找到指定配置".to_string());
        };
        p.update_interval_hours = clamp_interval(hours);
        let cloned = p.clone();
        self.save_metadata()?;
        Ok(cloned)
    }

    pub fn read_config_content(&self, id: &str) -> Result<String, String> {
        let Some(profile) = self.find(id) else {
            return Err("未找到指定配置".to_string());
        };
        let path = self.profile_path(profile);
        std::fs::read_to_string(&path).map_err(|e| format!("读取配置文件失败：{e}"))
    }

    pub fn save_config_content(&mut self, id: &str, content: &str) -> Result<Profile, String> {
        let normalized = if content.ends_with('\n') {
            content.to_string()
        } else {
            format!("{content}\n")
        };
        Self::validate_content(normalized.as_bytes())?;
        let Some(profile) = self.find(id).cloned() else {
            return Err("未找到指定配置".to_string());
        };
        let path = self.profile_path(&profile);
        write_file_atomic(&path, normalized.as_bytes())
            .map_err(|e| format!("写入配置文件失败：{e}"))?;
        if let Some(p) = self.profiles.iter_mut().find(|p| p.id == id) {
            p.updated_at = Some(Utc::now());
        }
        self.save_metadata()?;
        Ok(self.find(id).cloned().expect("saved profile"))
    }

    pub fn apply_remote_download(
        &mut self,
        id: &str,
        data: &[u8],
        user_info: Option<SubscriptionUserInfo>,
    ) -> Result<Profile, String> {
        Self::validate_content(data)?;
        let Some(profile) = self.find(id).cloned() else {
            return Err("未找到指定配置".to_string());
        };
        let path = self.profile_path(&profile);
        write_file_atomic(&path, data).map_err(|e| format!("写入订阅文件失败：{e}"))?;
        if let Some(p) = self.profiles.iter_mut().find(|p| p.id == id) {
            p.updated_at = Some(Utc::now());
            if let Some(ui) = user_info {
                p.upload = ui.upload;
                p.download = ui.download;
                p.total = ui.total;
                p.expire_at = ui.expire_at;
            }
        }
        self.save_metadata()?;
        Ok(self.find(id).cloned().expect("refreshed profile"))
    }

    pub fn delete_profile(&mut self, id: &str) -> Result<(), String> {
        let Some(pos) = self.profiles.iter().position(|p| p.id == id) else {
            return Err("未找到指定配置".to_string());
        };
        let removed = self.profiles.remove(pos);
        let _ = std::fs::remove_file(self.profile_path(&removed));
        if self.active_id == id {
            self.active_id.clear();
        }
        self.ensure_active();
        self.save_metadata()?;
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
