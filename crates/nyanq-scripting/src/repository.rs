use crate::downloader::ScriptDownloadOutcome;
use crate::types::{
    CATALOG_VERSION, MAX_SCRIPT_SIZE, MAX_VERSIONS, ScriptBinding, ScriptLogEntry, ScriptLogLevel,
    ScriptMetadata, ScriptScope, ScriptSettings, ScriptSourceKind, ScriptStep, ScriptVersion,
};
use chrono::{DateTime, TimeDelta, Utc};
use nyanq_core::formatters::{sha256_hex, write_file_atomic};
use nyanq_core::paths::AppPaths;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

const LOG_ROTATE_BYTES: u64 = 1024 * 1024;

pub enum RemoteCheckResult {
    Skipped,
    Unchanged,
    Updated(Box<ScriptMetadata>),
}

struct RemoteCheckMetadata {
    etag: Option<String>,
    last_modified: Option<String>,
    error: Option<String>,
}

impl RemoteCheckMetadata {
    fn apply(self, script: &mut ScriptMetadata) {
        script.last_checked_at = Some(Utc::now());
        if let Some(etag) = self.etag {
            script.etag = etag;
        }
        if let Some(last_modified) = self.last_modified {
            script.last_modified = last_modified;
        }
        if let Some(error) = self.error {
            script.last_error = error;
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ScriptsCatalog {
    version: u32,
    #[serde(default)]
    settings: ScriptSettings,
    #[serde(default)]
    scripts: Vec<ScriptMetadata>,
    #[serde(default)]
    bindings: Vec<ScriptBinding>,
}

/// Manages `<dataDir>/scripts/` (`catalog.json`, `files/`, `versions/`, `script.log`).
#[derive(Debug, Clone)]
pub struct ScriptRepository {
    root: PathBuf,
    load_error: Option<String>,
    settings: ScriptSettings,
    scripts: Vec<ScriptMetadata>,
    bindings: Vec<ScriptBinding>,
    logs: Vec<ScriptLogEntry>,
}

impl ScriptRepository {
    pub fn open(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let mut repo = Self {
            root,
            load_error: None,
            settings: ScriptSettings::default(),
            scripts: Vec::new(),
            bindings: Vec::new(),
            logs: Vec::new(),
        };
        let _ = repo.ensure_dirs();
        let _ = repo.load();
        repo.load_logs();
        repo
    }

    pub fn open_default() -> Self {
        Self::open(AppPaths::scripts_dir())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    pub fn ensure_dirs(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.root)?;
        std::fs::create_dir_all(self.files_dir())?;
        std::fs::create_dir_all(self.versions_root())?;
        std::fs::create_dir_all(self.root.join("tmp"))?;
        Ok(())
    }

    pub fn catalog_path(&self) -> PathBuf {
        self.root.join("catalog.json")
    }

    pub fn files_dir(&self) -> PathBuf {
        self.root.join("files")
    }

    pub fn versions_root(&self) -> PathBuf {
        self.root.join("versions")
    }

    pub fn script_content_path(&self, id: &str) -> PathBuf {
        self.files_dir().join(format!("script-{id}.js"))
    }

    pub fn script_version_path(&self, script_id: &str, version_id: &str) -> PathBuf {
        self.versions_root()
            .join(script_id)
            .join(format!("{version_id}.js"))
    }

    pub fn log_file_path(&self) -> PathBuf {
        self.root.join("script.log")
    }

    pub fn settings(&self) -> &ScriptSettings {
        &self.settings
    }

    pub fn scripts(&self) -> &[ScriptMetadata] {
        &self.scripts
    }

    pub fn next_due_update(&self, now: DateTime<Utc>) -> Option<&ScriptMetadata> {
        if !self.settings.auto_update_enabled {
            return None;
        }
        self.scripts
            .iter()
            .filter(|script| {
                script.is_remote()
                    && script.enabled
                    && script.auto_update
                    && !script.url.trim().is_empty()
                    && script.update_interval_hours > 0
                    && script.last_checked_at.is_none_or(|checked| {
                        now - checked >= TimeDelta::hours(i64::from(script.update_interval_hours))
                    })
            })
            .min_by_key(|script| script.last_checked_at)
    }

    pub fn bindings(&self) -> &[ScriptBinding] {
        &self.bindings
    }

    pub fn logs(&self) -> &[ScriptLogEntry] {
        &self.logs
    }

    pub fn find(&self, id: &str) -> Option<&ScriptMetadata> {
        self.scripts.iter().find(|s| s.id == id)
    }

    pub fn sorted_scripts(&self) -> Vec<ScriptMetadata> {
        let mut items = self.scripts.clone();
        items.sort_by(|a, b| {
            a.order
                .cmp(&b.order)
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        });
        items
    }

    pub fn load(&mut self) -> Result<(), String> {
        let result = self.load_catalog();
        self.load_error = result.as_ref().err().cloned();
        result
    }

    fn load_catalog(&mut self) -> Result<(), String> {
        let raw = match std::fs::read_to_string(self.catalog_path()) {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(format!("读取 catalog.json 失败：{error}")),
        };
        let catalog: ScriptsCatalog =
            serde_json::from_str(&raw).map_err(|e| format!("解析 catalog.json 失败：{e}"))?;
        if catalog.version != CATALOG_VERSION {
            return Err(format!("不支持的 catalog.json 版本：{}", catalog.version));
        }

        let settings = catalog.settings.clamped();
        let mut scripts = Vec::new();
        let mut known_ids = HashSet::new();

        for mut s in catalog.scripts {
            if !is_valid_script_id(&s.id) {
                continue;
            }
            s.file_name = format!("script-{}.js", s.id);
            s.update_interval_hours = s.update_interval_hours.clamp(1, 720);
            s.name = sanitize_script_name(&s.name);

            // Check content file on disk
            let content_path = self.script_content_path(&s.id);
            match std::fs::read(&content_path) {
                Ok(bytes) => {
                    let actual_hash = sha256_hex(&bytes);
                    if actual_hash != s.client_sha256
                        && !s.is_remote()
                        && s.expected_sha256.trim().is_empty()
                    {
                        s.client_sha256 = actual_hash;
                    }
                    // For remote or pinned scripts, keep stored client_sha256 so resolve_steps catches tampering
                }
                Err(_) => {
                    s.last_error = "脚本文件缺失".to_string();
                }
            }

            // Filter valid versions existing on disk
            s.versions.retain(|v| {
                is_valid_version_id(&v.id) && self.script_version_path(&s.id, &v.id).is_file()
            });
            let mut found_current = false;
            for v in &mut s.versions {
                if v.current && !found_current {
                    found_current = true;
                } else {
                    v.current = false;
                }
            }
            if !found_current && let Some(first) = s.versions.first_mut() {
                first.current = true;
            }

            known_ids.insert(s.id.clone());
            scripts.push(s);
        }

        let bindings = catalog
            .bindings
            .into_iter()
            .filter(|b| known_ids.contains(&b.script_id) && b.profile_id.len() <= 128)
            .collect();

        self.settings = settings;
        self.scripts = scripts;
        self.bindings = bindings;
        Ok(())
    }

    pub fn save_catalog(&self) -> Result<(), String> {
        self.ensure_catalog_loaded()?;
        let catalog = ScriptsCatalog {
            version: CATALOG_VERSION,
            settings: self.settings.clamped(),
            scripts: self.scripts.clone(),
            bindings: self.bindings.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&catalog)
            .map_err(|e| format!("序列化 catalog.json 失败：{e}"))?;
        write_file_atomic(&self.catalog_path(), &bytes)
            .map_err(|e| format!("写入 catalog.json 失败：{e}"))
    }

    fn ensure_catalog_loaded(&self) -> Result<(), String> {
        if let Some(error) = self.load_error() {
            return Err(format!("脚本目录未能加载，已保留原文件：{error}"));
        }
        Ok(())
    }

    pub fn update_settings(&mut self, settings: ScriptSettings) -> Result<(), String> {
        self.ensure_catalog_loaded()?;
        self.settings = settings.clamped();
        let cap = self.settings.log_retention;
        if self.logs.len() > cap {
            let drain = self.logs.len() - cap;
            self.logs.drain(..drain);
        }
        self.save_catalog()
    }

    pub fn unique_name(&self, desired: &str, exclude_id: Option<&str>) -> String {
        let base = sanitize_script_name(desired);
        let exists = |cand: &str| {
            self.scripts
                .iter()
                .any(|s| exclude_id != Some(s.id.as_str()) && s.name.eq_ignore_ascii_case(cand))
        };
        if !exists(&base) {
            return base;
        }
        for i in 2..1000 {
            let suffix = format!(" ({i})");
            let head: String = base
                .chars()
                .take(80usize.saturating_sub(suffix.len()))
                .collect();
            let cand = format!("{head}{suffix}");
            if !exists(&cand) {
                return cand;
            }
        }
        format!("{base} ({})", uuid::Uuid::new_v4().simple())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_script(
        &mut self,
        name: &str,
        content: &str,
        kind: ScriptSourceKind,
        source_path: &str,
        url: &str,
        trusted: bool,
        etag: &str,
        last_modified: &str,
    ) -> Result<ScriptMetadata, String> {
        self.ensure_catalog_loaded()?;
        let bytes = content.as_bytes();
        if bytes.is_empty() {
            return Err("脚本内容不能为空".to_string());
        }
        if bytes.len() > MAX_SCRIPT_SIZE {
            return Err("脚本超过 512 KiB 限制".to_string());
        }
        self.ensure_dirs()
            .map_err(|e| format!("创建脚本目录失败：{e}"))?;

        let id = uuid::Uuid::new_v4().simple().to_string();
        let sha = sha256_hex(bytes);
        let now = Utc::now();
        let version_id = self.next_version_id(&id, &sha);

        let version_path = self.script_version_path(&id, &version_id);
        let content_path = self.script_content_path(&id);
        write_file_atomic(&version_path, bytes)
            .map_err(|e| format!("写入脚本版本文件失败：{e}"))?;
        if let Err(e) = write_file_atomic(&content_path, bytes) {
            let _ = std::fs::remove_file(&version_path);
            return Err(format!("写入脚本文件失败：{e}"));
        }

        let next_order = self
            .scripts
            .iter()
            .map(|s| s.order)
            .max()
            .map(|m| m + 10)
            .unwrap_or(0);

        let meta = ScriptMetadata {
            id: id.clone(),
            name: self.unique_name(name, None),
            description: String::new(),
            kind,
            source_path: source_path.to_string(),
            url: url.trim().to_string(),
            file_name: format!("script-{id}.js"),
            enabled: true,
            order: next_order,
            auto_update: false,
            update_interval_hours: 24,
            etag: etag.to_string(),
            last_modified: last_modified.to_string(),
            client_sha256: sha.clone(),
            expected_sha256: String::new(),
            trusted,
            last_error: String::new(),
            created_at: Some(now),
            updated_at: Some(now),
            last_checked_at: if kind == ScriptSourceKind::Remote {
                Some(now)
            } else {
                None
            },
            versions: vec![ScriptVersion {
                id: version_id,
                sha256: sha,
                size: bytes.len(),
                saved_at: Some(now),
                source_url: url.trim().to_string(),
                note: "初始版本".to_string(),
                current: true,
            }],
        };

        self.scripts.push(meta.clone());
        // Default: global binding enabled
        self.set_global_binding_in_memory(&id, true);

        if let Err(e) = self.save_catalog() {
            self.scripts.retain(|s| s.id != id);
            self.bindings.retain(|b| b.script_id != id);
            let _ = std::fs::remove_file(&content_path);
            let _ = std::fs::remove_file(&version_path);
            return Err(e);
        }
        Ok(meta)
    }

    pub fn read_content(&self, id: &str) -> Result<String, String> {
        std::fs::read_to_string(self.script_content_path(id))
            .map_err(|e| format!("读取脚本内容失败：{e}"))
    }

    pub fn read_version_content(
        &self,
        script_id: &str,
        version_id: &str,
    ) -> Result<String, String> {
        std::fs::read_to_string(self.script_version_path(script_id, version_id))
            .map_err(|e| format!("读取历史版本失败：{e}"))
    }

    /// Atomic content update: writes version file -> content file -> catalog.json, rolls back on failure.
    pub fn update_content(
        &mut self,
        id: &str,
        content: &str,
        note: &str,
        clear_http_cache: bool,
    ) -> Result<(ScriptMetadata, bool), String> {
        self.update_content_inner(id, content, note, clear_http_cache, None)
    }

    fn update_content_inner(
        &mut self,
        id: &str,
        content: &str,
        note: &str,
        clear_http_cache: bool,
        remote_check: Option<RemoteCheckMetadata>,
    ) -> Result<(ScriptMetadata, bool), String> {
        self.ensure_catalog_loaded()?;
        let bytes = content.as_bytes();
        if bytes.is_empty() {
            return Err("脚本内容不能为空".to_string());
        }
        if bytes.len() > MAX_SCRIPT_SIZE {
            return Err("脚本超过 512 KiB 限制".to_string());
        }
        let sha = sha256_hex(bytes);
        let Some(idx) = self.scripts.iter().position(|s| s.id == id) else {
            return Err("未找到指定脚本".to_string());
        };
        if self.scripts[idx].client_sha256 == sha {
            if let Some(check) = remote_check {
                self.commit_remote_metadata(id, check)?;
            }
            return Ok((self.scripts[idx].clone(), false));
        }

        let content_path = self.script_content_path(id);
        let old_content = std::fs::read(&content_path).ok();
        let version_id = self.next_version_id(id, &sha);
        let version_path = self.script_version_path(id, &version_id);

        write_file_atomic(&version_path, bytes).map_err(|e| format!("写入脚本版本失败：{e}"))?;
        if let Err(e) = write_file_atomic(&content_path, bytes) {
            let _ = std::fs::remove_file(&version_path);
            return Err(format!("写入脚本文件失败：{e}"));
        }

        let old_meta = self.scripts[idx].clone();
        let now = Utc::now();
        let mut stale_versions = Vec::new();
        {
            let meta = &mut self.scripts[idx];
            meta.client_sha256 = sha.clone();
            meta.updated_at = Some(now);
            meta.last_error.clear();
            if clear_http_cache && meta.is_remote() {
                meta.etag.clear();
                meta.last_modified.clear();
            }
            if let Some(check) = remote_check {
                check.apply(meta);
            }
            for v in &mut meta.versions {
                v.current = false;
            }
            meta.versions.insert(
                0,
                ScriptVersion {
                    id: version_id.clone(),
                    sha256: sha,
                    size: bytes.len(),
                    saved_at: Some(now),
                    source_url: meta.url.clone(),
                    note: note.to_string(),
                    current: true,
                },
            );
            while meta.versions.len() > MAX_VERSIONS {
                if let Some(removed) = meta.versions.pop() {
                    stale_versions.push(removed.id);
                }
            }
        }

        if let Err(e) = self.save_catalog() {
            self.scripts[idx] = old_meta;
            if let Some(old_bytes) = old_content {
                let _ = write_file_atomic(&content_path, &old_bytes);
            }
            let _ = std::fs::remove_file(&version_path);
            return Err(e);
        }

        // Only remove evicted version files AFTER catalog.json committed
        for old_vid in stale_versions {
            let _ = std::fs::remove_file(self.script_version_path(id, &old_vid));
        }

        Ok((self.scripts[idx].clone(), true))
    }

    pub fn restore_version(
        &mut self,
        id: &str,
        version_id: &str,
    ) -> Result<ScriptMetadata, String> {
        let content = self.read_version_content(id, version_id)?;
        let short: String = version_id.chars().take(20).collect();
        let (meta, _) = self.update_content(id, &content, &format!("回滚到版本 {short}"), true)?;
        Ok(meta)
    }

    pub fn rename_script(&mut self, id: &str, new_name: &str) -> Result<ScriptMetadata, String> {
        self.ensure_catalog_loaded()?;
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err("脚本名称不能为空".to_string());
        }
        let cleaned = sanitize_script_name(trimmed);
        if self
            .scripts
            .iter()
            .any(|s| s.id != id && s.name.eq_ignore_ascii_case(&cleaned))
        {
            return Err(format!("已存在名为“{cleaned}”的脚本"));
        }
        let Some(s) = self.scripts.iter_mut().find(|s| s.id == id) else {
            return Err("未找到指定脚本".to_string());
        };
        s.name = cleaned;
        let cloned = s.clone();
        self.save_catalog()?;
        Ok(cloned)
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> Result<ScriptMetadata, String> {
        self.ensure_catalog_loaded()?;
        let Some(s) = self.scripts.iter_mut().find(|s| s.id == id) else {
            return Err("未找到指定脚本".to_string());
        };
        s.enabled = enabled;
        let cloned = s.clone();
        self.save_catalog()?;
        Ok(cloned)
    }

    pub fn set_auto_update(
        &mut self,
        id: &str,
        auto_update: bool,
    ) -> Result<ScriptMetadata, String> {
        self.ensure_catalog_loaded()?;
        let Some(s) = self.scripts.iter_mut().find(|s| s.id == id) else {
            return Err("未找到指定脚本".to_string());
        };
        s.auto_update = auto_update;
        let cloned = s.clone();
        self.save_catalog()?;
        Ok(cloned)
    }

    pub fn set_update_interval(&mut self, id: &str, hours: u32) -> Result<ScriptMetadata, String> {
        self.ensure_catalog_loaded()?;
        let Some(s) = self.scripts.iter_mut().find(|s| s.id == id) else {
            return Err("未找到指定脚本".to_string());
        };
        s.update_interval_hours = hours.clamp(1, 720);
        let cloned = s.clone();
        self.save_catalog()?;
        Ok(cloned)
    }

    pub fn set_expected_sha256(
        &mut self,
        id: &str,
        expected: &str,
    ) -> Result<ScriptMetadata, String> {
        self.ensure_catalog_loaded()?;
        let trimmed = expected.trim().to_ascii_lowercase();
        if !trimmed.is_empty()
            && (trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err("预期 SHA-256 必须为 64 位十六进制字符串或留空".to_string());
        }
        let Some(s) = self.scripts.iter_mut().find(|s| s.id == id) else {
            return Err("未找到指定脚本".to_string());
        };
        s.expected_sha256 = trimmed;
        let cloned = s.clone();
        self.save_catalog()?;
        Ok(cloned)
    }

    pub fn set_remote_check_meta(
        &mut self,
        id: &str,
        etag: Option<String>,
        last_modified: Option<String>,
        last_error: Option<String>,
    ) -> Result<(), String> {
        self.commit_remote_metadata(
            id,
            RemoteCheckMetadata {
                etag,
                last_modified,
                error: last_error,
            },
        )
    }

    fn commit_remote_metadata(
        &mut self,
        id: &str,
        check: RemoteCheckMetadata,
    ) -> Result<(), String> {
        let Some(index) = self.scripts.iter().position(|s| s.id == id) else {
            return Err("未找到指定脚本".to_string());
        };
        let before = self.scripts[index].clone();
        check.apply(&mut self.scripts[index]);
        if let Err(error) = self.save_catalog() {
            self.scripts[index] = before;
            return Err(error);
        }
        Ok(())
    }

    pub fn remote_check_is_current(&self, before: &ScriptMetadata, manual: bool) -> bool {
        self.find(&before.id).is_some_and(|current| {
            current.is_remote()
                && current.url == before.url
                && current.client_sha256 == before.client_sha256
                && current.current_version().map(|v| &v.id)
                    == before.current_version().map(|v| &v.id)
                && (manual
                    || (self.settings.auto_update_enabled
                        && current.enabled
                        && current.auto_update))
        })
    }

    pub fn apply_remote_download(
        &mut self,
        before: &ScriptMetadata,
        response: ScriptDownloadOutcome,
        manual: bool,
    ) -> Result<RemoteCheckResult, String> {
        if !self.remote_check_is_current(before, manual) {
            return Ok(RemoteCheckResult::Skipped);
        }
        let ScriptDownloadOutcome {
            not_modified,
            content,
            etag,
            last_modified,
        } = response;
        let check = RemoteCheckMetadata {
            etag: if not_modified {
                etag
            } else {
                Some(etag.unwrap_or_default())
            },
            last_modified: if not_modified {
                last_modified
            } else {
                Some(last_modified.unwrap_or_default())
            },
            error: Some(String::new()),
        };
        if not_modified {
            self.commit_remote_metadata(&before.id, check)?;
            return Ok(RemoteCheckResult::Unchanged);
        }
        let hash = sha256_hex(content.as_bytes());
        let note = format!("远程更新 {}", &hash[..12]);
        let (updated, changed) =
            self.update_content_inner(&before.id, &content, &note, false, Some(check))?;
        Ok(if changed {
            RemoteCheckResult::Updated(Box::new(updated))
        } else {
            RemoteCheckResult::Unchanged
        })
    }

    pub fn move_script(&mut self, id: &str, delta: i32) -> Result<bool, String> {
        self.ensure_catalog_loaded()?;
        let mut sorted = self.sorted_scripts();
        let Some(pos) = sorted.iter().position(|s| s.id == id) else {
            return Err("未找到指定脚本".to_string());
        };
        let target = if delta < 0 {
            if pos == 0 {
                return Ok(false);
            }
            pos - 1
        } else {
            if pos + 1 >= sorted.len() {
                return Ok(false);
            }
            pos + 1
        };
        sorted.swap(pos, target);
        for (i, item) in sorted.iter().enumerate() {
            if let Some(s) = self.scripts.iter_mut().find(|x| x.id == item.id) {
                s.order = (i as i32) * 10;
            }
        }
        self.save_catalog()?;
        Ok(true)
    }

    pub fn remove_script(&mut self, id: &str) -> Result<(), String> {
        let old_scripts = self.scripts.clone();
        let old_bindings = self.bindings.clone();
        self.scripts.retain(|s| s.id != id);
        self.bindings.retain(|b| b.script_id != id);
        if let Err(e) = self.save_catalog() {
            self.scripts = old_scripts;
            self.bindings = old_bindings;
            return Err(e);
        }
        let _ = std::fs::remove_file(self.script_content_path(id));
        let _ = std::fs::remove_dir_all(self.versions_root().join(id));
        Ok(())
    }

    // ---- Binding Management (ScriptBindingManager semantics) ----

    pub fn is_global(&self, script_id: &str) -> bool {
        self.bindings
            .iter()
            .any(|b| b.script_id == script_id && b.profile_id == "*" && b.enabled)
    }

    pub fn is_bound_to_profile(&self, script_id: &str, profile_id: &str) -> bool {
        if self.is_global(script_id) {
            !self
                .bindings
                .iter()
                .any(|b| b.script_id == script_id && b.profile_id == profile_id && !b.enabled)
        } else {
            self.bindings
                .iter()
                .any(|b| b.script_id == script_id && b.profile_id == profile_id && b.enabled)
        }
    }

    fn set_global_binding_in_memory(&mut self, script_id: &str, global: bool) {
        if global {
            self.bindings
                .retain(|b| !(b.script_id == script_id && (b.profile_id == "*" || b.enabled)));
            self.bindings.push(ScriptBinding {
                script_id: script_id.to_string(),
                profile_id: "*".to_string(),
                enabled: true,
            });
        } else {
            self.bindings
                .retain(|b| !(b.script_id == script_id && (b.profile_id == "*" || !b.enabled)));
        }
    }

    pub fn set_bindings(
        &mut self,
        script_id: &str,
        global: bool,
        enabled_profiles: &[String],
        all_profile_ids: &[String],
    ) -> Result<(), String> {
        self.ensure_catalog_loaded()?;
        self.bindings.retain(|b| b.script_id != script_id);
        if global {
            self.bindings.push(ScriptBinding {
                script_id: script_id.to_string(),
                profile_id: "*".to_string(),
                enabled: true,
            });
            for pid in all_profile_ids {
                if !enabled_profiles.iter().any(|e| e == pid) {
                    self.bindings.push(ScriptBinding {
                        script_id: script_id.to_string(),
                        profile_id: pid.clone(),
                        enabled: false,
                    });
                }
            }
        } else {
            for pid in enabled_profiles {
                self.bindings.push(ScriptBinding {
                    script_id: script_id.to_string(),
                    profile_id: pid.clone(),
                    enabled: true,
                });
            }
        }
        self.save_catalog()
    }

    pub fn retain_profiles(&mut self, known_profile_ids: &HashSet<String>) -> Result<(), String> {
        self.ensure_catalog_loaded()?;
        let before = self.bindings.len();
        self.bindings
            .retain(|b| b.profile_id == "*" || known_profile_ids.contains(&b.profile_id));
        if self.bindings.len() != before {
            self.save_catalog()?;
        }
        Ok(())
    }

    /// Resolves enabled scripts for `profile_id` with integrity verification:
    /// all Global scripts first (sorted by order/name/id), then Profile-specific scripts.
    pub fn resolve_steps(&self, profile_id: &str) -> Vec<ScriptStep> {
        let mut globals = Vec::new();
        let mut locals = Vec::new();

        for s in &self.scripts {
            if !s.enabled {
                continue;
            }
            if self.is_global(&s.id) {
                let excluded = self
                    .bindings
                    .iter()
                    .any(|b| b.script_id == s.id && b.profile_id == profile_id && !b.enabled);
                if !excluded {
                    globals.push((s, ScriptScope::Global));
                }
            } else if self
                .bindings
                .iter()
                .any(|b| b.script_id == s.id && b.profile_id == profile_id && b.enabled)
            {
                locals.push((s, ScriptScope::Profile));
            }
        }

        let sort_fn = |a: &(&ScriptMetadata, ScriptScope), b: &(&ScriptMetadata, ScriptScope)| {
            a.0.order
                .cmp(&b.0.order)
                .then_with(|| a.0.name.cmp(&b.0.name))
                .then_with(|| a.0.id.cmp(&b.0.id))
        };
        globals.sort_by(sort_fn);
        locals.sort_by(sort_fn);

        globals
            .into_iter()
            .chain(locals)
            .map(|(s, scope)| self.build_step(s, scope))
            .collect()
    }

    fn build_step(&self, s: &ScriptMetadata, scope: ScriptScope) -> ScriptStep {
        let path = self.script_content_path(&s.id);
        match std::fs::read(&path) {
            Err(e) => ScriptStep {
                id: s.id.clone(),
                name: s.name.clone(),
                scope,
                source: String::new(),
                sha256: String::new(),
                integrity_error: Some(format!("无法读取脚本文件：{e}")),
            },
            Ok(bytes) => {
                let actual = sha256_hex(&bytes);
                let integrity_error = if !s.expected_sha256.trim().is_empty()
                    && !s.expected_sha256.trim().eq_ignore_ascii_case(&actual)
                {
                    Some(format!(
                        "脚本哈希不匹配预期值（期望 {}…，实际 {}…）",
                        &s.expected_sha256[..12.min(s.expected_sha256.len())],
                        &actual[..12]
                    ))
                } else if s.is_remote()
                    && !s.client_sha256.is_empty()
                    && !s.client_sha256.eq_ignore_ascii_case(&actual)
                {
                    Some("远程脚本磁盘文件与记录哈希不一致，疑似被外部修改".to_string())
                } else if s.is_remote() && !s.trusted {
                    Some("远程脚本尚未确认信任，已阻止执行".to_string())
                } else {
                    None
                };

                ScriptStep {
                    id: s.id.clone(),
                    name: s.name.clone(),
                    scope,
                    source: String::from_utf8_lossy(&bytes).into_owned(),
                    sha256: actual,
                    integrity_error,
                }
            }
        }
    }

    // ---- Logs (script.log JSONL + 1 MiB rotation) ----

    pub fn load_logs(&mut self) {
        self.logs.clear();
        let Ok(raw) = std::fs::read_to_string(self.log_file_path()) else {
            return;
        };
        let cap = self.settings.clamped().log_retention;
        let mut parsed = Vec::new();
        for line in raw.lines() {
            if let Ok(entry) = serde_json::from_str::<ScriptLogEntry>(line) {
                parsed.push(entry);
            }
        }
        if parsed.len() > cap {
            parsed.drain(..parsed.len() - cap);
        }
        self.logs = parsed;
    }

    pub fn append_log(
        &mut self,
        level: ScriptLogLevel,
        script_id: impl Into<String>,
        script_name: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.append_logs(vec![ScriptLogEntry::now(
            level,
            script_id,
            script_name,
            message,
        )]);
    }

    pub fn append_logs(&mut self, entries: Vec<ScriptLogEntry>) {
        if entries.is_empty() {
            return;
        }
        let log_path = self.log_file_path();
        let mut size = std::fs::metadata(&log_path).map_or(0, |meta| meta.len());
        let mut file = None;
        for entry in &entries {
            let Ok(line) = serde_json::to_string(entry) else {
                continue;
            };
            if size >= LOG_ROTATE_BYTES {
                drop(file.take());
                let rotated = self.root.join("script.log.1");
                let _ = std::fs::remove_file(&rotated);
                if std::fs::rename(&log_path, &rotated).is_ok() {
                    size = 0;
                }
            }
            if file.is_none() {
                file = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&log_path)
                    .ok();
            }
            if let Some(file) = &mut file
                && writeln!(file, "{line}").is_ok()
            {
                size += (line.len() + 1) as u64;
            }
        }
        self.logs.extend(entries);
        let cap = self.settings.clamped().log_retention;
        if self.logs.len() > cap {
            self.logs.drain(..self.logs.len() - cap);
        }
    }

    pub fn clear_logs(&mut self) {
        self.logs.clear();
        let _ = std::fs::remove_file(self.log_file_path());
        let _ = std::fs::remove_file(self.root.join("script.log.1"));
    }

    fn next_version_id(&self, script_id: &str, sha256: &str) -> String {
        let stamp = Utc::now().format("%Y%m%d-%H%M%S");
        let sha12 = &sha256[..12.min(sha256.len())];
        let base = format!("{stamp}-{sha12}");
        if !self.script_version_path(script_id, &base).exists() {
            return base;
        }
        for i in 2..1000 {
            let cand = format!("{base}-{i}");
            if !self.script_version_path(script_id, &cand).exists() {
                return cand;
            }
        }
        format!("{base}-{}", uuid::Uuid::new_v4().simple())
    }
}

#[cfg(test)]
#[test]
fn old_script_catalog_is_left_intact() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let source = "function main(config) { return config; }";
    let sha = sha256_hex(source.as_bytes());
    std::fs::create_dir(root.join("files")).unwrap();
    std::fs::create_dir_all(root.join("versions/legacy")).unwrap();
    std::fs::write(root.join("files/script-legacy.js"), source).unwrap();
    std::fs::write(root.join("versions/legacy/v1.js"), source).unwrap();
    let catalog = serde_json::json!({
        "version": 2,
        "scripts": [{
            "id": "legacy", "name": "Legacy", "kind": "local", "fileName": "script-legacy.js",
            "clientSha256": sha, "createdAt": "2025-01-01T00:00:00.000Z",
            "updatedAt": "", "lastCheckedAt": "", "versions": [{
                "id": "v1", "sha256": sha, "size": source.len(), "savedAt": "", "current": true
            }]
        }],
        "bindings": [{"scriptId": "legacy", "profileId": "profile-1", "enabled": true}]
    });
    let previous_path = root.join("scripts.json");
    let original = catalog.to_string();
    std::fs::write(&previous_path, &original).unwrap();

    let mut repository = ScriptRepository::open(root);
    assert!(repository.scripts().is_empty());
    let script = repository
        .create_script("New", source, ScriptSourceKind::Local, "", "", true, "", "")
        .unwrap();

    let reopened = ScriptRepository::open(root);
    assert!(reopened.find(&script.id).is_some());
    assert_eq!(std::fs::read_to_string(previous_path).unwrap(), original);
    assert!(root.join("versions/legacy/v1.js").is_file());
}

#[cfg(test)]
#[test]
fn unreadable_script_catalog_rejects_writes_until_loaded() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.json");
    let original = br#"{"version":999,"scripts":[]}"#;
    std::fs::write(&path, original).unwrap();
    let mut repository = ScriptRepository::open(dir.path());
    assert!(
        repository
            .update_settings(ScriptSettings::default())
            .is_err()
    );
    let source = "function main(config) { return config; }";
    assert!(
        repository
            .create_script("New", source, ScriptSourceKind::Local, "", "", true, "", "")
            .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert_eq!(
        std::fs::read_dir(repository.files_dir()).unwrap().count(),
        0
    );

    std::fs::write(
        path,
        serde_json::json!({"version": CATALOG_VERSION}).to_string(),
    )
    .unwrap();
    repository.load().unwrap();
    repository
        .create_script("New", source, ScriptSourceKind::Local, "", "", true, "", "")
        .unwrap();
}

#[cfg(test)]
#[test]
fn auto_update_selects_only_due_enabled_remote_scripts_and_rechecks_after_interval() {
    let dir = tempfile::tempdir().unwrap();
    let mut repo = ScriptRepository::open(dir.path());
    let now = Utc::now();
    let original: ScriptMetadata = serde_json::from_value(serde_json::json!({
        "id": "due", "name": "Due", "kind": "remote", "url": "https://example.test/remote.js",
        "auto_update": true, "update_interval_hours": 2, "last_checked_at": now - TimeDelta::hours(2),
    }))
    .unwrap();
    let mut recent = original.clone();
    recent.id = "recent".into();
    recent.last_checked_at = Some(now - TimeDelta::hours(1));
    let mut disabled = original.clone();
    disabled.id = "disabled".into();
    disabled.enabled = false;
    disabled.last_checked_at = None;
    let mut manual = disabled.clone();
    manual.id = "manual".into();
    manual.enabled = true;
    manual.auto_update = false;
    let mut local = original.clone();
    local.id = "local".into();
    local.kind = ScriptSourceKind::Local;
    local.last_checked_at = None;
    let mut never_checked = original.clone();
    never_checked.id = "never_checked".into();
    never_checked.last_checked_at = None;
    repo.scripts = vec![disabled, manual, local, recent, original, never_checked];

    assert!(repo.next_due_update(now).is_none());
    repo.settings.auto_update_enabled = true;
    assert_eq!(repo.next_due_update(now).unwrap().id, "never_checked");
    repo.set_remote_check_meta("never_checked", None, None, Some("network error".into()))
        .unwrap();
    assert_eq!(repo.next_due_update(now).unwrap().id, "due");
    repo.set_remote_check_meta("due", None, None, None).unwrap();
    assert!(repo.next_due_update(now).is_none());
    assert_eq!(
        repo.next_due_update(now + TimeDelta::hours(1)).unwrap().id,
        "recent"
    );
}

#[cfg(test)]
#[test]
fn downloaded_script_cannot_replace_a_new_local_version() {
    let dir = tempfile::tempdir().unwrap();
    let mut repo = ScriptRepository::open(dir.path());
    let requested = repo
        .create_script(
            "Remote",
            "old script",
            ScriptSourceKind::Remote,
            "",
            "https://example.test/script.js",
            true,
            "old-tag",
            "old-date",
        )
        .unwrap();
    repo.update_content(&requested.id, "local edit", "manual", true)
        .unwrap();

    let downloaded = ScriptDownloadOutcome {
        not_modified: false,
        content: "new remote script".into(),
        etag: Some("new-tag".into()),
        last_modified: Some("new-date".into()),
    };
    assert!(matches!(
        repo.apply_remote_download(&requested, downloaded, true)
            .unwrap(),
        RemoteCheckResult::Skipped
    ));
    assert_eq!(repo.read_content(&requested.id).unwrap(), "local edit");
    assert!(repo.find(&requested.id).unwrap().etag.is_empty());
}

#[cfg(windows)]
#[cfg(test)]
#[test]
fn remote_contents_and_validators_commit_together() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};

    let dir = tempfile::tempdir().unwrap();
    let mut repo = ScriptRepository::open(dir.path());
    let original = repo
        .create_script(
            "Remote",
            "old script",
            ScriptSourceKind::Remote,
            "",
            "https://example.test/script.js",
            true,
            "old-tag",
            "old-date",
        )
        .unwrap();
    let downloaded = ScriptDownloadOutcome {
        not_modified: false,
        content: "new remote script".into(),
        etag: Some("new-tag".into()),
        last_modified: Some("new-date".into()),
    };
    let lock = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(repo.catalog_path())
        .unwrap();
    assert!(
        repo.apply_remote_download(&original, downloaded.clone(), true)
            .is_err()
    );
    assert_eq!(repo.find(&original.id).unwrap(), &original);
    assert_eq!(repo.read_content(&original.id).unwrap(), "old script");
    drop(lock);

    assert!(matches!(
        repo.apply_remote_download(&original, downloaded, true)
            .unwrap(),
        RemoteCheckResult::Updated(_)
    ));
    let reopened = ScriptRepository::open(dir.path());
    assert_eq!(reopened.find(&original.id).unwrap().etag, "new-tag");
    assert_eq!(
        reopened.read_content(&original.id).unwrap(),
        "new remote script"
    );
}

fn is_valid_script_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_valid_version_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 80
        && !id.contains("..")
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn sanitize_script_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|&c| c != '\r' && c != '\n')
        .collect::<String>()
        .trim()
        .chars()
        .take(80)
        .collect();
    if cleaned.is_empty() {
        "未命名脚本".to_string()
    } else {
        cleaned
    }
}
