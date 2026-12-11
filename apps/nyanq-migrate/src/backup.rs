use chrono::Utc;
use std::fs;
use std::path::{Path, PathBuf};

const LEGACY_FILES: [(&str, &str); 3] = [
    ("settings.ini", "settings.json"),
    ("profiles/profiles.json", "profiles/catalog.json"),
    ("scripts/scripts.json", "scripts/catalog.json"),
];

pub fn create_if_needed(data_dir: &Path) -> Result<Option<PathBuf>, String> {
    let needed = LEGACY_FILES.iter().any(|(legacy, current)| {
        data_dir.join(legacy).is_file() && !data_dir.join(current).is_file()
    });
    if !needed {
        return Ok(None);
    }

    let root = data_dir.join("migration-backup");
    fs::create_dir_all(&root).map_err(|e| format!("创建迁移备份目录失败：{e}"))?;
    let stamp = Utc::now().format("%Y%m%d-%H%M%S").to_string();
    let mut target = root.join(format!("v0.2.9-{stamp}"));
    let mut suffix = 2u32;
    while target.exists() {
        target = root.join(format!("v0.2.9-{stamp}-{suffix}"));
        suffix += 1;
    }
    fs::create_dir_all(&target).map_err(|e| format!("创建迁移备份快照失败：{e}"))?;

    for (legacy, _) in LEGACY_FILES {
        let source = data_dir.join(legacy);
        if !source.is_file() {
            continue;
        }
        let destination = target.join(legacy);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建迁移备份子目录失败：{e}"))?;
        }
        fs::copy(&source, &destination)
            .map_err(|e| format!("备份 {} 失败：{e}", source.display()))?;
    }
    Ok(Some(target))
}
