#![cfg(windows)]

use nyanq_core::settings::SettingsStore;
use std::path::Path;
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RegOverridePredefKey};
use winreg::{HKCU, RegKey};

// This integration test has its own process. Redirect HKCU before invoking any
// code that would otherwise change the test user's actual startup entries.
struct TestHive(String, RegKey);

impl TestHive {
    fn new() -> Self {
        let name = format!(r"Software\NyanQ-test-{}", uuid::Uuid::new_v4());
        let (key, _) = HKCU.create_subkey(&name).unwrap();
        let hive = Self(name, key);
        assert_eq!(
            unsafe { RegOverridePredefKey(HKEY_CURRENT_USER, hive.1.raw_handle()) },
            0
        );
        hive
    }
}

impl Drop for TestHive {
    fn drop(&mut self) {
        assert_eq!(
            unsafe { RegOverridePredefKey(HKEY_CURRENT_USER, std::ptr::null_mut()) },
            0
        );
        HKCU.delete_subkey_all(&self.0).unwrap();
    }
}

fn key(path: &str) -> RegKey {
    HKCU.create_subkey(format!(r"Software\Microsoft\Windows\CurrentVersion\{path}"))
        .unwrap()
        .0
}

fn command(dir: &Path, file: &str) -> String {
    format!(r#""{}" --autostart"#, dir.join(file).display())
}

#[test]
fn startup_keeps_only_the_gui_and_respects_disabled_entries_and_other_clients() {
    let _hive = TestHive::new();
    let exe = std::env::current_exe().unwrap();
    let app = exe.parent().unwrap();
    let service = Path::new(&std::env::var_os("ProgramData").unwrap()).join("Nyan-Q");
    let run = key("Run");
    let once = key("RunOnce");
    let approved = key(r"Explorer\StartupApproved\Run");
    let disabled = [3u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let other = r#""D:\Another App\mihomo.exe" -d data"#;
    run.set_value("Other client", &other).unwrap();
    run.set_value(
        "alias",
        &command(app, exe.file_name().unwrap().to_str().unwrap()),
    )
    .unwrap();
    run.set_value("Clash-Q", &command(app, "Clash-Q.exe"))
        .unwrap();
    run.set_value("core", &command(app, "mihomo.exe")).unwrap();
    run.set_value("helper", &command(app, "nyanq-service.exe"))
        .unwrap();
    once.set_value("core copy", &command(&service.join("core"), "mihomo.exe"))
        .unwrap();
    once.set_value("helper copy", &command(&service, "nyanq-service.exe"))
        .unwrap();
    for name in ["Nyan-Q", "core", "helper", "Other client"] {
        approved
            .set_raw_value(
                name,
                &winreg::RegValue {
                    vtype: winreg::enums::REG_BINARY,
                    bytes: disabled.as_slice().into(),
                },
            )
            .unwrap();
    }

    SettingsStore::apply_launch_at_login(true).unwrap();
    SettingsStore::apply_launch_at_login(true).unwrap();
    assert_eq!(
        run.get_value::<String, _>("Nyan-Q").unwrap(),
        format!(r#""{}" --autostart"#, exe.display())
    );
    assert_eq!(run.get_value::<String, _>("Other client").unwrap(), other);
    assert_eq!(run.enum_values().count(), 2);
    assert_eq!(once.enum_values().count(), 0);
    assert_eq!(
        approved.get_raw_value("Nyan-Q").unwrap().bytes.as_ref(),
        disabled
    );
    assert_eq!(approved.enum_values().count(), 2);
    SettingsStore::apply_launch_at_login(false).unwrap();
    assert_eq!(run.enum_values().count(), 1);
    assert!(approved.get_raw_value("Nyan-Q").is_err());
    assert!(approved.get_raw_value("Other client").is_ok());
}
