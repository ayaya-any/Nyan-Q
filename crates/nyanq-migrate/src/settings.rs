use nyanq_core::settings::{
    SettingsStore, normalize_app_log_level, normalize_core_log_level, normalize_mode,
    normalize_theme,
};
use nyanq_core::types::AppSettings;
use std::collections::BTreeMap;
use std::path::Path;

use crate::SectionStatus;

type IniMap = BTreeMap<String, BTreeMap<String, String>>;

pub fn migrate(data_dir: &Path) -> Result<SectionStatus, String> {
    let current = data_dir.join("settings.json");
    if current.is_file() {
        return Ok(SectionStatus::ExistingNew);
    }
    let legacy = data_dir.join("settings.ini");
    if !legacy.is_file() {
        return Ok(SectionStatus::MissingLegacy);
    }

    let text =
        std::fs::read_to_string(&legacy).map_err(|e| format!("读取旧版 settings.ini 失败：{e}"))?;
    let map = parse_ini_text(&text);
    let defaults = AppSettings::default();
    let mut settings = AppSettings {
        mixed_port: get_u16(&map, "network", "mixedPort").unwrap_or(defaults.mixed_port),
        controller_port: get_u16(&map, "network", "controllerPort")
            .unwrap_or(defaults.controller_port),
        secret: get_str(&map, "network", "secret")
            .unwrap_or_default()
            .trim()
            .to_string(),
        allow_lan: get_bool(&map, "network", "allowLan").unwrap_or(false),
        system_proxy_enabled: get_bool(&map, "network", "systemProxy").unwrap_or(false),
        ipv6: get_bool(&map, "network", "ipv6").unwrap_or(false),
        mode: normalize_mode(get_str(&map, "network", "mode").unwrap_or("rule")),
        tun_enabled: get_bool(&map, "network", "tun").unwrap_or(false),
        log_level: normalize_core_log_level(get_str(&map, "core", "logLevel").unwrap_or("info")),
        core_path: get_str(&map, "core", "path")
            .unwrap_or_default()
            .trim()
            .to_string(),
        delay_test_url: get_str(&map, "core", "delayTestUrl")
            .unwrap_or(&defaults.delay_test_url)
            .trim()
            .to_string(),
        app_log_level: normalize_app_log_level(get_str(&map, "logging", "level").unwrap_or("info")),
        app_log_to_file: get_bool(&map, "logging", "toFile").unwrap_or(true),
        auto_launch: get_bool(&map, "behavior", "autoLaunch").unwrap_or(false),
        start_minimized: get_bool(&map, "behavior", "startMinimized").unwrap_or(false),
        close_to_tray: get_bool(&map, "behavior", "closeToTray").unwrap_or(true),
        auto_check_update: get_bool(&map, "update", "autoCheck").unwrap_or(true),
        skipped_update_version: get_str(&map, "update", "skippedVersion")
            .unwrap_or_default()
            .trim()
            .to_string(),
        update_etag: get_str(&map, "update", "etag")
            .unwrap_or_default()
            .trim()
            .to_string(),
        last_update_check_at: get_i64(&map, "update", "lastCheckAt").unwrap_or(0),
        theme: normalize_theme(get_str(&map, "appearance", "theme").unwrap_or("dark")),
    };
    if !settings.core_path.is_empty() && !Path::new(&settings.core_path).is_file() {
        // An old install location must not prevent the new bundled core from starting.
        settings.core_path.clear();
    }
    if settings.delay_test_url.is_empty() {
        settings.delay_test_url = defaults.delay_test_url;
    }

    let store = SettingsStore::new(&current);
    store
        .save(&settings)
        .map_err(|e| format!("写入新版 settings.json 失败：{e}"))?;
    if let Some((x, y, w, h)) = parse_window_bounds(get_str(&map, "window", "rect")) {
        store
            .save_window_bounds(x, y, w, h)
            .map_err(|e| format!("写入窗口位置失败：{e}"))?;
    }
    Ok(SectionStatus::Migrated)
}

fn parse_ini_text(content: &str) -> IniMap {
    let mut map: IniMap = BTreeMap::new();
    let mut section = String::new();
    for raw_line in content.trim_start_matches('\u{feff}').lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_string();
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            map.entry(section.clone())
                .or_default()
                .insert(key.trim().to_string(), unquote_ini_value(value.trim()));
        }
    }
    map
}

fn unquote_ini_value(value: &str) -> String {
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        let inner = &value[1..value.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        out
    } else {
        value.to_string()
    }
}

fn get_str<'a>(map: &'a IniMap, section: &str, key: &str) -> Option<&'a str> {
    map.get(section)
        .and_then(|entries| entries.get(key))
        .map(String::as_str)
}

fn get_u16(map: &IniMap, section: &str, key: &str) -> Option<u16> {
    get_str(map, section, key)?
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|port| *port > 0)
}

fn get_i64(map: &IniMap, section: &str, key: &str) -> Option<i64> {
    get_str(map, section, key)?.trim().parse::<i64>().ok()
}

fn get_bool(map: &IniMap, section: &str, key: &str) -> Option<bool> {
    match get_str(map, section, key)?
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn parse_window_bounds(raw: Option<&str>) -> Option<(f32, f32, f32, f32)> {
    let parts: Vec<f32> = raw?
        .split(',')
        .filter_map(|part| part.trim().parse::<f32>().ok())
        .collect();
    (parts.len() == 4
        && parts.iter().all(|value| value.is_finite())
        && parts[2] >= 600.0
        && parts[3] >= 400.0)
        .then(|| (parts[0], parts[1], parts[2], parts[3]))
}
