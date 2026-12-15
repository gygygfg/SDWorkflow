//! 客户端日志上传：把本机 `sdwd.log` 和诊断快照发到分发机的日志收集服务。
//!
//! 读取顺序：环境变量（含 cwd / exe 同目录 `.env`）→ 兼容旧版 `config/log_upload.json` → `SDW_HOME/log_upload.json`。
//! 没有 token 时视为未配置；显式把 `SDW_LOG_UPLOAD_URL` 设为空也关闭。
//!
//! 上传内容只用于排障：日志尾部（最多约 1.5 MB）+ 诊断快照 + 备注。
//! 服务端（本机 `/srv/sdw-logs`）按次保存，客户端拿不到服务器路径。

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use sdw_contract::dto::LogUploadResponse;

const MAX_LOG_BYTES: u64 = 1_500_000;
const MAX_NOTE_CHARS: usize = 2000;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LogUploadConfig {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub token: String,
}

impl LogUploadConfig {
    fn usable(&self) -> bool {
        !self.url.trim().is_empty() && !self.token.trim().is_empty()
    }
}

/// 纯函数解析，便于测试：环境变量优先，其次安装包/本机配置文件。
pub fn resolve_settings(
    url_env: Option<&str>,
    token_env: Option<&str>,
    file: Option<&LogUploadConfig>,
) -> Option<LogUploadConfig> {
    let mut url = url_env
        .map(str::trim)
        .map(str::to_string)
        .or_else(|| {
            file.map(|value| value.url.trim().to_string())
                .filter(|value| !value.is_empty())
        })
        .unwrap_or_default();
    if url.is_empty() {
        return None;
    }
    let token = token_env
        .map(str::trim)
        .map(str::to_string)
        .or_else(|| {
            file.map(|value| value.token.trim().to_string())
                .filter(|value| !value.is_empty())
        })
        .unwrap_or_default();
    if token.is_empty() {
        return None;
    }
    url = url.trim_end_matches('/').to_string();
    Some(LogUploadConfig { url, token })
}

/// 当前配置；`None` 表示未配置日志上传。
pub fn config(home: &Path) -> Option<LogUploadConfig> {
    let url_env = std::env::var("SDW_LOG_UPLOAD_URL").ok();
    let token_env = std::env::var("SDW_LOG_UPLOAD_TOKEN").ok();
    let file = read_config(home);
    resolve_settings(url_env.as_deref(), token_env.as_deref(), file.as_ref())
}

pub fn configured(home: &Path) -> bool {
    config(home).is_some()
}

fn read_config(home: &Path) -> Option<LogUploadConfig> {
    let mut paths = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            paths.push(dir.join("config").join("log_upload.json"));
        }
    }
    paths.push(home.join("log_upload.json"));
    for path in paths {
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(config) = serde_json::from_str::<LogUploadConfig>(&text) {
                if config.usable() {
                    return Some(config);
                }
            }
        }
    }
    None
}

/// 收集本机日志尾部与诊断快照并上传。`note` 会显示在本机日志索引里。
pub async fn upload(
    home: &Path,
    note: &str,
    diagnostics: Option<Value>,
) -> Result<LogUploadResponse, String> {
    let cfg = config(home).ok_or_else(|| {
        "日志上传未配置：请在 .env 设置 SDW_LOG_UPLOAD_URL / SDW_LOG_UPLOAD_TOKEN"
            .to_string()
    })?;
    let (log, files, bytes) = collect_logs(home)?;
    let note: String = note.chars().take(MAX_NOTE_CHARS).collect();
    let host = hostname();
    let payload = json!({
        "version": crate::bootstrap::VERSION,
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "host": host,
        "note": note,
        "uploaded_at_ms": sdw_domain::time::now_ms(),
        "log": log,
        "log_files": files,
        "diagnostics": diagnostics,
    });
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .user_agent(concat!("SDWorkflow/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|error| format!("初始化 HTTP 客户端失败：{error}"))?;
    let response = client
        .post(&cfg.url)
        .bearer_auth(&cfg.token)
        .json(&payload)
        .send()
        .await
        .map_err(|error| format!("请求失败：{}", error_chain(&error)))?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|error| format!("读取响应失败：{error}"))?;
    if !status.is_success() {
        return Err(format!("日志服务返回 HTTP {status}：{}", compact(&text)));
    }
    let reply: ServerReply =
        serde_json::from_str(&text).map_err(|error| format!("日志服务响应不合法：{error}"))?;
    if !reply.ok {
        return Err("日志服务拒绝了本次上传".into());
    }
    Ok(LogUploadResponse {
        ok: true,
        id: reply.id,
        bytes,
    })
}

#[derive(Debug, Deserialize)]
struct ServerReply {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    id: String,
}

fn collect_logs(home: &Path) -> Result<(String, Vec<String>, u64), String> {
    let path = crate::logging::log_path_hint(home);
    let mut targets = Vec::new();
    for index in (1..=2).rev() {
        targets.push(rotated(&path, index));
    }
    targets.push(path);
    let mut out = String::new();
    let mut files = Vec::new();
    let mut remaining = MAX_LOG_BYTES;
    for path in targets {
        if remaining == 0 {
            break;
        }
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.len() == 0 {
            continue;
        }
        let tail = read_tail(&path, remaining)?;
        let took = tail.len() as u64;
        remaining = remaining.saturating_sub(took);
        let name = path
            .file_name()
            .map(|value| value.to_string_lossy().to_string())
            .unwrap_or_else(|| "sdwd.log".into());
        out.push_str(&format!("===== {name} =====\n"));
        out.push_str(&tail);
        if !tail.ends_with('\n') {
            out.push('\n');
        }
        files.push(name);
    }
    if out.is_empty() {
        out.push_str("(没有日志内容)\n");
    }
    let bytes = out.len() as u64;
    Ok((out, files, bytes))
}

fn read_tail(path: &Path, limit: u64) -> Result<String, String> {
    let mut file = File::open(path).map_err(|error| format!("读取日志失败：{error}"))?;
    let meta = file
        .metadata()
        .map_err(|error| format!("读取日志信息失败：{error}"))?;
    let start = meta.len().saturating_sub(limit);
    file.seek(SeekFrom::Start(start))
        .map_err(|error| format!("定位日志失败：{error}"))?;
    let mut buf = Vec::new();
    file.take(limit)
        .read_to_end(&mut buf)
        .map_err(|error| format!("读取日志失败：{error}"))?;
    Ok(String::from_utf8_lossy(&buf).to_string())
}

fn rotated(path: &Path, index: usize) -> PathBuf {
    path.with_file_name(format!(
        "{}.{index}",
        path.file_name()
            .map(|value| value.to_string_lossy())
            .unwrap_or_default()
    ))
}

fn hostname() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "unknown".into())
}

fn compact(text: &str) -> String {
    let text = text.trim();
    if text.len() > 300 {
        format!("{}…", &text[..300])
    } else {
        text.to_string()
    }
}

fn error_chain(error: &dyn std::error::Error) -> String {
    let mut out = error.to_string();
    let mut current = error.source();
    while let Some(source) = current {
        out.push_str(": ");
        out.push_str(&source.to_string());
        current = source.source();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_token_is_required_and_empty_url_disables() {
        assert!(resolve_settings(None, None, None).is_none());
        assert!(resolve_settings(None, Some("t"), None).is_none());
        assert!(resolve_settings(Some(""), Some("t"), None).is_none());
        let cfg = resolve_settings(Some("https://example.com/logs/upload"), Some("t"), None).unwrap();
        assert_eq!(cfg.url, "https://example.com/logs/upload");
        let file = LogUploadConfig {
            url: "https://example.com/logs".into(),
            token: "file-token".into(),
        };
        let cfg = resolve_settings(None, Some("env-token"), Some(&file)).unwrap();
        assert_eq!(cfg.url, "https://example.com/logs");
        assert_eq!(cfg.token, "env-token");
        assert_eq!(
            resolve_settings(Some("https://mirror/logs/"), Some(" t "), None)
                .unwrap()
                .url,
            "https://mirror/logs"
        );
    }

    #[test]
    fn collects_log_tail_and_rotated_siblings() {
        let dir = std::env::temp_dir().join(format!(
            "sdw-log-upload-{}-{}",
            std::process::id(),
            sdw_domain::time::now_ms()
        ));
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        std::fs::write(dir.join("logs").join("sdwd.log"), "newest\n").unwrap();
        std::fs::write(dir.join("logs").join("sdwd.log.1"), "older\n").unwrap();
        let (log, files, bytes) = collect_logs(&dir).unwrap();
        assert!(log.contains("newest"));
        assert!(log.contains("older"));
        assert!(files.contains(&"sdwd.log".to_string()));
        assert!(bytes > 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rotated_name_is_a_sibling() {
        assert_eq!(
            rotated(Path::new("/tmp/a/sdwd.log"), 1),
            PathBuf::from("/tmp/a/sdwd.log.1")
        );
    }
}
