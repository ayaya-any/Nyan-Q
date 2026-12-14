pub mod formatters;
pub mod mihomo_api;
pub mod mihomo_process;
pub mod network_probe;
pub mod paths;
pub mod profile_store;
pub mod runtime_config;
pub mod service_protocol;
pub mod settings;
pub mod system_proxy;
pub mod types;
pub mod update_checker;
#[cfg(windows)]
mod windows_startup;
pub mod yaml_doc;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REPOSITORY_URL: &str = "https://github.com/ayaya-any/Nyan-Q";

pub fn version() -> &'static str {
    VERSION
}

#[cfg(test)]
mod tests {
    use crate::mihomo_api::{parse_connections, parse_proxy_groups, parse_rules};
    use crate::profile_store::{ProfileStore, parse_profile_title, parse_subscription_userinfo};
    use crate::runtime_config::{RuntimeConfig, validate_ip_cidr};
    use crate::settings::SettingsStore;
    use crate::types::{AppSettings, ProfileKind};
    use crate::update_checker::{
        compare_versions, format_release_notes_markdown, parse_release_json, parse_sha256_sums,
    };
    use crate::yaml_doc::{DiffKind, YamlDocument, YamlNode, diff_yaml};

    #[test]
    fn settings_roundtrip_and_port_collision_fix() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let store = SettingsStore::new(&path);
        let settings = AppSettings {
            mixed_port: 9090,
            controller_port: 9090,
            mode: "GLOBAL".into(),
            tun_enabled: true,
            theme: "light".into(),
            core_path: r"C:\Tools\Mihomo\mihomo.exe".into(),
            update_etag: r#"W/"etag""#.into(),
            ..Default::default()
        };
        store.save(&settings).unwrap();
        let raw = std::fs::read(&path).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(json["settings"]["theme"], "light");

        let loaded = store.load();
        assert_eq!(loaded.mixed_port, 9090);
        assert_eq!(loaded.controller_port, 9091);
        assert_eq!(loaded.mode, "global");
        assert!(loaded.tun_enabled);
        assert_eq!(loaded.theme, "light");
        assert_eq!(loaded.secret.len(), 48);
        assert_eq!(loaded.core_path, settings.core_path);
        assert_eq!(loaded.update_etag, settings.update_etag);

        let bounds = (1520., 100., 900., 600.);
        store
            .save_window_bounds(bounds.0, bounds.1, bounds.2, bounds.3)
            .unwrap();
        assert_eq!(store.load(), loaded);
        store.save(&loaded).unwrap();
        assert_eq!(store.load_window_bounds(), Some(bounds));
    }

    #[test]
    fn old_profile_catalog_is_left_intact() {
        let dir = tempfile::tempdir().unwrap();
        let old_catalog = dir.path().join("profiles.json");
        let old_yaml = dir.path().join("profile-qt.yaml");
        let original = br#"{"version":1,"active":"qt","profiles":[{"id":"qt","name":"Old","type":"local","fileName":"profile-qt.yaml"}]}"#;
        std::fs::write(&old_catalog, original).unwrap();
        std::fs::write(&old_yaml, "rules: [MATCH,DIRECT]\n").unwrap();

        let mut store = ProfileStore::open(dir.path());
        assert!(store.profiles().is_empty());
        let new = store
            .import_raw_content(
                "New",
                b"rules: [MATCH,DIRECT]\n",
                ProfileKind::Local,
                "",
                0,
                None,
            )
            .unwrap();
        assert_eq!(ProfileStore::open(dir.path()).active_id(), new.id);
        assert_eq!(std::fs::read(old_catalog).unwrap(), original);
        assert!(old_yaml.is_file());
    }

    #[cfg(windows)]
    #[test]
    fn locked_profile_catalog_recovers_before_importing() {
        use std::os::windows::fs::OpenOptionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let yaml = b"rules:\n  - MATCH,DIRECT\n";
        let mut store = ProfileStore::open(dir.path());
        let existing = store
            .import_raw_content("Existing", yaml, ProfileKind::Local, "", 0, None)
            .unwrap();
        let catalog = store.metadata_path();
        let original = std::fs::read(&catalog).unwrap();
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&catalog)
            .unwrap();

        assert!(store.delete_profile(&existing.id).is_err());
        assert!(store.profile_path(&existing).is_file());
        let mut reopened = ProfileStore::open(dir.path());
        let error = reopened
            .import_raw_content("Blocked", yaml, ProfileKind::Local, "", 0, None)
            .unwrap_err();
        assert!(error.contains("读取配置目录索引"));
        drop(lock);
        assert_eq!(std::fs::read(&catalog).unwrap(), original);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);

        let new = reopened
            .import_raw_content("New", yaml, ProfileKind::Local, "", 0, None)
            .unwrap();
        let saved = ProfileStore::open(dir.path());
        assert!(saved.find(&existing.id).is_some());
        assert!(saved.find(&new.id).is_some());
        assert_eq!(
            saved.read_config_content(&existing.id).unwrap().as_bytes(),
            yaml
        );
    }

    #[test]
    fn invalid_profile_catalog_is_never_replaced_by_an_import() {
        for bytes in [
            b"{broken".as_slice(),
            br#"{"version":999,"active_id":"","profiles":[]}"#,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("catalog.json");
            std::fs::write(&path, bytes).unwrap();
            let mut store = ProfileStore::open(dir.path());
            assert!(
                store
                    .import_raw_content(
                        "New",
                        b"rules: [MATCH,DIRECT]\n",
                        ProfileKind::Local,
                        "",
                        0,
                        None,
                    )
                    .is_err()
            );
            assert_eq!(std::fs::read(path).unwrap(), bytes);
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }

    #[test]
    fn completed_subscription_refresh_replaces_yaml_saved_during_download() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ProfileStore::open(dir.path());
        let profile = store
            .import_raw_content(
                "Remote",
                b"rules: [MATCH,DIRECT]\n",
                ProfileKind::Remote,
                "https://example.test/profile",
                24,
                None,
            )
            .unwrap();
        store
            .save_config_content(&profile.id, "rules: [MATCH,REJECT]\n")
            .unwrap();

        let downloaded = "rules: [MATCH,remote]\n";
        store
            .apply_remote_download(&profile.id, downloaded.as_bytes(), None)
            .unwrap();
        assert_eq!(store.read_config_content(&profile.id).unwrap(), downloaded);
    }

    #[cfg(windows)]
    #[test]
    fn yaml_replacement_is_committed_only_when_the_catalog_can_be_written() {
        use std::os::windows::fs::OpenOptionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let mut store = ProfileStore::open(dir.path());
        let initial = "rules:\n  - MATCH,DIRECT\n";
        let edited = "rules:\n  - MATCH,REJECT\n";
        let downloaded = "rules:\n  - MATCH,REJECT-DROP\n";
        let usage = parse_subscription_userinfo("upload=11; download=12; total=100");
        let profile = store
            .import_raw_content(
                "Remote",
                initial.as_bytes(),
                ProfileKind::Remote,
                "https://example.test/profile",
                24,
                None,
            )
            .unwrap();
        let catalog = store.metadata_path();
        let original = std::fs::read(&catalog).unwrap();
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&catalog)
            .unwrap();

        let edit_error = store.save_config_content(&profile.id, edited).unwrap_err();
        assert!(edit_error.contains("写入配置目录索引失败"));
        assert_eq!(store.read_config_content(&profile.id).unwrap(), initial);
        let refresh_error = store
            .apply_remote_download(&profile.id, downloaded.as_bytes(), Some(usage.clone()))
            .unwrap_err();
        assert!(refresh_error.contains("写入配置目录索引失败"));
        assert_eq!(store.read_config_content(&profile.id).unwrap(), initial);
        assert_eq!(store.find(&profile.id).unwrap().total, 0);
        drop(lock);

        assert_eq!(std::fs::read(&catalog).unwrap(), original);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
        let saved = store.save_config_content(&profile.id, edited).unwrap();
        assert_eq!(
            ProfileStore::open(dir.path())
                .read_config_content(&profile.id)
                .unwrap(),
            edited
        );
        assert!(!store.profile_path(&profile).exists());
        store
            .apply_remote_download(&profile.id, downloaded.as_bytes(), Some(usage))
            .unwrap();
        let reopened = ProfileStore::open(dir.path());
        assert_eq!(reopened.active_id(), profile.id);
        assert_eq!(
            reopened.read_config_content(&profile.id).unwrap(),
            downloaded
        );
        assert_eq!(reopened.find(&profile.id).unwrap().total, 100);
        assert!(!store.profile_path(&saved).exists());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn imported_profile_becomes_active_even_with_an_existing_profile() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ProfileStore::open(dir.path());
        let yaml = b"rules:\n  - MATCH,DIRECT\n";
        let first = store
            .import_raw_content("First", yaml, ProfileKind::Local, "", 0, None)
            .unwrap();
        let second = store
            .import_raw_content(
                "Second",
                yaml,
                ProfileKind::Remote,
                "https://example.test/new",
                24,
                None,
            )
            .unwrap();
        assert!(second.active);
        let reopened = ProfileStore::open(dir.path());
        assert_eq!(reopened.active_id(), second.id);
        assert!(!reopened.find(&first.id).unwrap().active);
    }

    #[test]
    fn yaml_order_anchors_and_merge_keys() {
        let src = r#"
base: &base
  a: 1
  b: "0123"
child:
  <<: *base
  a: 99
  c: true
"#;
        let doc = YamlDocument::parse(src).unwrap();
        let child = doc.root.get("child").unwrap();
        assert_eq!(child.get("a").unwrap().as_int(), Some(99));
        assert_eq!(child.get("b").unwrap().as_str(), Some("0123"));
        assert_eq!(child.get("c").unwrap().as_bool(), Some(true));
        let dumped = doc.dump(2);
        let reparsed = YamlDocument::parse(&dumped).unwrap();
        assert_eq!(
            reparsed
                .root
                .get("child")
                .unwrap()
                .get("b")
                .unwrap()
                .as_str(),
            Some("0123")
        );
    }

    #[test]
    fn yaml_diff_lcs_rules() {
        let before = YamlDocument::parse("rules:\n  - A\n  - B\n  - C\n").unwrap();
        let after = YamlDocument::parse("rules:\n  - X\n  - A\n  - B\n  - C\n").unwrap();
        let d = diff_yaml(&before.root, &after.root, 100);
        assert_eq!(d.total, 1);
        assert_eq!(d.entries[0].path, "rules");
        assert_eq!(d.entries[0].kind, DiffKind::Added);
        assert_eq!(d.entries[0].after, "\"X\"");
    }

    #[test]
    fn runtime_config_strips_managed_keys_and_merges_tun() {
        let raw = r#"
mixed-port: 1111
external-controller: 0.0.0.0:9999
proxies: []
tun:
  stack: mixed
  mtu: 1400
  strict-route: true
  inet4-route-exclude-address:
    - 175.45.34.88/32
  route-exclude-address:
    - 222.73.105.170/32
rules:
  - MATCH,DIRECT
...
"#;
        let settings = AppSettings {
            mixed_port: 7890,
            controller_port: 9090,
            secret: "abc'def".to_string(),
            tun_enabled: true,
            ..Default::default()
        };
        let built = RuntimeConfig::build(raw, &settings).unwrap();
        assert!(!built.yaml.contains("1111"));
        assert!(!built.yaml.contains("\n...\n"));
        assert!(built.yaml.contains("secret: 'abc''def'"));
        assert!(built.yaml.contains("enhanced-mode: fake-ip"));
        assert!(built.yaml.contains("stack: mixed"));
        assert!(built.yaml.contains("mtu: 1400"));
        assert!(built.yaml.contains("222.73.105.170/32"));
        assert!(built.yaml.contains("175.45.34.88/32"));
        // Verify resulting YAML parses as a single valid document
        let doc = YamlDocument::parse(&built.yaml).unwrap();
        assert!(doc.root.get("tun").is_some());
        assert!(doc.root.get("dns").is_some());
    }

    #[test]
    fn runtime_config_rejects_invalid_cidr() {
        assert!(validate_ip_cidr("192.168.1.0/24").is_some());
        assert!(validate_ip_cidr("fe80::/10").is_some());
        assert!(validate_ip_cidr("example.com/32").is_none());
        assert!(validate_ip_cidr("192.168.1.1/33").is_none());
    }

    #[test]
    fn profile_store_import_headers_and_crud() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ProfileStore::open(dir.path());
        let yaml = b"mixed-port: 7890\nproxies: []\nrules:\n  - MATCH,DIRECT\n";
        let ui =
            parse_subscription_userinfo("upload=100; download=200; total=1000; expire=1900000000");
        assert_eq!(ui.upload, 100);
        assert_eq!(ui.download, 200);
        assert_eq!(ui.total, 1000);
        assert_eq!(ui.expire_at, 1900000000);
        assert_eq!(
            parse_profile_title("base64:5rWL6K+V"),
            Some("测试".to_string())
        );

        let p = store
            .import_raw_content(
                "Sub",
                yaml,
                ProfileKind::Remote,
                "https://example.com/sub",
                24,
                Some(ui),
            )
            .unwrap();
        assert!(p.active);
        let p2 = store
            .import_raw_content("Sub", yaml, ProfileKind::Local, "", 0, None)
            .unwrap();
        assert_eq!(p2.name, "Sub (2)");
        assert!(p2.active);
        assert_eq!(store.active_id(), p2.id);

        store.set_active(&p.id).unwrap();
        assert_eq!(store.active_id(), p.id);
        store.delete_profile(&p.id).unwrap();
        assert_eq!(store.active_id(), p2.id);
    }

    #[test]
    fn mihomo_api_parsers_work() {
        let proxies_json = serde_json::json!({
            "proxies": {
                "GLOBAL": { "type": "Selector", "all": ["DIRECT"], "now": "DIRECT" },
                "Auto": { "type": "URLTest", "all": ["HK"], "now": "" },
                "Proxy": { "type": "Selector", "all": ["Auto", "HK"], "now": "HK" },
                "HK": { "type": "Shadowsocks", "udp": true, "alive": true, "history": [{ "delay": 42 }] }
            }
        });
        let groups = parse_proxy_groups(&proxies_json);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].name, "Proxy");
        assert_eq!(groups[1].name, "Auto");
        assert_eq!(groups[1].now, "HK");
        assert_eq!(groups[0].nodes[1].delay, 42);

        let conns_json = serde_json::json!({
            "uploadTotal": 123,
            "downloadTotal": 456,
            "connections": [{
                "id": "c1",
                "metadata": {
                    "host": "api.github.com",
                    "destinationIP": "140.82.114.6",
                    "destinationPort": "443",
                    "dnsMode": "fake-ip",
                    "network": "tcp",
                    "type": "HTTPS"
                },
                "rule": "DOMAIN-SUFFIX",
                "chains": ["HK", "Proxy"],
                "upload": 10,
                "download": 20
            }]
        });
        let snap = parse_connections(&conns_json);
        assert_eq!(snap.connections.len(), 1);
        assert_eq!(snap.connections[0].host, "api.github.com:443");
        assert_eq!(snap.connections[0].dns_mode, "fake-ip");
        assert_eq!(snap.connections[0].chain, "HK → Proxy");

        let rules_json = serde_json::json!({
            "rules": [
                { "type": "DOMAIN-SUFFIX", "payload": "github.com", "proxy": "Proxy" },
                { "type": "", "payload": "bad", "proxy": "DIRECT" }
            ]
        });
        let rules = parse_rules(&rules_json);
        assert_eq!(rules.len(), 1);
    }

    #[test]
    fn update_checker_parsers_and_versions() {
        assert_eq!(compare_versions("v0.2.10", "0.2.9"), 1);
        assert_eq!(compare_versions("0.2.9", "0.2.9"), 0);
        let sums = parse_sha256_sums(
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  *./Nyan-Q-0.3.0-win64-setup.exe\n",
        );
        assert!(sums.contains_key("nyan-q-0.3.0-win64-setup.exe"));
        let rel = serde_json::json!({
            "tag_name": "v0.3.0",
            "html_url": "https://github.com/ayaya-any/Nyan-Q/releases/tag/v0.3.0",
            "published_at": "2026-12-08T00:00:00Z",
            "body": "See https://github.com/ayaya-any/Nyan-Q/pull/42",
            "assets": [
                { "name": "SHA256SUMS.txt", "browser_download_url": "https://github.com/ayaya-any/Nyan-Q/releases/download/v0.3.0/SHA256SUMS.txt", "size": 100 },
                { "name": "Nyan-Q-0.3.0-win64-setup.exe", "browser_download_url": "https://github.com/ayaya-any/Nyan-Q/releases/download/v0.3.0/Nyan-Q-0.3.0-win64-setup.exe", "size": 5000 }
            ]
        });
        let info = parse_release_json(&rel, false).unwrap();
        assert_eq!(info.version, "0.3.0");
        assert!(info.asset.unwrap().is_installer);
        assert!(info.notes_markdown.contains("[#42]("));
        assert!(format_release_notes_markdown("`https://github.com/a/b/pull/1`").contains('`'));
        let _ = YamlNode::null();
    }
}
