//! Shared by the desktop client and the installer. Only the GUI belongs in Run.
use std::io;
use std::path::Path;
use winreg::enums::{KEY_QUERY_VALUE, KEY_SET_VALUE};
use winreg::types::FromRegValue;
use winreg::{HKCU, RegKey};

const NAME: &str = "Nyan-Q";
const CURRENT_VERSION: &str = r"Software\Microsoft\Windows\CurrentVersion";

fn optional<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn open(path: &str) -> io::Result<Option<RegKey>> {
    optional(HKCU.open_subkey_with_flags(
        format!(r"{CURRENT_VERSION}\{path}"),
        KEY_QUERY_VALUE | KEY_SET_VALUE,
    ))
}

fn launches(command: &str, exe: &Path) -> bool {
    let command = command.trim_start().replace('/', "\\");
    let path = exe.to_string_lossy();
    if let Some(quoted) = command.strip_prefix('"') {
        return quoted
            .split_once('"')
            .is_some_and(|(file, _)| file.eq_ignore_ascii_case(&path));
    }
    command
        .get(..path.len())
        .is_some_and(|file| file.eq_ignore_ascii_case(&path))
        && command[path.len()..]
            .chars()
            .next()
            .is_none_or(char::is_whitespace)
}

/// None is an upgrade: leave the user's existing GUI startup preference intact.
pub fn reconcile(exe: &Path, enabled: Option<bool>) -> io::Result<()> {
    let app = exe.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut targets = vec![
        exe.to_path_buf(),
        app.join("mihomo.exe"),
        app.join("nyanq-service.exe"),
    ];
    if let Some(data) = std::env::var_os("ProgramData") {
        let service = Path::new(&data).join(NAME);
        targets.extend([
            service.join("nyanq-service.exe"),
            service.join("core").join("mihomo.exe"),
        ]);
    }
    let mut removed = Vec::new();
    for subkey in ["Run", "RunOnce"] {
        let run = subkey == "Run";
        let key = match open(subkey)? {
            Some(key) => key,
            None if run && enabled == Some(true) => {
                HKCU.create_subkey(format!(r"{CURRENT_VERSION}\Run"))?.0
            }
            None => continue,
        };
        // Enumerate first: removing a value shifts subsequent Win32 indices.
        let entries: Vec<_> = key.enum_values().collect::<io::Result<_>>()?;
        if run && enabled == Some(true) {
            let command = format!(r#""{}" --autostart"#, exe.display());
            if key.get_value::<String, _>(NAME).as_ref().ok() != Some(&command) {
                key.set_value(NAME, &command)?;
            }
        }
        for (name, value) in entries {
            let canonical = run && name.eq_ignore_ascii_case(NAME);
            if canonical && enabled != Some(false) {
                continue;
            }
            let Ok(command) = String::from_reg_value(&value) else {
                continue;
            };
            let legacy = name.eq_ignore_ascii_case("Clash-Q")
                && launches(&command, &app.join("Clash-Q.exe"));
            if canonical || legacy || targets.iter().any(|target| launches(&command, target)) {
                optional(key.delete_value(&name))?;
                removed.push(name);
            }
        }
    }

    if enabled == Some(false) {
        removed.push(NAME.into());
    }
    for view in ["Run", "Run32"] {
        if let Some(approved) = open(&format!(r"Explorer\StartupApproved\{view}"))? {
            for name in &removed {
                if enabled != Some(false) && name.eq_ignore_ascii_case(NAME) {
                    continue;
                }
                optional(approved.delete_value(name))?;
            }
        }
    }
    Ok(())
}

#[test]
fn removing_launch_at_login_tolerates_an_absent_value_and_reports_access_denied() {
    assert!(optional(Ok(())).is_ok());
    assert!(
        optional::<()>(Err(io::ErrorKind::NotFound.into()))
            .unwrap()
            .is_none()
    );
    assert_eq!(
        optional::<()>(Err(io::ErrorKind::PermissionDenied.into()))
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
}
