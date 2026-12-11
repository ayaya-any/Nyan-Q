use chrono::{DateTime, Utc};
use nyanq_core::formatters::write_file_atomic;
use nyanq_core::profile_store::ProfileStore;
use nyanq_core::types::{Profile, ProfileKind};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

use crate::SectionStatus;

#[derive(Debug, Deserialize)]
struct LegacyCatalog {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    active: String,
    #[serde(default)]
    profiles: Vec<LegacyProfile>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyProfile {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    url: String,
    #[serde(rename = "fileName", default)]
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

#[derive(Serialize)]
struct CurrentCatalog {
    version: u32,
    active_id: String,
    profiles: Vec<Profile>,
}

pub fn migrate(data_dir: &Path) -> Result<SectionStatus, String> {
    let dir = data_dir.join("profiles");
    let current = dir.join("catalog.json");
    if current.is_file() {
        return Ok(SectionStatus::ExistingNew);
    }
    let legacy_path = dir.join("profiles.json");
    if !legacy_path.is_file() {
        return Ok(SectionStatus::MissingLegacy);
    }

    let raw =
        std::fs::read(&legacy_path).map_err(|e| format!("读取旧版 profiles.json 失败：{e}"))?;
    let catalog: LegacyCatalog =
        serde_json::from_slice(&raw).map_err(|e| format!("解析旧版 profiles.json 失败：{e}"))?;
    if catalog.version > 1 {
        return Err(format!(
            "不支持的旧版 profiles.json 版本：{}",
            catalog.version
        ));
    }

    let mut seen_ids = HashSet::new();
    let mut seen_files = HashSet::new();
    let mut profiles = Vec::new();
    for item in catalog.profiles {
        if item.kind.eq_ignore_ascii_case("builtin") {
            continue;
        }
        if !safe_id(&item.id) || !seen_ids.insert(item.id.clone()) {
            continue;
        }
        let Some(file_name) = safe_yaml_name(&item.file_name) else {
            continue;
        };
        if !seen_files.insert(file_name.to_ascii_lowercase()) {
            continue;
        }
        if !dir.join(&file_name).is_file() {
            continue;
        }
        profiles.push(Profile {
            id: item.id,
            name: sanitize_name(&item.name),
            kind: if item.kind.eq_ignore_ascii_case("remote") {
                ProfileKind::Remote
            } else {
                ProfileKind::Local
            },
            url: item.url.trim().to_string(),
            file_name,
            updated_at: parse_timestamp(item.updated_at.as_deref()),
            upload: non_negative(item.upload),
            download: non_negative(item.download),
            total: non_negative(item.total),
            expire_at: non_negative(item.expire_at),
            update_interval_hours: if item.update_interval_hours == 0 {
                0
            } else {
                item.update_interval_hours.clamp(1, 720)
            },
            active: false,
        });
    }

    let active_id = if profiles.iter().any(|profile| profile.id == catalog.active) {
        catalog.active
    } else {
        profiles
            .first()
            .map_or_else(String::new, |profile| profile.id.clone())
    };
    for profile in &mut profiles {
        profile.active = profile.id == active_id;
    }

    let bytes = serde_json::to_vec_pretty(&CurrentCatalog {
        version: 1,
        active_id,
        profiles,
    })
    .map_err(|e| format!("序列化新版 profiles/catalog.json 失败：{e}"))?;
    write_file_atomic(&current, &bytes)
        .map_err(|e| format!("写入新版 profiles/catalog.json 失败：{e}"))?;

    if let Some(error) = ProfileStore::open(&dir).load_error() {
        return Err(format!("迁移后的配置目录索引无法加载：{error}"));
    }
    Ok(SectionStatus::Migrated)
}

fn safe_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 64
        && raw.bytes().enumerate().all(|(index, byte)| {
            byte.is_ascii_alphanumeric() || (index > 0 && matches!(byte, b'_' | b'-'))
        })
}

fn safe_yaml_name(raw: &str) -> Option<String> {
    let name = raw.trim();
    let lower = name.to_ascii_lowercase();
    (!name.is_empty()
        && name.len() <= 200
        && !name.contains(['\\', '/'])
        && name != "."
        && name != ".."
        && (lower.ends_with(".yaml") || lower.ends_with(".yml")))
    .then(|| name.to_string())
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
        "未命名配置".to_string()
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

fn non_negative(value: f64) -> i64 {
    if value.is_finite() && value > 0.0 {
        value.min(i64::MAX as f64) as i64
    } else {
        0
    }
}
