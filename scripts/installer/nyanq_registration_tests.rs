use crate::package::UninstallReceipt;
use crate::win32_ops::{
    clean_all_application_registry_residue, register_uninstall_entry, UninstallEntry,
};
use std::path::Path;
use windows::Win32::System::Registry::{
    RegOverridePredefKey, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
};
use winreg::{RegKey, HKCU};

// Run only these tests in a dedicated process. Both hives must be redirected
// before invoking either of the installer's registry entry points.
struct Registry(String, RegKey, RegKey);

impl Registry {
    fn isolated() -> Self {
        let path = format!(r"Software\NyanQ-setup-test-{}", std::process::id());
        let (base, disposition) = HKCU.create_subkey(&path).unwrap();
        assert_eq!(disposition, winreg::enums::REG_CREATED_NEW_KEY);
        let guard = Self(
            path,
            base.create_subkey("user").unwrap().0,
            base.create_subkey("machine").unwrap().0,
        );
        unsafe {
            RegOverridePredefKey(HKEY_CURRENT_USER, HKEY(guard.1.raw_handle()))
                .ok()
                .unwrap();
            RegOverridePredefKey(HKEY_LOCAL_MACHINE, HKEY(guard.2.raw_handle()))
                .ok()
                .unwrap();
        }
        guard
    }
}

impl Drop for Registry {
    fn drop(&mut self) {
        unsafe {
            RegOverridePredefKey(HKEY_LOCAL_MACHINE, HKEY::default())
                .ok()
                .unwrap();
            RegOverridePredefKey(HKEY_CURRENT_USER, HKEY::default())
                .ok()
                .unwrap();
        }
        HKCU.delete_subkey_all(&self.0).unwrap();
    }
}

#[test]
fn upgrades_and_uninstall_remove_only_owned_registrations() {
    let _registry = Registry::isolated();
    let dir = Path::new(r"C:\Nyan Test\Nyan-Q");
    let root = HKCU
        .create_subkey(r"Software\Microsoft\Windows\CurrentVersion")
        .unwrap()
        .0;
    let entries = root.create_subkey("Uninstall").unwrap().0;
    let inno = "{C3F4A2B8-7D61-4E2A-9B3C-5E8A1D7B4C92}_is1";
    let id = "com.nyan-q.app";
    let old = || {
        let entry = entries.create_subkey(inno).unwrap().0;
        entry.set_value("DisplayName", &"Nyan-Q 0.1.2").unwrap();
        entry
            .set_value("InstallLocation", &dir.as_os_str())
            .unwrap();
        entry
            .set_value("Publisher", &"Nyan-Q contributors")
            .unwrap();
    };
    let other = entries.create_subkey("other-client").unwrap().0;
    other.set_value("DisplayName", &"Nyan-Q Tools").unwrap();
    other
        .set_value("InstallLocation", &dir.as_os_str())
        .unwrap();
    let run = root.create_subkey("Run").unwrap().0;
    let approved = root
        .create_subkey(r"Explorer\StartupApproved\Run")
        .unwrap()
        .0;
    run.set_value("Nyan-Q", &r#""C:\Nyan Test\Nyan-Q\Nyan-Q.exe" --autostart"#)
        .unwrap();
    approved.set_value("Nyan-Q", &3u32).unwrap();
    old();
    for _ in 0..2 {
        register_uninstall_entry(&UninstallEntry {
            app_id: id,
            app_name: "Nyan-Q",
            app_version: "0.3.0",
            publisher: "Nyan-Q contributors",
            install_dir: dir,
            main_exe_path: &dir.join("Nyan-Q.exe"),
            uninstaller_exe_path: &dir.join("unins000.exe"),
            estimated_size_kb: 1024,
        })
        .unwrap();
    }
    let upgraded = entries.open_subkey(inno).is_err();
    assert_eq!(
        entries
            .open_subkey(id)
            .unwrap()
            .get_value::<String, _>("DisplayVersion")
            .unwrap(),
        "0.3.0"
    );
    assert_eq!(approved.get_value::<u32, _>("Nyan-Q").unwrap(), 3);
    assert!(run.get_raw_value("Nyan-Q").is_ok());
    old();
    clean_all_application_registry_residue(&UninstallReceipt {
        app_id: id.into(),
        app_name: "Nyan-Q".into(),
        app_version: "0.3.0".into(),
        publisher: "Nyan-Q contributors".into(),
        install_dir: dir.display().to_string(),
        installed_files: vec!["Nyan-Q.exe".into()],
        desktop_shortcut: None,
        start_menu_shortcut: None,
        registry_key_created: true,
        services: vec![],
    });
    assert_eq!((upgraded, entries.open_subkey(inno).is_err()), (true, true));
    assert!(entries.open_subkey(id).is_err());
    assert!(entries.open_subkey("other-client").is_ok());
    assert!(approved.get_raw_value("Nyan-Q").is_err());
    assert!(run.get_raw_value("Nyan-Q").is_err());
}
