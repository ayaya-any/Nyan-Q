//! Nyan-Q registration hooks for the pinned Nyan Setup build.
use crate::windows_startup;
use std::io;
use std::path::Path;
use winreg::enums::{DELETE, KEY_READ, KEY_SET_VALUE, KEY_WOW64_32KEY, KEY_WOW64_64KEY};
use winreg::{RegKey, HKCU, HKLM};

pub const ID: &str = "com.nyan-q.app";
const INNO_ID: &str = "{C3F4A2B8-7D61-4E2A-9B3C-5E8A1D7B4C92}_is1";
const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";

fn same_folder(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .eq_ignore_ascii_case(
            b.to_string_lossy()
                .replace('/', "\\")
                .trim_end_matches('\\'),
        )
}

fn legacy_entry(name: &str, entry: &RegKey, install_dir: &Path) -> bool {
    let inno = name.eq_ignore_ascii_case(INNO_ID);
    let display = entry
        .get_value::<String, _>("DisplayName")
        .unwrap_or_default();
    let display_matches = display == "Nyan-Q"
        || display.strip_prefix("Nyan-Q ").is_some_and(|version| {
            !version.is_empty() && version.split('.').all(|part| part.parse::<u32>().is_ok())
        });
    if !display_matches
        || (!inno
            && entry.get_value::<String, _>("Publisher").as_deref().ok()
                != Some("Nyan-Q contributors"))
    {
        return false;
    }
    let location = entry
        .get_value::<String, _>("InstallLocation")
        .unwrap_or_default();
    let location = location.trim().trim_matches('"');
    if location.is_empty() {
        return inno;
    }
    let old = Path::new(location);
    // Keep a separately installed, still runnable copy. Access errors are
    // inconclusive, so don't interpret them as evidence of a missing program.
    same_folder(old, install_dir)
        || (old.is_absolute() && matches!(old.join("Nyan-Q.exe").try_exists(), Ok(false)))
}

fn remove_legacy(
    root: &RegKey,
    view: u32,
    install_dir: &Path,
    keep_current: bool,
) -> io::Result<()> {
    let entries = match root.open_subkey_with_flags(UNINSTALL, KEY_READ | view) {
        Ok(key) => key,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let names: Vec<_> = entries.enum_keys().collect::<io::Result<_>>()?;
    for name in names {
        if keep_current && name.eq_ignore_ascii_case(ID) {
            continue;
        }
        let Ok(entry) = entries.open_subkey_with_flags(&name, KEY_READ | view) else {
            continue;
        };
        if legacy_entry(&name, &entry, install_dir) {
            drop(entry);
            let parent =
                root.open_subkey_with_flags(UNINSTALL, KEY_READ | KEY_SET_VALUE | DELETE | view)?;
            parent.delete_subkey_all(name)?;
        }
    }
    Ok(())
}

pub fn reconcile(install_dir: &Path, uninstalling: bool) -> Vec<String> {
    let mut warnings = Vec::new();
    if let Err(error) = windows_startup::reconcile(
        &install_dir.join("Nyan-Q.exe"),
        uninstalling.then_some(false),
    ) {
        warnings.push(format!("清理 Nyan-Q 启动项失败：{error}"));
    }
    for (root, label, keep) in [(HKCU, "HKCU", !uninstalling), (HKLM, "HKLM", false)] {
        for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
            if let Err(error) = remove_legacy(root, view, install_dir, keep) {
                warnings.push(format!("清理 {label} 中的 Nyan-Q 旧卸载项失败：{error}"));
            }
        }
    }
    warnings
}
