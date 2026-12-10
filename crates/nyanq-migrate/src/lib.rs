mod backup;
mod profiles;
mod scripts;
mod settings;

use chrono::Utc;
use nyanq_core::formatters::write_file_atomic;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const MARKER_FILE: &str = "migration-0.3.0.complete";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionStatus {
    MissingLegacy,
    Migrated,
    ExistingNew,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationReport {
    pub data_dir: PathBuf,
    pub backup_dir: Option<PathBuf>,
    pub settings: SectionStatus,
    pub profiles: SectionStatus,
    pub scripts: SectionStatus,
    pub already_complete: bool,
}

pub fn marker_path(data_dir: &Path) -> PathBuf {
    data_dir.join(MARKER_FILE)
}

/// Resolve the 0.2.x/0.3.x application data directory for the installed instance.
pub fn resolve_data_dir(install_dir: &Path) -> PathBuf {
    if install_dir.join("portable.flag").is_file() {
        return install_dir.join("data");
    }
    if let Ok(raw) = std::env::var("NYANQ_DATA_DIR") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let trimmed = local.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join(nyanq_core::paths::APP_NAME);
        }
    }
    install_dir.join("data")
}

/// Convert 0.2.x metadata into the native 0.3.x JSON schemas.
pub fn migrate_data_dir(data_dir: &Path) -> Result<MigrationReport, String> {
    let backup_dir = backup::create_if_needed(data_dir)?;
    let settings = settings::migrate(data_dir)?;
    let profiles = profiles::migrate(data_dir)?;
    let scripts = scripts::migrate(data_dir)?;
    Ok(MigrationReport {
        data_dir: data_dir.to_path_buf(),
        backup_dir,
        settings,
        profiles,
        scripts,
        already_complete: false,
    })
}

/// Installer entry point. The marker lives in the installation directory so a
/// reinstall/update does not repeat a successful conversion.
pub fn migrate_install(install_dir: &Path) -> Result<MigrationReport, String> {
    migrate_install_with_data_dir(install_dir, &resolve_data_dir(install_dir))
}

pub fn migrate_install_with_data_dir(
    _install_dir: &Path,
    data_dir: &Path,
) -> Result<MigrationReport, String> {
    let marker = marker_path(data_dir);
    if marker.is_file() {
        return Ok(MigrationReport {
            data_dir: data_dir.to_path_buf(),
            backup_dir: None,
            settings: SectionStatus::ExistingNew,
            profiles: SectionStatus::ExistingNew,
            scripts: SectionStatus::ExistingNew,
            already_complete: true,
        });
    }

    let report = migrate_data_dir(data_dir)?;
    write_file_atomic(&marker, b"migrated\n").map_err(|e| format!("写入迁移完成标记失败：{e}"))?;
    append_log(
        data_dir,
        &format!(
            "0.2.x migration finished: settings={:?}, profiles={:?}, scripts={:?}, backup={:?}",
            report.settings, report.profiles, report.scripts, report.backup_dir
        ),
    );
    Ok(report)
}

pub fn append_log(data_dir: &Path, message: &str) {
    let _ = std::fs::create_dir_all(data_dir);
    let path = data_dir.join("migration.log");
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(
            file,
            "{} {}",
            Utc::now().format("%Y-%m-%dT%H:%M:%SZ"),
            message
        );
    }
}
