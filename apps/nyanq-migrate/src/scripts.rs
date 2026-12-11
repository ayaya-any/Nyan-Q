use chrono::{DateTime, Utc};
use nyanq_core::formatters::{sha256_hex, write_file_atomic};
use nyanq_scripting::repository::ScriptRepository;
use nyanq_scripting::types::{
    ScriptBinding, ScriptMetadata, ScriptSettings, ScriptSourceKind, ScriptVersion,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

use crate::SectionStatus;

#[derive(Debug, Deserialize)]
struct LegacyCatalog {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    settings: LegacySettings,
    #[serde(default)]
    scripts: Vec<LegacyScript>,
    #[serde(default)]
    bindings: Vec<LegacyBinding>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacySettings {
    #[serde(default)]
    timeout_ms: Option<u64>,
    #[serde(default)]
    memory_limit_mb: Option<usize>,
    #[serde(default)]
    stop_on_error: Option<bool>,
    #[serde(default)]
    auto_update_enabled: Option<bool>,
    #[serde(default)]
    log_retention: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyScript {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default = "local_kind")]
    kind: ScriptSourceKind,
    #[serde(default)]
    source_path: String,
    #[serde(default)]
    url: String,
    #[serde(rename = "fileName", default)]
    file_name: String,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    order: Option<i32>,
    #[serde(default)]
    auto_update: Option<bool>,
    #[serde(default)]
    update_interval_hours: Option<u32>,
    #[serde(default)]
    etag: String,
    #[serde(default)]
    last_modified: String,
    #[serde(default)]
    client_sha256: String,
    #[serde(default)]
    expected_sha256: String,
    #[serde(default)]
    trusted: Option<bool>,
    #[serde(default)]
    last_error: String,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
    #[serde(default)]
    last_checked_at: Option<String>,
    #[serde(default)]
    versions: Vec<LegacyVersion>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyVersion {
    id: String,
    #[serde(default)]
    sha256: String,
    #[serde(default)]
    size: usize,
    #[serde(default)]
    saved_at: Option<String>,
    #[serde(default)]
    source_url: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    current: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyBinding {
    script_id: String,
    profile_id: String,
    #[serde(default = "default_true")]
    enabled: bool,
}

#[derive(Serialize)]
struct CurrentCatalog {
    version: u32,
    settings: ScriptSettings,
    scripts: Vec<ScriptMetadata>,
    bindings: Vec<ScriptBinding>,
}

pub fn migrate(data_dir: &Path) -> Result<SectionStatus, String> {
    let dir = data_dir.join("scripts");
    let current = dir.join("catalog.json");
    if current.is_file() {
        return Ok(SectionStatus::ExistingNew);
    }
    let legacy_path = dir.join("scripts.json");
    if !legacy_path.is_file() {
        return Ok(SectionStatus::MissingLegacy);
    }

    let raw =
        std::fs::read(&legacy_path).map_err(|e| format!("读取旧版 scripts.json 失败：{e}"))?;
    let catalog: LegacyCatalog =
        serde_json::from_slice(&raw).map_err(|e| format!("解析旧版 scripts.json 失败：{e}"))?;
    if catalog.version > 2 {
        return Err(format!(
            "不支持的旧版 scripts.json 版本：{}",
            catalog.version
        ));
    }

    let mut settings = ScriptSettings::default();
    if let Some(value) = catalog.settings.timeout_ms {
        settings.timeout_ms = value;
    }
    if let Some(value) = catalog.settings.memory_limit_mb {
        settings.memory_limit_mb = value;
    }
    if let Some(value) = catalog.settings.stop_on_error {
        settings.stop_on_error = value;
    }
    if let Some(value) = catalog.settings.auto_update_enabled {
        settings.auto_update_enabled = value;
    }
    if let Some(value) = catalog.settings.log_retention {
        settings.log_retention = value;
    }
    let settings = settings.clamped();

    let mut scripts = Vec::new();
    let mut known_ids = HashSet::new();
    for item in catalog.scripts {
        if !safe_id(&item.id) || !known_ids.insert(item.id.clone()) {
            continue;
        }
        let Some(content) = load_or_copy_content(&dir, &item.id, &item.file_name)? else {
            continue;
        };
        let actual_hash = sha256_hex(&content);
        let mut versions = migrate_versions(&dir, &item.id, &content, &actual_hash, item.versions)?;
        ensure_current_version(&mut versions);
        if versions.is_empty() {
            let version = create_recovered_version(&dir, &item.id, &content, &actual_hash)?;
            versions.push(version);
        }

        let client_sha256 =
            if item.kind == ScriptSourceKind::Local || item.client_sha256.trim().is_empty() {
                actual_hash.clone()
            } else {
                item.client_sha256.trim().to_ascii_lowercase()
            };
        let now = Utc::now();
        scripts.push(ScriptMetadata {
            id: item.id.clone(),
            name: sanitize_name(&item.name),
            description: item.description,
            kind: item.kind,
            source_path: item.source_path,
            url: item.url,
            file_name: format!("script-{}.js", item.id),
            enabled: item.enabled.unwrap_or(true),
            order: item.order.unwrap_or(0),
            auto_update: item.auto_update.unwrap_or(false),
            update_interval_hours: item.update_interval_hours.unwrap_or(24).clamp(1, 720),
            etag: item.etag,
            last_modified: item.last_modified,
            client_sha256,
            expected_sha256: item.expected_sha256.trim().to_ascii_lowercase(),
            trusted: item.trusted.unwrap_or(false),
            last_error: item.last_error,
            created_at: parse_timestamp(item.created_at.as_deref()).or(Some(now)),
            updated_at: parse_timestamp(item.updated_at.as_deref()).or(Some(now)),
            last_checked_at: parse_timestamp(item.last_checked_at.as_deref()),
            versions,
        });
    }

    let bindings = catalog
        .bindings
        .into_iter()
        .filter(|binding| {
            known_ids.contains(&binding.script_id)
                && !binding.profile_id.is_empty()
                && binding.profile_id.len() <= 128
        })
        .map(|binding| ScriptBinding {
            script_id: binding.script_id,
            profile_id: binding.profile_id,
            enabled: binding.enabled,
        })
        .collect();

    let bytes = serde_json::to_vec_pretty(&CurrentCatalog {
        version: 1,
        settings,
        scripts,
        bindings,
    })
    .map_err(|e| format!("序列化新版 scripts/catalog.json 失败：{e}"))?;
    write_file_atomic(&current, &bytes)
        .map_err(|e| format!("写入新版 scripts/catalog.json 失败：{e}"))?;

    if let Some(error) = ScriptRepository::open(&dir).load_error() {
        return Err(format!("迁移后的脚本目录索引无法加载：{error}"));
    }
    Ok(SectionStatus::Migrated)
}

fn load_or_copy_content(
    scripts_dir: &Path,
    id: &str,
    legacy_file_name: &str,
) -> Result<Option<Vec<u8>>, String> {
    let canonical = scripts_dir.join("files").join(format!("script-{id}.js"));
    if canonical.is_file() {
        return std::fs::read(&canonical)
            .map(Some)
            .map_err(|e| format!("读取脚本内容失败：{e}"));
    }
    let Some(name) = safe_js_name(legacy_file_name) else {
        return Ok(None);
    };
    let legacy = scripts_dir.join("files").join(name);
    if !legacy.is_file() {
        return Ok(None);
    }
    let content = std::fs::read(&legacy).map_err(|e| format!("读取旧版脚本内容失败：{e}"))?;
    write_file_atomic(&canonical, &content)
        .map_err(|e| format!("创建新版脚本内容文件失败：{e}"))?;
    Ok(Some(content))
}

fn migrate_versions(
    scripts_dir: &Path,
    script_id: &str,
    content: &[u8],
    actual_hash: &str,
    versions: Vec<LegacyVersion>,
) -> Result<Vec<ScriptVersion>, String> {
    let mut migrated = Vec::new();
    for item in versions {
        if !safe_version_id(&item.id) {
            continue;
        }
        let path = scripts_dir
            .join("versions")
            .join(script_id)
            .join(format!("{}.js", item.id));
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let sha256 = if item.sha256.trim().is_empty() {
            sha256_hex(&bytes)
        } else {
            item.sha256.trim().to_ascii_lowercase()
        };
        migrated.push(ScriptVersion {
            id: item.id,
            sha256,
            size: if item.size == 0 {
                bytes.len()
            } else {
                item.size
            },
            saved_at: parse_timestamp(item.saved_at.as_deref()),
            source_url: item.source_url,
            note: item.note,
            current: item.current,
        });
    }
    if migrated.len() == 1 {
        migrated[0].current = true;
    }
    if migrated.is_empty() && !content.is_empty() {
        let id = recovered_version_id(scripts_dir, script_id, actual_hash);
        let path = scripts_dir
            .join("versions")
            .join(script_id)
            .join(format!("{id}.js"));
        write_file_atomic(&path, content).map_err(|e| format!("写入迁移脚本历史版本失败：{e}"))?;
        migrated.push(ScriptVersion {
            id,
            sha256: actual_hash.to_string(),
            size: content.len(),
            saved_at: Some(Utc::now()),
            source_url: String::new(),
            note: "从 0.2.x 迁移".to_string(),
            current: true,
        });
    }
    Ok(migrated)
}

fn ensure_current_version(versions: &mut [ScriptVersion]) {
    let mut found = false;
    for version in versions.iter_mut() {
        if version.current && !found {
            found = true;
        } else {
            version.current = false;
        }
    }
    if !found && let Some(first) = versions.first_mut() {
        first.current = true;
    }
}

fn create_recovered_version(
    scripts_dir: &Path,
    script_id: &str,
    content: &[u8],
    actual_hash: &str,
) -> Result<ScriptVersion, String> {
    if content.is_empty() {
        return Err(format!("脚本 {script_id} 内容为空"));
    }
    let id = recovered_version_id(scripts_dir, script_id, actual_hash);
    let path = scripts_dir
        .join("versions")
        .join(script_id)
        .join(format!("{id}.js"));
    write_file_atomic(&path, content).map_err(|e| format!("写入迁移脚本历史版本失败：{e}"))?;
    Ok(ScriptVersion {
        id,
        sha256: actual_hash.to_string(),
        size: content.len(),
        saved_at: Some(Utc::now()),
        source_url: String::new(),
        note: "从 0.2.x 迁移".to_string(),
        current: true,
    })
}

fn recovered_version_id(scripts_dir: &Path, script_id: &str, actual_hash: &str) -> String {
    let base = format!("migrated-{}", &actual_hash[..12.min(actual_hash.len())]);
    let dir = scripts_dir.join("versions").join(script_id);
    let mut candidate = base.clone();
    let mut suffix = 2;
    while dir.join(format!("{candidate}.js")).exists() {
        candidate = format!("{base}-{suffix}");
        suffix += 1;
    }
    candidate
}

fn safe_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 64
        && raw.bytes().enumerate().all(|(index, byte)| {
            byte.is_ascii_alphanumeric() || (index > 0 && matches!(byte, b'_' | b'-'))
        })
}

fn safe_version_id(raw: &str) -> bool {
    let value = raw.trim();
    !value.is_empty()
        && value.len() <= 80
        && !value.contains("..")
        && value.bytes().enumerate().all(|(index, byte)| {
            byte.is_ascii_alphanumeric() || (index > 0 && matches!(byte, b'_' | b'-' | b'.'))
        })
}

fn safe_js_name(raw: &str) -> Option<&str> {
    let name = raw.trim();
    (!name.is_empty()
        && name.len() <= 200
        && !name.contains(['\\', '/'])
        && name != "."
        && name != ".."
        && name.to_ascii_lowercase().ends_with(".js"))
    .then_some(name)
}

fn sanitize_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| *c != '\r' && *c != '\n')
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

fn parse_timestamp(raw: Option<&str>) -> Option<DateTime<Utc>> {
    let value = raw?.trim();
    if value.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn local_kind() -> ScriptSourceKind {
    ScriptSourceKind::Local
}

fn default_true() -> bool {
    true
}
