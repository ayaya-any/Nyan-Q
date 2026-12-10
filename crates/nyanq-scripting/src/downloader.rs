use crate::types::MAX_SCRIPT_SIZE;
use futures_util::StreamExt;
use reqwest::header::{
    ACCEPT, ACCEPT_ENCODING, CACHE_CONTROL, ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED,
};
use std::time::Duration;
use url::Url;

#[derive(Debug, Clone)]
pub struct ScriptDownloadOutcome {
    pub not_modified: bool,
    pub content: String,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

pub fn is_allowed_script_url(raw: &str) -> bool {
    let Ok(url) = Url::parse(raw.trim()) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    match url.scheme() {
        "https" => !host.is_empty(),
        "http" => matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]"),
        _ => false,
    }
}

pub async fn download_script(
    raw_url: &str,
    etag: Option<&str>,
    last_modified: Option<&str>,
    proxy_port: Option<u16>,
    timeout_ms: u64,
) -> Result<ScriptDownloadOutcome, String> {
    if !is_allowed_script_url(raw_url) {
        return Err("仅允许从 HTTPS 或本机回环地址导入远程脚本".to_string());
    }
    let timeout = Duration::from_millis(timeout_ms.clamp(1000, 120_000));
    let mut builder = reqwest::Client::builder()
        .timeout(timeout)
        .user_agent(format!("Nyan-Q/{}", nyanq_core::VERSION))
        .redirect(reqwest::redirect::Policy::limited(5));
    if let Some(port) = proxy_port.filter(|&p| p > 0)
        && let Ok(proxy) = reqwest::Proxy::all(format!("http://127.0.0.1:{port}"))
    {
        builder = builder.proxy(proxy);
    }
    let client = builder
        .build()
        .map_err(|e| format!("初始化脚本下载客户端失败：{e}"))?;

    let mut req = client
        .get(raw_url.trim())
        .header(
            ACCEPT,
            "application/javascript, text/javascript, text/plain, */*",
        )
        .header(ACCEPT_ENCODING, "identity")
        .header(CACHE_CONTROL, "no-cache");
    if let Some(e) = etag.filter(|s| !s.trim().is_empty()) {
        req = req.header(IF_NONE_MATCH, e.trim());
    }
    if let Some(lm) = last_modified.filter(|s| !s.trim().is_empty()) {
        req = req.header(IF_MODIFIED_SINCE, lm.trim());
    }

    let resp = req
        .send()
        .await
        .map_err(|e| format!("下载远程脚本失败：{e}"))?;

    // Check against HTTPS -> HTTP downgrade after redirects
    if !is_allowed_script_url(resp.url().as_str()) {
        return Err("远程脚本重定向到了不安全的非 HTTPS 地址，已拒绝".to_string());
    }

    let status = resp.status().as_u16();
    let new_etag = resp
        .headers()
        .get(ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string());
    let new_lm = resp
        .headers()
        .get(LAST_MODIFIED)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string());

    if status == 304 {
        return Ok(ScriptDownloadOutcome {
            not_modified: true,
            content: String::new(),
            etag: new_etag,
            last_modified: new_lm,
        });
    }

    if !(200..300).contains(&status) {
        return Err(format!("脚本服务器返回 HTTP {status}"));
    }

    let mut buf = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("读取远程脚本失败：{e}"))?;
        if buf.len() + chunk.len() > MAX_SCRIPT_SIZE {
            return Err("远程脚本超过 512 KiB 限制".to_string());
        }
        buf.extend_from_slice(&chunk);
    }

    let content =
        String::from_utf8(buf).map_err(|_| "远程脚本不是有效的 UTF-8 文本".to_string())?;
    if content.trim().is_empty() {
        return Err("远程脚本内容为空".to_string());
    }

    Ok(ScriptDownloadOutcome {
        not_modified: false,
        content,
        etag: new_etag,
        last_modified: new_lm,
    })
}
