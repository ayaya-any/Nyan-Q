use crate::formatters::write_file_atomic;
use crate::paths::{AppPaths, LATEST_RELEASE_API_URL};
use crate::types::{UpdateAsset, UpdateInfo};
use futures_util::StreamExt;
use regex::Regex;
use reqwest::header::{ACCEPT, CACHE_CONTROL, ETAG, IF_NONE_MATCH};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;
use url::Url;

const MAX_CHECKSUMS_SIZE: usize = 512 * 1024;
const MAX_DOWNLOAD_SIZE: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ReleaseCache {
    etag: String,
    payload: String,
}

#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum UpdateCheckOutcome {
    UpdateAvailable { info: UpdateInfo, etag: String },
    UpToDate { etag: String },
}

pub struct UpdateChecker {
    api_url: String,
    updates_dir: PathBuf,
    portable: bool,
    current_version: String,
}

impl UpdateChecker {
    pub fn new(
        api_url: impl Into<String>,
        updates_dir: impl Into<PathBuf>,
        portable: bool,
        current_version: impl Into<String>,
    ) -> Self {
        Self {
            api_url: api_url.into(),
            updates_dir: updates_dir.into(),
            portable,
            current_version: current_version.into(),
        }
    }

    pub fn default_checker() -> Self {
        Self::new(
            LATEST_RELEASE_API_URL,
            AppPaths::updates_dir(),
            AppPaths::is_portable(),
            crate::VERSION,
        )
    }

    fn cache_path(&self) -> PathBuf {
        self.updates_dir.join("latest-release.json")
    }

    fn load_cached_release(&self) -> Option<(String, UpdateInfo)> {
        let raw = std::fs::read_to_string(self.cache_path()).ok()?;
        let cache: ReleaseCache = serde_json::from_str(&raw).ok()?;
        let val: Value = serde_json::from_str(&cache.payload).ok()?;
        let info = parse_release_json(&val, self.portable)?;
        Some((cache.etag, info))
    }

    fn save_cached_release(&self, etag: &str, payload: &str) {
        let _ = std::fs::create_dir_all(&self.updates_dir);
        let cache = ReleaseCache {
            etag: etag.to_string(),
            payload: payload.to_string(),
        };
        if let Ok(bytes) = serde_json::to_vec(&cache) {
            let _ = write_file_atomic(&self.cache_path(), &bytes);
        }
    }

    async fn send_with_fallback<F, Fut>(
        proxy_port: Option<u16>,
        timeout: Duration,
        make_req: F,
    ) -> Result<reqwest::Response, String>
    where
        F: Fn(reqwest::Client) -> Fut,
        Fut: std::future::Future<Output = Result<reqwest::Response, reqwest::Error>>,
    {
        let use_proxy = proxy_port.filter(|&p| p > 0);
        if let Some(port) = use_proxy {
            let proxy_client = reqwest::Client::builder()
                .timeout(timeout)
                .user_agent(format!("Nyan-Q/{}", crate::VERSION))
                .proxy(
                    reqwest::Proxy::all(format!("http://127.0.0.1:{port}"))
                        .map_err(|e| format!("配置代理失败：{e}"))?,
                )
                .build()
                .map_err(|e| format!("创建代理客户端失败：{e}"))?;

            match make_req(proxy_client).await {
                Ok(resp) => return Ok(resp),
                Err(_) => {
                    // Proxy transport failed before receiving any HTTP response -> direct NoProxy fallback
                }
            }
        }

        let direct_client = reqwest::Client::builder()
            .timeout(timeout)
            .user_agent(format!("Nyan-Q/{}", crate::VERSION))
            .no_proxy()
            .build()
            .map_err(|e| format!("创建直连客户端失败：{e}"))?;

        make_req(direct_client)
            .await
            .map_err(|e| format!("网络请求失败：{e}"))
    }

    pub async fn check_for_updates(
        &self,
        proxy_port: Option<u16>,
        stored_etag: &str,
    ) -> Result<UpdateCheckOutcome, String> {
        let cached = self.load_cached_release();
        let effective_etag = if !stored_etag.trim().is_empty() && cached.is_some() {
            stored_etag.trim().to_string()
        } else if let Some((ref ce, _)) = cached {
            ce.clone()
        } else {
            String::new()
        };

        let url = self.api_url.clone();
        let etag_hdr = effective_etag.clone();
        let resp = Self::send_with_fallback(proxy_port, Duration::from_secs(15), move |client| {
            let url = url.clone();
            let etag_hdr = etag_hdr.clone();
            async move {
                let mut req = client
                    .get(&url)
                    .header(ACCEPT, "application/vnd.github+json")
                    .header("X-GitHub-Api-Version", "2022-11-28")
                    .header(CACHE_CONTROL, "no-cache");
                if !etag_hdr.is_empty() {
                    req = req.header(IF_NONE_MATCH, etag_hdr);
                }
                req.send().await
            }
        })
        .await?;

        let status = resp.status().as_u16();
        let resp_etag = resp
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|| effective_etag.clone());

        if status == 304
            && let Some((_, info)) = cached
        {
            if compare_versions(&info.version, &self.current_version) > 0 {
                return Ok(UpdateCheckOutcome::UpdateAvailable {
                    info,
                    etag: resp_etag,
                });
            }
            return Ok(UpdateCheckOutcome::UpToDate { etag: resp_etag });
        }

        if !(200..300).contains(&status) {
            return Err(format!("检查更新失败（GitHub API 返回 HTTP {status}）"));
        }

        let body = resp
            .text()
            .await
            .map_err(|e| format!("读取更新响应失败：{e}"))?;
        let val: Value =
            serde_json::from_str(&body).map_err(|e| format!("解析更新响应失败：{e}"))?;

        if val.get("draft").and_then(Value::as_bool).unwrap_or(false)
            || val
                .get("prerelease")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        {
            return Ok(UpdateCheckOutcome::UpToDate { etag: resp_etag });
        }

        let Some(info) = parse_release_json(&val, self.portable) else {
            return Err("更新响应缺少有效版本信息".to_string());
        };
        self.save_cached_release(&resp_etag, &body);

        if compare_versions(&info.version, &self.current_version) > 0 {
            Ok(UpdateCheckOutcome::UpdateAvailable {
                info,
                etag: resp_etag,
            })
        } else {
            Ok(UpdateCheckOutcome::UpToDate { etag: resp_etag })
        }
    }

    pub async fn fetch_checksums(
        &self,
        checksums_url: &str,
        proxy_port: Option<u16>,
    ) -> Result<HashMap<String, String>, String> {
        if !is_allowed_update_url(checksums_url) {
            return Err("SHA256SUMS.txt 下载地址不受信任".to_string());
        }
        let url = checksums_url.to_string();
        let resp = Self::send_with_fallback(proxy_port, Duration::from_secs(20), move |client| {
            let url = url.clone();
            async move {
                client
                    .get(&url)
                    .header(ACCEPT, "text/plain, */*")
                    .header(CACHE_CONTROL, "no-cache")
                    .send()
                    .await
            }
        })
        .await?;

        if !resp.status().is_success() {
            return Err(format!(
                "下载 SHA256SUMS.txt 失败（HTTP {}）",
                resp.status().as_u16()
            ));
        }

        let mut buf = Vec::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| format!("读取 SHA256SUMS.txt 失败：{e}"))?;
            if buf.len() + chunk.len() > MAX_CHECKSUMS_SIZE {
                return Err("SHA256SUMS.txt 超过 512 KB 限制".to_string());
            }
            buf.extend_from_slice(&chunk);
        }
        let text = String::from_utf8(buf)
            .map_err(|_| "SHA256SUMS.txt 不是有效的 UTF-8 文本".to_string())?;
        Ok(parse_sha256_sums(&text))
    }

    /// Downloads & strictly verifies the update asset against `SHA256SUMS.txt`.
    /// Reuses an existing verified file if already present in `updates_dir`.
    pub async fn download_and_verify<F>(
        &self,
        info: &UpdateInfo,
        proxy_port: Option<u16>,
        mut on_progress: F,
    ) -> Result<(PathBuf, String), String>
    where
        F: FnMut(u64, u64),
    {
        let asset = info
            .asset
            .as_ref()
            .ok_or_else(|| "当前发布未提供可下载的 Windows 产物".to_string())?;
        if !is_safe_file_name(&asset.name) {
            return Err("更新文件名包含非法字符".to_string());
        }
        if !is_allowed_update_url(&asset.download_url) {
            return Err("更新产物下载地址不受信任".to_string());
        }
        let checksums_url = info
            .checksums_url
            .as_deref()
            .ok_or_else(|| "此版本缺少 SHA256SUMS.txt，已拒绝下载以确保安全".to_string())?;

        let sums = self.fetch_checksums(checksums_url, proxy_port).await?;
        let expected_sha = sums
            .get(&asset.name.to_ascii_lowercase())
            .cloned()
            .ok_or_else(|| format!("SHA256SUMS.txt 中未找到 {} 的校验和", asset.name))?;

        std::fs::create_dir_all(&self.updates_dir).map_err(|e| format!("创建更新目录失败：{e}"))?;
        self.cleanup_old_installers(Some(&asset.name));

        let final_path = self.updates_dir.join(&asset.name);
        if final_path.is_file() {
            let check_path = final_path.clone();
            let actual = tokio::task::spawn_blocking(move || compute_file_sha256(&check_path))
                .await
                .map_err(|e| format!("校验已有安装包失败：{e}"))?;
            if let Ok(hash) = actual
                && hash.eq_ignore_ascii_case(&expected_sha)
            {
                return Ok((final_path, hash));
            }
            let _ = std::fs::remove_file(&final_path);
        }

        let part_path = self.updates_dir.join(format!("{}.part", asset.name));
        let _ = std::fs::remove_file(&part_path);

        let url = asset.download_url.clone();
        let resp = Self::send_with_fallback(proxy_port, Duration::from_secs(120), move |client| {
            let url = url.clone();
            async move {
                client
                    .get(&url)
                    .header(ACCEPT, "application/octet-stream, */*")
                    .header(CACHE_CONTROL, "no-cache")
                    .send()
                    .await
            }
        })
        .await?;

        if !resp.status().is_success() {
            return Err(format!("下载更新包失败（HTTP {}）", resp.status().as_u16()));
        }

        let total = resp.content_length().unwrap_or(asset.size);
        let mut received = 0u64;
        let mut hasher = Sha256::new();
        let mut file =
            std::fs::File::create(&part_path).map_err(|e| format!("创建临时下载文件失败：{e}"))?;

        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = match chunk {
                Ok(c) => c,
                Err(e) => {
                    drop(file);
                    let _ = std::fs::remove_file(&part_path);
                    return Err(format!("下载中断：{e}"));
                }
            };
            received = received.saturating_add(chunk.len() as u64);
            if received > MAX_DOWNLOAD_SIZE {
                drop(file);
                let _ = std::fs::remove_file(&part_path);
                return Err("更新包超过 512 MB 限制".to_string());
            }
            hasher.update(&chunk);
            if let Err(e) = file.write_all(&chunk) {
                drop(file);
                let _ = std::fs::remove_file(&part_path);
                return Err(format!("写入更新文件失败：{e}"));
            }
            on_progress(received, total);
        }
        let _ = file.flush();
        drop(file);

        let actual_sha = hex::encode(hasher.finalize());
        if !actual_sha.eq_ignore_ascii_case(&expected_sha) {
            let _ = std::fs::remove_file(&part_path);
            return Err(format!(
                "SHA-256 校验失败（期望 {}…，实际 {}…）",
                &expected_sha[..16],
                &actual_sha[..16]
            ));
        }

        let _ = std::fs::remove_file(&final_path);
        std::fs::rename(&part_path, &final_path)
            .map_err(|e| format!("移动已校验更新包失败：{e}"))?;

        Ok((final_path, actual_sha))
    }

    pub fn cleanup_old_installers(&self, keep_file_name: Option<&str>) {
        let Ok(entries) = std::fs::read_dir(&self.updates_dir) else {
            return;
        };
        static PKG_RE: OnceLock<Regex> = OnceLock::new();
        let re = PKG_RE.get_or_init(|| {
            Regex::new(r"(?i)^Nyan-Q-([0-9]+(?:\.[0-9]+)+)-win64(?:-setup\.exe|\.zip)$")
                .expect("pkg regex")
        });

        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if keep_file_name.is_some_and(|k| k.eq_ignore_ascii_case(name)) {
                continue;
            }
            if name.ends_with(".part") {
                let _ = std::fs::remove_file(&path);
                continue;
            }
            if let Some(caps) = re.captures(name)
                && let Some(ver) = caps.get(1).map(|m| m.as_str())
                && compare_versions(ver, &self.current_version) <= 0
            {
                let _ = std::fs::remove_file(&path);
            }
        }
    }

    pub fn launch_installer(file_path: &Path) -> Result<(), String> {
        if !file_path.is_file() {
            return Err("未找到安装包文件".to_string());
        }
        let is_exe = file_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
        if !is_exe {
            return Err("仅允许启动 .exe 安装程序".to_string());
        }

        #[cfg(windows)]
        {
            use std::ffi::OsStr;
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::UI::Shell::ShellExecuteW;
            use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

            let verb: Vec<u16> = OsStr::new("open").encode_wide().chain(Some(0)).collect();
            let file: Vec<u16> = file_path.as_os_str().encode_wide().chain(Some(0)).collect();
            let dir: Vec<u16> = file_path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect();

            let res = unsafe {
                ShellExecuteW(
                    std::ptr::null_mut(),
                    verb.as_ptr(),
                    file.as_ptr(),
                    std::ptr::null(),
                    dir.as_ptr(),
                    SW_SHOWNORMAL,
                )
            } as isize;

            if res <= 32 {
                if res == 5 {
                    return Err("启动安装程序被拒绝或已取消管理员授权".to_string());
                }
                return Err(format!("启动安装程序失败（ShellExecute 返回 {res}）"));
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            Err("当前平台不支持自动运行 Windows 安装程序".to_string())
        }
    }

    pub fn reveal_in_explorer(file_path: &Path) -> Result<(), String> {
        #[cfg(windows)]
        {
            std::process::Command::new("explorer.exe")
                .arg(format!("/select,{}", file_path.display()))
                .spawn()
                .map_err(|e| format!("无法打开资源管理器：{e}"))?;
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = file_path;
            Ok(())
        }
    }
}

pub fn compute_file_sha256(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub fn normalize_version(raw: &str) -> String {
    raw.trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()
        .unwrap_or("")
        .to_string()
}

pub fn compare_versions(a: &str, b: &str) -> i32 {
    let pa: Vec<u64> = normalize_version(a)
        .split('.')
        .filter_map(|s| s.parse::<u64>().ok())
        .collect();
    let pb: Vec<u64> = normalize_version(b)
        .split('.')
        .filter_map(|s| s.parse::<u64>().ok())
        .collect();
    let max_len = pa.len().max(pb.len());
    for i in 0..max_len {
        let va = pa.get(i).copied().unwrap_or(0);
        let vb = pb.get(i).copied().unwrap_or(0);
        if va > vb {
            return 1;
        }
        if va < vb {
            return -1;
        }
    }
    0
}

pub fn is_allowed_update_url(raw: &str) -> bool {
    let Ok(url) = Url::parse(raw.trim()) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    match url.scheme() {
        "https" => !host.is_empty(),
        "http" => matches!(host, "127.0.0.1" | "localhost" | "::1" | "[::1]"),
        _ => false,
    }
}

pub fn is_safe_file_name(name: &str) -> bool {
    if name.is_empty() || name == "." || name == ".." {
        return false;
    }
    if name.contains(['/', '\\', ':']) || name.contains("..") {
        return false;
    }
    !name.chars().any(|c| (c as u32) < 32)
}

pub fn parse_sha256_sums(text: &str) -> HashMap<String, String> {
    static SUM_RE: OnceLock<Regex> = OnceLock::new();
    let re = SUM_RE
        .get_or_init(|| Regex::new(r"^\s*([0-9a-fA-F]{64})\s+\*?(.+?)\s*$").expect("sum regex"));
    let mut map = HashMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(caps) = re.captures(trimmed) {
            let hash = caps[1].to_ascii_lowercase();
            let raw_name = caps[2].trim().trim_start_matches("./");
            map.insert(raw_name.to_ascii_lowercase(), hash);
        }
    }
    map
}

pub fn parse_release_json(val: &Value, portable: bool) -> Option<UpdateInfo> {
    let tag_name = val
        .get("tag_name")
        .and_then(Value::as_str)?
        .trim()
        .to_string();
    let version = normalize_version(&tag_name);
    if version.is_empty() {
        return None;
    }
    let release_url = val
        .get("html_url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let published_at = val
        .get("published_at")
        .and_then(Value::as_str)
        .unwrap_or("")
        .get(..10)
        .unwrap_or("")
        .to_string();
    let raw_body = val.get("body").and_then(Value::as_str).unwrap_or("");
    let notes_markdown = format_release_notes_markdown(raw_body);

    let mut checksums_url: Option<String> = None;
    let mut best_exe: Option<(u8, UpdateAsset)> = None;
    let mut best_zip: Option<(u8, UpdateAsset)> = None;

    if let Some(assets) = val.get("assets").and_then(Value::as_array) {
        let expected_exe = format!("nyan-q-{version}-win64-setup.exe");
        let expected_zip = format!("nyan-q-{version}-win64.zip");

        for a in assets {
            let Some(name) = a.get("name").and_then(Value::as_str) else {
                continue;
            };
            let Some(dl_url) = a.get("browser_download_url").and_then(Value::as_str) else {
                continue;
            };
            if !is_safe_file_name(name) || !is_allowed_update_url(dl_url) {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            let size = a.get("size").and_then(Value::as_u64).unwrap_or(0);

            if lower == "sha256sums.txt" {
                checksums_url = Some(dl_url.to_string());
                continue;
            }

            let exe_score = if lower == expected_exe {
                3
            } else if lower.ends_with("-win64-setup.exe") {
                2
            } else if lower.ends_with("-setup.exe") {
                1
            } else {
                0
            };
            if exe_score > 0 && best_exe.as_ref().is_none_or(|(s, _)| exe_score > *s) {
                best_exe = Some((
                    exe_score,
                    UpdateAsset {
                        name: name.to_string(),
                        download_url: dl_url.to_string(),
                        size,
                        is_installer: true,
                    },
                ));
            }

            let zip_score = if lower == expected_zip {
                3
            } else if lower.ends_with("-win64.zip") {
                2
            } else {
                0
            };
            if zip_score > 0 && best_zip.as_ref().is_none_or(|(s, _)| zip_score > *s) {
                best_zip = Some((
                    zip_score,
                    UpdateAsset {
                        name: name.to_string(),
                        download_url: dl_url.to_string(),
                        size,
                        is_installer: false,
                    },
                ));
            }
        }
    }

    let asset = if portable {
        best_zip.or(best_exe).map(|(_, a)| a)
    } else {
        best_exe.or(best_zip).map(|(_, a)| a)
    };

    Some(UpdateInfo {
        version,
        tag_name,
        release_url,
        published_at,
        notes_markdown,
        asset,
        checksums_url,
    })
}

pub fn format_release_notes_markdown(raw: &str) -> String {
    static GH_URL_RE: OnceLock<Regex> = OnceLock::new();
    let re = GH_URL_RE.get_or_init(|| {
        Regex::new(
            r"https://github\.com/[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+/(compare|commits|releases/tag|pull|issues|commit)/([^\s)\]>]+)",
        )
        .expect("gh url regex")
    });

    let mut out = Vec::new();
    let mut in_fence = false;
    for line in raw.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            out.push(line.to_string());
            continue;
        }
        if in_fence {
            out.push(line.to_string());
            continue;
        }
        // Only prettify bare URLs not already inside Markdown links or inline code
        if line.contains("](") || line.contains('`') || line.contains("href=") {
            out.push(line.to_string());
            continue;
        }
        let replaced = re.replace_all(line, |caps: &regex::Captures| {
            let full = &caps[0];
            let kind = &caps[1];
            let tail = &caps[2];
            let label = match kind {
                "pull" | "issues" => format!("#{tail}"),
                "commit" => tail.chars().take(7).collect(),
                "compare" | "releases/tag" | "commits" => tail.to_string(),
                _ => tail.to_string(),
            };
            format!("[{label}]({full})")
        });
        out.push(replaced.into_owned());
    }
    out.join("\n")
}
