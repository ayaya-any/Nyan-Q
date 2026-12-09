use chrono::{DateTime, Local, TimeZone, Utc};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::net::UdpSocket;
use std::path::Path;
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DelayTier {
    Untested,
    Timeout,
    Fast,
    Medium,
    Slow,
}

pub fn delay_tier(delay_ms: i32) -> DelayTier {
    if delay_ms < 0 {
        DelayTier::Untested
    } else if delay_ms == 0 {
        DelayTier::Timeout
    } else if delay_ms < 200 {
        DelayTier::Fast
    } else if delay_ms < 500 {
        DelayTier::Medium
    } else {
        DelayTier::Slow
    }
}

pub fn delay_text(node_name: &str, delay_ms: i32) -> String {
    if node_name.eq_ignore_ascii_case("DIRECT") {
        return "直连".to_string();
    }
    if node_name.eq_ignore_ascii_case("REJECT") {
        return "拒绝".to_string();
    }
    if delay_ms < 0 {
        "未测速".to_string()
    } else if delay_ms == 0 {
        "超时".to_string()
    } else {
        format!("{delay_ms} ms")
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < MB {
        format!("{:.1} KB", b / KB)
    } else if b < GB {
        format!("{:.1} MB", b / MB)
    } else if b < TB {
        format!("{:.2} GB", b / GB)
    } else {
        format!("{:.2} TB", b / TB)
    }
}

pub fn format_quota_bytes(bytes: i64) -> String {
    let b = bytes.max(0) as u64;
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;
    let v = b as f64;
    if v < KB {
        format!("{b} B")
    } else if v < MB {
        format!("{:.1} KB", v / KB)
    } else if v < GB {
        format!("{:.2} MB", v / MB)
    } else if v < TB {
        format!("{:.2} GB", v / GB)
    } else {
        format!("{:.2} TB", v / TB)
    }
}

pub fn format_rate(bps: u64) -> String {
    format!("{}/s", format_bytes(bps))
}

pub fn format_duration(seconds: u64) -> String {
    let h = seconds / 3600;
    let m = (seconds % 3600) / 60;
    let s = seconds % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

pub fn format_percent(part: i64, total: i64) -> String {
    if total <= 0 {
        return "不限".to_string();
    }
    let ratio = ((part.max(0) as f64 / total as f64) * 100.0).clamp(0.0, 100.0);
    format!("{ratio:.1}%")
}

pub fn format_expiry(expire_at: i64) -> String {
    if expire_at <= 0 {
        return "长期有效".to_string();
    }
    let now = Utc::now().timestamp();
    if expire_at < now {
        return "已过期".to_string();
    }
    match Local.timestamp_opt(expire_at, 0).single() {
        Some(dt) => dt.format("%Y-%m-%d").to_string(),
        None => "长期有效".to_string(),
    }
}

pub fn format_relative_time(dt: Option<DateTime<Utc>>) -> String {
    let Some(dt) = dt else {
        return "从未".to_string();
    };
    let diff = Utc::now().signed_duration_since(dt).num_seconds();
    if diff < 60 {
        "刚刚".to_string()
    } else if diff < 3600 {
        format!("{} 分钟前", diff / 60)
    } else if diff < 86400 {
        format!("{} 小时前", diff / 3600)
    } else if diff < 86400 * 30 {
        format!("{} 天前", diff / 86400)
    } else {
        dt.with_timezone(&Local).format("%Y-%m-%d").to_string()
    }
}

pub fn format_local_datetime(dt: Option<DateTime<Utc>>) -> String {
    match dt {
        Some(dt) => dt.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string(),
        None => "从未".to_string(),
    }
}

pub fn format_update_interval(hours: u32) -> String {
    if hours == 0 {
        "关闭".to_string()
    } else {
        format!("每 {hours} 小时")
    }
}

pub fn proxy_type_display(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "selector" => "手动选择".to_string(),
        "urltest" => "自动测速".to_string(),
        "fallback" => "故障转移".to_string(),
        "loadbalance" => "负载均衡".to_string(),
        "relay" => "链式代理".to_string(),
        "direct" => "直连".to_string(),
        "reject" | "rejectdrop" => "拒绝".to_string(),
        "compatible" => "兼容".to_string(),
        "pass" => "跳过".to_string(),
        "shadowsocks" | "ss" => "Shadowsocks".to_string(),
        "shadowsocksr" | "ssr" => "ShadowsocksR".to_string(),
        "vmess" => "VMess".to_string(),
        "vless" => "VLESS".to_string(),
        "trojan" => "Trojan".to_string(),
        "hysteria" => "Hysteria".to_string(),
        "hysteria2" => "Hysteria2".to_string(),
        "tuic" => "TUIC".to_string(),
        "wireguard" => "WireGuard".to_string(),
        "anytls" => "AnyTLS".to_string(),
        "socks5" => "SOCKS5".to_string(),
        "http" => "HTTP".to_string(),
        "snell" => "Snell".to_string(),
        other if !other.is_empty() => raw.to_string(),
        _ => "未知".to_string(),
    }
}

pub fn url_host_display(raw: &str) -> String {
    Url::parse(raw)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| raw.to_string())
}

pub fn mask_secret_url(raw: &str) -> String {
    let Ok(mut url) = Url::parse(raw.trim()) else {
        return raw.to_string();
    };
    let pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(k, v)| {
            let lower = k.to_ascii_lowercase();
            let sensitive = lower.contains("token")
                || lower.contains("key")
                || lower.contains("secret")
                || lower.contains("sign")
                || lower.contains("password");
            if sensitive && !v.is_empty() {
                (k.into_owned(), "***".to_string())
            } else {
                (k.into_owned(), v.into_owned())
            }
        })
        .collect();
    if !pairs.is_empty() {
        let mut ser = url::form_urlencoded::Serializer::new(String::new());
        for (k, v) in pairs {
            ser.append_pair(&k, &v);
        }
        url.set_query(Some(&ser.finish()));
    }
    url.to_string()
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

pub fn write_file_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("tmp");
    let tmp_name = format!(
        ".{file_name}.{}.{}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    );
    let tmp_path = path.with_file_name(tmp_name);
    {
        let mut file = std::fs::File::create(&tmp_path)?;
        file.write_all(data)?;
        file.sync_all()?;
    }
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        // On Windows, rename fails if destination already exists; replace atomically or remove+rename
        #[cfg(windows)]
        {
            if replace_file_windows(&tmp_path, path).is_ok() {
                return Ok(());
            }
        }
        let _ = std::fs::remove_file(path);
        if let Err(err2) = std::fs::rename(&tmp_path, path) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(if err2.kind() == std::io::ErrorKind::NotFound {
                err
            } else {
                err2
            });
        }
    }
    Ok(())
}

#[cfg(windows)]
fn replace_file_windows(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };

    let from_w: Vec<u16> = from.as_os_str().encode_wide().chain(Some(0)).collect();
    let to_w: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();
    let ok = unsafe {
        MoveFileExW(
            from_w.as_ptr(),
            to_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

pub fn local_lan_ip() -> String {
    // Non-sending UDP connect trick finds the active outbound interface IPv4 immediately.
    if let Ok(socket) = UdpSocket::bind("0.0.0.0:0")
        && socket.connect("223.5.5.5:53").is_ok()
        && let Ok(std::net::SocketAddr::V4(addr)) = socket.local_addr()
    {
        let ip = *addr.ip();
        if !ip.is_loopback() && !ip.is_link_local() && !ip.is_unspecified() {
            return ip.to_string();
        }
    }
    "未获取".to_string()
}

pub fn localized_country_name(code: &str, fallback: &str) -> String {
    let name = match code.trim().to_ascii_uppercase().as_str() {
        "CN" => "中国",
        "HK" => "香港",
        "TW" => "台湾",
        "MO" => "澳门",
        "JP" => "日本",
        "KR" => "韩国",
        "SG" => "新加坡",
        "US" => "美国",
        "GB" | "UK" => "英国",
        "DE" => "德国",
        "FR" => "法国",
        "NL" => "荷兰",
        "CA" => "加拿大",
        "AU" => "澳大利亚",
        "NZ" => "新西兰",
        "RU" => "俄罗斯",
        "IN" => "印度",
        "ID" => "印度尼西亚",
        "MY" => "马来西亚",
        "TH" => "泰国",
        "VN" => "越南",
        "PH" => "菲律宾",
        "TR" => "土耳其",
        "CH" => "瑞士",
        "SE" => "瑞典",
        "NO" => "挪威",
        "FI" => "芬兰",
        "DK" => "丹麦",
        "IT" => "意大利",
        "ES" => "西班牙",
        "PT" => "葡萄牙",
        "PL" => "波兰",
        "IE" => "爱尔兰",
        "AT" => "奥地利",
        "BE" => "比利时",
        "CZ" => "捷克",
        "UA" => "乌克兰",
        "BR" => "巴西",
        "AR" => "阿根廷",
        "MX" => "墨西哥",
        "CL" => "智利",
        "ZA" => "南非",
        "AE" => "阿联酋",
        "IL" => "以色列",
        _ => "",
    };
    if !name.is_empty() {
        name.to_string()
    } else if !fallback.trim().is_empty() {
        fallback.trim().to_string()
    } else {
        code.trim().to_ascii_uppercase()
    }
}
