use chrono::{DateTime, Utc};
use nyanq_core::profile_store::ProfileStore;
use nyanq_core::settings::SettingsStore;
use nyanq_scripting::repository::ScriptRepository;
use nyanq_scripting::types::{ScriptSettings, ScriptSourceKind};
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

const LEGACY_SETTINGS: &str = r#"
[network]
mixedPort=17890
controllerPort=19090
secret=abcdef0123456789
allowLan=true
systemProxy=true
ipv6=true
mode=global
tun=true

[core]
logLevel=debug
path=C:\Tools\mihomo.exe
delayTestUrl=https://example.com/generate_204

[logging]
level=warning
toFile=false

[behavior]
autoLaunch=true
startMinimized=true
closeToTray=false

[update]
autoCheck=false
skippedVersion=v0.2.9
etag=W/"legacy"
lastCheckAt=1760000000

[appearance]
theme=light

[window]
rect=100,200,1000,700
"#;

fn write_legacy_fixture(root: &Path) {
    fs::write(root.join("settings.ini"), LEGACY_SETTINGS).unwrap();

    let profiles = root.join("profiles");
    fs::create_dir_all(&profiles).unwrap();
    fs::write(
        profiles.join("profile-local.yaml"),
        "rules: [MATCH,DIRECT]\n",
    )
    .unwrap();
    fs::write(
        profiles.join("profile-remote.yaml"),
        "rules: [MATCH,PROXY]\n",
    )
    .unwrap();
    fs::write(
        profiles.join("profiles.json"),
        r#"{
  "version": 1,
  "active": "remote",
  "profiles": [
    {
      "id": "local",
      "name": "本地配置",
      "type": "local",
      "url": "",
      "fileName": "profile-local.yaml",
      "updatedAt": "2025-11-01T10:00:00.000Z",
      "upload": 100,
      "download": 200,
      "total": 0,
      "expireAt": 0,
      "updateIntervalHours": 0
    },
    {
      "id": "remote",
      "name": "远程订阅",
      "type": "remote",
      "url": "https://example.com/sub",
      "fileName": "profile-remote.yaml",
      "updatedAt": "2025-11-02T11:30:00.000Z",
      "upload": 300,
      "download": 400,
      "total": 5000,
      "expireAt": 1800000000,
      "updateIntervalHours": 6
    },
    {
      "id": "builtin",
      "name": "旧内置配置",
      "type": "builtin",
      "fileName": "profile-builtin.yaml"
    }
  ]
}"#,
    )
    .unwrap();

    let scripts = root.join("scripts");
    fs::create_dir_all(scripts.join("files")).unwrap();
    fs::create_dir_all(scripts.join("versions/s1")).unwrap();
    let source = "function main(config) { return config; }\n";
    fs::write(scripts.join("files/script-s1.js"), source).unwrap();
    fs::write(scripts.join("versions/s1/v1.js"), source).unwrap();
    fs::write(scripts.join("versions/s1/v2.js"), source).unwrap();
    fs::write(
        scripts.join("scripts.json"),
        r#"{
  "version": 2,
  "settings": {
    "timeoutMs": 2500,
    "memoryLimitMb": 32,
    "stopOnError": false,
    "autoUpdateEnabled": true,
    "logRetention": 300
  },
  "scripts": [
    {
      "id": "s1",
      "name": "迁移脚本",
      "description": "legacy",
      "kind": "local",
      "sourcePath": "C:\\legacy.js",
      "url": "",
      "fileName": "script-s1.js",
      "enabled": true,
      "order": 20,
      "autoUpdate": false,
      "updateIntervalHours": 12,
      "etag": "",
      "lastModified": "",
      "clientSha256": "ignored",
      "expectedSha256": "",
      "trusted": true,
      "lastError": "",
      "createdAt": "2025-11-01T10:00:00.000Z",
      "updatedAt": "2025-11-02T10:00:00.000Z",
      "lastCheckedAt": "",
      "versions": [
        {
          "id": "v2",
          "sha256": "2222222222222222222222222222222222222222222222222222222222222222",
          "size": 44,
          "savedAt": "2025-11-02T10:00:00.000Z",
          "sourceUrl": "",
          "note": "new",
          "current": true
        },
        {
          "id": "v1",
          "sha256": "1111111111111111111111111111111111111111111111111111111111111111",
          "size": 44,
          "savedAt": "2025-11-01T10:00:00.000Z",
          "sourceUrl": "",
          "note": "old",
          "current": false
        }
      ]
    }
  ],
  "bindings": [
    { "scriptId": "s1", "profileId": "*", "enabled": true }
  ]
}"#,
    )
    .unwrap();
}

fn parse_json(path: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn migrates_0_2_x_settings_profiles_scripts_and_backs_up_metadata() {
    let dir = TempDir::new().unwrap();
    write_legacy_fixture(dir.path());

    let report = nyanq_migrate::migrate_data_dir(dir.path()).unwrap();
    assert!(report.backup_dir.is_some());
    assert!(report.settings == nyanq_migrate::SectionStatus::Migrated);
    assert!(report.profiles == nyanq_migrate::SectionStatus::Migrated);
    assert!(report.scripts == nyanq_migrate::SectionStatus::Migrated);

    let settings = SettingsStore::new(dir.path().join("settings.json"));
    let loaded = settings.load();
    assert_eq!(loaded.mixed_port, 17890);
    assert_eq!(loaded.controller_port, 19090);
    assert_eq!(loaded.secret, "abcdef0123456789");
    assert!(loaded.allow_lan);
    assert!(loaded.system_proxy_enabled);
    assert!(loaded.ipv6);
    assert_eq!(loaded.mode, "global");
    assert!(loaded.tun_enabled);
    assert_eq!(loaded.log_level, "debug");
    assert_eq!(loaded.app_log_level, "warning");
    assert!(!loaded.app_log_to_file);
    assert!(loaded.auto_launch);
    assert!(loaded.start_minimized);
    assert!(!loaded.close_to_tray);
    assert!(!loaded.auto_check_update);
    assert_eq!(loaded.skipped_update_version, "v0.2.9");
    assert_eq!(loaded.theme, "light");
    assert_eq!(
        settings.load_window_bounds(),
        Some((100., 200., 1000., 700.))
    );

    let profiles = ProfileStore::open(dir.path().join("profiles"));
    assert_eq!(profiles.profiles().len(), 2);
    assert_eq!(profiles.active_id(), "remote");
    let remote = profiles.find("remote").unwrap();
    assert_eq!(remote.name, "远程订阅");
    assert!(remote.is_remote());
    assert_eq!(remote.update_interval_hours, 6);
    assert_eq!(remote.total, 5000);
    assert!(profiles.find("builtin").is_none());

    let repository = ScriptRepository::open(dir.path().join("scripts"));
    assert_eq!(repository.load_error(), None);
    assert_eq!(repository.scripts().len(), 1);
    let script = repository.find("s1").unwrap();
    assert_eq!(script.kind, ScriptSourceKind::Local);
    assert_eq!(script.order, 20);
    assert_eq!(script.update_interval_hours, 12);
    assert_eq!(script.versions.len(), 2);
    assert!(script.versions[0].current);
    assert_eq!(repository.bindings().len(), 1);
    assert_eq!(repository.bindings()[0].script_id, "s1");
    assert_eq!(repository.bindings()[0].profile_id, "*");
    assert_eq!(repository.settings().timeout_ms, 2500);
    assert_eq!(repository.settings().memory_limit_mb, 32);
    assert!(!repository.settings().stop_on_error);
    assert!(repository.settings().auto_update_enabled);
    assert_eq!(repository.settings().log_retention, 300);

    let backup = report.backup_dir.unwrap();
    assert!(backup.join("settings.ini").is_file());
    assert!(backup.join("profiles/profiles.json").is_file());
    assert!(backup.join("scripts/scripts.json").is_file());
}

#[test]
fn migration_is_idempotent_and_does_not_overwrite_new_files() {
    let dir = TempDir::new().unwrap();
    write_legacy_fixture(dir.path());
    nyanq_migrate::migrate_data_dir(dir.path()).unwrap();

    let settings_path = dir.path().join("settings.json");
    let marker = b"sentinel-settings";
    fs::write(&settings_path, marker).unwrap();
    let before = fs::read(dir.path().join("profiles/catalog.json")).unwrap();

    let report = nyanq_migrate::migrate_data_dir(dir.path()).unwrap();
    assert_eq!(fs::read(&settings_path).unwrap(), marker);
    assert_eq!(report.settings, nyanq_migrate::SectionStatus::ExistingNew);
    assert_eq!(report.profiles, nyanq_migrate::SectionStatus::ExistingNew);
    assert_eq!(report.scripts, nyanq_migrate::SectionStatus::ExistingNew);
    assert_eq!(
        fs::read(dir.path().join("profiles/catalog.json")).unwrap(),
        before
    );
}

#[test]
fn installer_mode_migrates_portable_data_and_writes_marker_once() {
    let install = TempDir::new().unwrap();
    fs::write(install.path().join("portable.flag"), []).unwrap();
    let data = install.path().join("data");
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("settings.ini"), LEGACY_SETTINGS).unwrap();

    let first = nyanq_migrate::migrate_install(install.path()).unwrap();
    assert!(!first.already_complete);
    assert!(data.join("settings.json").is_file());
    assert!(nyanq_migrate::marker_path(&data).is_file());

    let second = nyanq_migrate::migrate_install(install.path()).unwrap();
    assert!(second.already_complete);
}

#[test]
fn installer_mode_without_legacy_data_still_writes_marker() {
    let install = TempDir::new().unwrap();
    let data_dir = install.path().join("data");
    let report = nyanq_migrate::migrate_install_with_data_dir(install.path(), &data_dir).unwrap();
    assert!(!report.already_complete);
    assert_eq!(report.settings, nyanq_migrate::SectionStatus::MissingLegacy);
    assert!(nyanq_migrate::marker_path(&data_dir).is_file());
}

#[test]
fn invalid_existing_catalog_is_not_overwritten_and_reports_error() {
    let dir = TempDir::new().unwrap();
    write_legacy_fixture(dir.path());
    fs::write(dir.path().join("profiles/catalog.json"), b"{broken").unwrap();
    let before = fs::read(dir.path().join("profiles/catalog.json")).unwrap();

    let report = nyanq_migrate::migrate_data_dir(dir.path()).unwrap();
    assert_eq!(report.profiles, nyanq_migrate::SectionStatus::ExistingNew);
    assert_eq!(
        fs::read(dir.path().join("profiles/catalog.json")).unwrap(),
        before
    );
}

#[test]
fn migrated_catalog_uses_current_snake_case_schema() {
    let dir = TempDir::new().unwrap();
    write_legacy_fixture(dir.path());
    nyanq_migrate::migrate_data_dir(dir.path()).unwrap();

    let profiles = parse_json(&dir.path().join("profiles/catalog.json"));
    assert_eq!(profiles["active_id"], "remote");
    assert!(profiles["profiles"][0].get("file_name").is_some());
    assert!(profiles["profiles"][0].get("fileName").is_none());

    let scripts = parse_json(&dir.path().join("scripts/catalog.json"));
    assert_eq!(scripts["version"], 1);
    assert!(scripts["settings"].get("timeout_ms").is_some());
    assert!(scripts["scripts"][0].get("client_sha256").is_some());
    assert!(scripts["bindings"][0].get("script_id").is_some());
}

#[test]
fn script_without_versions_gets_a_recoverable_current_version() {
    let dir = TempDir::new().unwrap();
    let scripts = dir.path().join("scripts");
    fs::create_dir_all(scripts.join("files")).unwrap();
    fs::write(
        scripts.join("files/script-s2.js"),
        "function main(config) { return config; }\n",
    )
    .unwrap();
    fs::write(
        scripts.join("scripts.json"),
        r#"{
  "version": 2,
  "settings": {},
  "scripts": [{
    "id": "s2", "name": "No history", "kind": "local",
    "clientSha256": "", "versions": []
  }],
  "bindings": []
}"#,
    )
    .unwrap();

    nyanq_migrate::migrate_data_dir(dir.path()).unwrap();
    let repository = ScriptRepository::open(scripts);
    assert_eq!(repository.load_error(), None);
    let script = repository.find("s2").unwrap();
    assert_eq!(script.versions.len(), 1);
    assert!(script.versions[0].current);
    assert!(
        repository
            .script_version_path("s2", &script.versions[0].id)
            .is_file()
    );
    let expected = nyanq_core::formatters::sha256_hex(
        fs::read(repository.script_content_path("s2"))
            .unwrap()
            .as_slice(),
    );
    assert_eq!(script.client_sha256, expected);
    assert_eq!(script.versions[0].sha256, expected);
}

#[test]
fn invalid_or_missing_profile_files_are_skipped() {
    let dir = TempDir::new().unwrap();
    let profiles = dir.path().join("profiles");
    fs::create_dir_all(&profiles).unwrap();
    fs::write(profiles.join("profile-ok.yaml"), "rules: [MATCH,DIRECT]\n").unwrap();
    fs::write(
        profiles.join("profiles.json"),
        r#"{
  "version": 1,
  "active": "missing",
  "profiles": [
    {"id":"ok","name":"OK","type":"local","fileName":"profile-ok.yaml"},
    {"id":"missing","name":"Missing","type":"remote","fileName":"profile-missing.yaml"},
    {"id":"..\\evil","name":"Bad","type":"local","fileName":"..\\evil.yaml"}
  ]
}"#,
    )
    .unwrap();

    nyanq_migrate::migrate_data_dir(dir.path()).unwrap();
    let store = ProfileStore::open(profiles);
    assert_eq!(store.profiles().len(), 1);
    assert_eq!(store.profiles()[0].id, "ok");
    assert_eq!(store.active_id(), "ok");
}

#[test]
fn missing_legacy_settings_keeps_core_path_fallback_safe() {
    let dir = TempDir::new().unwrap();
    fs::write(
        dir.path().join("settings.ini"),
        "[core]\npath=C:\\NoSuch\\mihomo.exe\n",
    )
    .unwrap();
    nyanq_migrate::migrate_data_dir(dir.path()).unwrap();
    let loaded = SettingsStore::new(dir.path().join("settings.json")).load();
    assert!(loaded.core_path.is_empty());
}

#[test]
fn invalid_legacy_script_catalog_returns_error_without_creating_catalog() {
    let dir = TempDir::new().unwrap();
    let scripts = dir.path().join("scripts");
    fs::create_dir_all(&scripts).unwrap();
    fs::write(scripts.join("scripts.json"), b"{not-json").unwrap();
    let result = nyanq_migrate::migrate_data_dir(dir.path());
    assert!(result.is_err());
    assert!(!scripts.join("catalog.json").exists());
    assert_eq!(
        fs::read(scripts.join("scripts.json")).unwrap(),
        b"{not-json"
    );
}

fn _typecheck() {
    let _: ScriptSettings = ScriptSettings::default();
    let _: DateTime<Utc> = Utc::now();
    let _: PathBuf = PathBuf::new();
}
