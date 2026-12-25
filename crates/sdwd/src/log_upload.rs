//! 客户端日志上传：把本机 `sdwd.log` 和诊断快照发到分发机的日志收集服务。
//!
//! 读取顺序：环境变量（含 cwd / exe 同目录 `.env`）→ 安装包只读
//! `config/log_upload.json` → `SDW_HOME/log_upload.json`（可在「配置 → 诊断」修改）。
//! 没有 token 时视为未配置；显式把 `SDW_LOG_UPLOAD_URL` 设为空也关闭。
//!
//! 上传内容只用于排障：日志尾部（最多约 1.5 MB）+ 诊断快照 + 备注。
//! 服务端（本机 `/srv/sdw-logs`）按次保存，客户端拿不到服务器路径。

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use sdw_contract::dto::{
    LogUploadResponse, LogUploadSettingsResponse, UpdateLogUploadSettingsRequest,
};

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

    fn normalized(mut self) -> Self {
        self.url = self.url.trim().trim_end_matches('/').to_string();
        self.token = self.token.trim().to_string();
        self
    }
}

#[derive(Debug, Clone, Default)]
struct ResolvedConfig {
    url: String,
    token: Option<String>,
    source: &'static str,
    editable: bool,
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

fn read_json(path: &Path) -> Option<LogUploadConfig> {
    let text = std::fs::read_to_string(path).ok()?;
    let config = serde_json::from_str::<LogUploadConfig>(&text)
        .ok()?
        .normalized();
    if config.url.is_empty() && config.token.is_empty() {
        None
    } else {
        Some(config)
    }
}

fn package_config_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join("config").join("log_upload.json"))
}

fn home_config_path(home: &Path) -> PathBuf {
    home.join("log_upload.json")
}

fn resolve(home: &Path) -> ResolvedConfig {
    let package = package_config_path().and_then(|path| read_json(&path));
    let home_file = read_json(&home_config_path(home));
    let url_env = std::env::var("SDW_LOG_UPLOAD_URL").ok();
    let token_env = std::env::var("SDW_LOG_UPLOAD_TOKEN").ok();
    resolve_from_parts(url_env, token_env, package, home_file)
}

fn resolve_from_parts(
    url_env: Option<String>,
    token_env: Option<String>,
    package: Option<LogUploadConfig>,
    home_file: Option<LogUploadConfig>,
) -> ResolvedConfig {
    // 显式把环境变量地址设为空 = 由安装包/运维关闭日志上传。
    if url_env
        .as_deref()
        .is_some_and(|value| value.trim().is_empty())
    {
        return ResolvedConfig {
            source: "env",
            editable: false,
            ..ResolvedConfig::default()
        };
    }

    let env_url = url_env
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let env_token = token_env
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);

    // 环境变量只有同时给出地址与 Token 才是完整、只读的运维配置。
    // 只给了其中一个（例如旧安装包 .env 只写入了 URL）不能把界面锁死，
    // 否则用户连补 Token 的入口都没有。
    if let (Some(url), Some(token)) = (&env_url, &env_token) {
        return ResolvedConfig {
            url: url.trim_end_matches('/').to_string(),
            token: Some(token.clone()),
            source: "env",
            editable: false,
        };
    }

    // 安装包里的完整配置仍然只读；不完整的 .env 不应覆盖它。
    if let Some(config) = package.as_ref().filter(|config| config.usable()) {
        return ResolvedConfig {
            url: config.url.clone(),
            token: Some(config.token.clone()),
            source: "package",
            editable: false,
        };
    }

    // 半配置 / 本机配置都保持可编辑，并把已有字段合并出来供界面补全。
    let url = home_file
        .as_ref()
        .map(|config| config.url.trim().to_string())
        .filter(|value| !value.is_empty())
        .or_else(|| env_url.clone())
        .or_else(|| {
            package
                .as_ref()
                .map(|config| config.url.trim().to_string())
                .filter(|value| !value.is_empty())
        })
        .unwrap_or_default();
    let token = home_file
        .as_ref()
        .map(|config| config.token.trim().to_string())
        .filter(|value| !value.is_empty())
        .or(env_token)
        .or_else(|| {
            package
                .as_ref()
                .map(|config| config.token.trim().to_string())
                .filter(|value| !value.is_empty())
        });
    ResolvedConfig {
        url: url.trim_end_matches('/').to_string(),
        token,
        source: if home_file.is_some() { "file" } else { "none" },
        editable: true,
    }
}

/// 当前配置；`None` 表示未配置日志上传。
pub fn config(home: &Path) -> Option<LogUploadConfig> {
    let resolved = resolve(home);
    let token = resolved.token?;
    let config = LogUploadConfig {
        url: resolved.url,
        token,
    }
    .normalized();
    config.usable().then_some(config)
}

pub fn configured(home: &Path) -> bool {
    config(home).is_some()
}

pub fn settings(home: &Path) -> LogUploadSettingsResponse {
    settings_from_resolved(resolve(home))
}

fn settings_from_resolved(resolved: ResolvedConfig) -> LogUploadSettingsResponse {
    let token = resolved.token.unwrap_or_default();
    LogUploadSettingsResponse {
        configured: !resolved.url.is_empty() && !token.is_empty(),
        url: resolved.url,
        token_set: !token.is_empty(),
        token_hint: if token.is_empty() {
            String::new()
        } else {
            mask_token(&token)
        },
        source: resolved.source.to_string(),
        editable: resolved.editable,
    }
}

fn mask_token(token: &str) -> String {
    let chars: Vec<char> = token.chars().collect();
    if chars.len() <= 8 {
        "••••".into()
    } else {
        format!("{}…", chars[..4].iter().collect::<String>())
    }
}

fn validate_upload_url(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("请填写日志上传地址".into());
    }
    let parsed = reqwest::Url::parse(raw).map_err(|_| "日志上传地址不是合法 URL".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err("日志上传地址只支持 http:// 或 https://".into());
    }
    Ok(raw.trim_end_matches('/').to_string())
}

pub fn update_settings(
    home: &Path,
    input: &UpdateLogUploadSettingsRequest,
) -> Result<LogUploadSettingsResponse, String> {
    let current = resolve(home);
    if !current.editable {
        return Err(match current.source {
            "env" => "日志上传由环境变量或安装包 .env 配置，当前为只读；请修改环境变量或重新打包",
            "package" => "日志上传由安装包 config/log_upload.json 配置，当前为只读",
            _ => "当前日志上传配置不可修改",
        }
        .into());
    }
    let url = validate_upload_url(&input.url)?;
    let token = if input.token.trim().is_empty() {
        current.token.unwrap_or_default()
    } else {
        input.token.trim().to_string()
    };
    if token.is_empty() {
        return Err("请填写日志上传 Token".into());
    }
    write_config(home, &LogUploadConfig { url, token })?;
    Ok(settings(home))
}

pub fn clear_settings(home: &Path) -> Result<LogUploadSettingsResponse, String> {
    let current = resolve(home);
    if !current.editable {
        return Err("日志上传由环境变量或安装包配置，不能在界面清除".into());
    }
    match std::fs::remove_file(home_config_path(home)) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("删除日志上传配置失败：{error}")),
    }
    Ok(settings(home))
}

fn write_config(home: &Path, config: &LogUploadConfig) -> Result<(), String> {
    std::fs::create_dir_all(home).map_err(|error| format!("创建数据目录失败：{error}"))?;
    let target = home_config_path(home);
    let temp = home.join(format!("log_upload.json.tmp-{}", uuid::Uuid::new_v4()));
    let bytes = serde_json::to_vec_pretty(config)
        .map_err(|error| format!("序列化日志上传配置失败：{error}"))?;
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| -> std::io::Result<()> {
        let mut file = options.open(&temp)?;
        use std::io::Write;
        file.write_all(&bytes)?;
        file.flush()?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("写入日志上传配置失败：{error}"));
    }
    #[cfg(windows)]
    if target.exists() {
        if let Err(error) = std::fs::remove_file(&target) {
            let _ = std::fs::remove_file(&temp);
            return Err(format!("替换日志上传配置失败：{error}"));
        }
    }
    if let Err(error) = std::fs::rename(&temp, &target) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("保存日志上传配置失败：{error}"));
    }
    Ok(())
}

/// 收集本机日志尾部与诊断快照并上传。`note` 会显示在本机日志索引里。
pub async fn upload(
    home: &Path,
    started_at_ms: i64,
    note: &str,
    diagnostics: Option<Value>,
) -> Result<LogUploadResponse, String> {
    let cfg = config(home).ok_or_else(|| {
        "日志上传未配置：请在「配置 → 诊断」填写地址和 Token（或由安装包 .env 内置）".to_string()
    })?;
    let (log, files, bytes) = collect_logs_since(home, started_at_ms)?;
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

fn collect_logs_since(
    home: &Path,
    started_at_ms: i64,
) -> Result<(String, Vec<String>, u64), String> {
    let path = crate::logging::log_path_hint(home);
    let mut targets = Vec::new();
    for index in (1..=3).rev() {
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
        let tail = filter_since(&tail, started_at_ms);
        if tail.is_empty() {
            continue;
        }
        let took = tail.len() as u64;
        remaining = remaining.saturating_sub(took);
        let name = path
            .file_name()
            .map(|value| value.to_string_lossy().to_string())
            .unwrap_or_else(|| "sdwd.log".into());
        out.push_str(&format!("===== {name} =====\n"));
        out.push_str(&tail);
        files.push(name);
    }
    if out.is_empty() {
        out.push_str("(本次启动以来没有日志内容)\n");
    }
    let bytes = out.len() as u64;
    Ok((out, files, bytes))
}

fn filter_since(text: &str, started_at_ms: i64) -> String {
    let mut out = String::new();
    let mut keep_block = false;
    for line in text.lines() {
        match serde_json::from_str::<Value>(line) {
            Ok(value) => {
                keep_block = value
                    .get("ts")
                    .and_then(Value::as_i64)
                    .is_some_and(|ts| ts >= started_at_ms);
                if keep_block {
                    out.push_str(line);
                    out.push('\n');
                }
            }
            Err(_) if keep_block => {
                out.push_str(line);
                out.push('\n');
            }
            Err(_) => {}
        }
    }
    out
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
        let cfg =
            resolve_settings(Some("https://example.com/logs/upload"), Some("t"), None).unwrap();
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
        std::fs::write(
            dir.join("logs").join("sdwd.log"),
            "{\"ts\":300,\"event\":\"newest\"}\n{\"ts\":100,\"event\":\"previous\"}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("logs").join("sdwd.log.1"),
            "{\"ts\":250,\"event\":\"rotated-current\"}\n{\"ts\":50,\"event\":\"rotated-old\"}\n",
        )
        .unwrap();
        let (log, files, bytes) = collect_logs_since(&dir, 200).unwrap();
        assert!(log.contains("newest"));
        assert!(log.contains("rotated-current"));
        assert!(!log.contains("previous"));
        assert!(!log.contains("rotated-old"));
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

    #[test]
    fn env_and_package_sources_are_read_only() {
        let file = LogUploadConfig {
            url: "https://example.com/logs".into(),
            token: "home-token".into(),
        };
        let env = resolve_from_parts(
            Some("https://env.example.com/logs/".into()),
            Some("env-token".into()),
            None,
            Some(file.clone()),
        );
        assert_eq!(env.source, "env");
        assert!(!env.editable);
        assert_eq!(env.url, "https://env.example.com/logs");
        assert_eq!(env.token.as_deref(), Some("env-token"));

        let disabled = resolve_from_parts(Some(String::new()), None, Some(file.clone()), None);
        assert_eq!(disabled.source, "env");
        assert!(!disabled.editable);
        assert!(disabled.url.is_empty());

        let package = resolve_from_parts(None, None, Some(file.clone()), Some(file));
        assert_eq!(package.source, "package");
        assert!(!package.editable);
        assert_eq!(package.url, "https://example.com/logs");
    }

    #[test]
    fn partial_env_keeps_settings_editable() {
        // 旧安装包 .env 只有 URL 时，界面仍需可以补 Token。
        let partial = resolve_from_parts(
            Some("https://env.example.com/logs/".into()),
            None,
            None,
            None,
        );
        assert_eq!(partial.source, "none");
        assert!(partial.editable);
        assert_eq!(partial.url, "https://env.example.com/logs");
        assert!(partial.token.is_none());
        assert!(!settings_from_resolved(partial).configured);

        // 本机已有 Token 时，半配置的 URL 也能与它拼成可用配置。
        let home = LogUploadConfig {
            url: String::new(),
            token: "home-token".into(),
        };
        let merged = resolve_from_parts(
            Some("https://env.example.com/logs".into()),
            None,
            None,
            Some(home),
        );
        assert_eq!(merged.source, "file");
        assert!(merged.editable);
        assert_eq!(merged.url, "https://env.example.com/logs");
        assert_eq!(merged.token.as_deref(), Some("home-token"));

        // 只有 Token、没有 URL 同样不能锁死。
        let token_only = resolve_from_parts(None, Some("env-token".into()), None, None);
        assert!(token_only.editable);
        assert_eq!(token_only.source, "none");
        assert_eq!(token_only.token.as_deref(), Some("env-token"));

        // 安装包只有 URL 时也保持可编辑，并预填地址。
        let package_partial = resolve_from_parts(
            None,
            None,
            Some(LogUploadConfig {
                url: "https://pkg.example.com/logs".into(),
                token: String::new(),
            }),
            None,
        );
        assert!(package_partial.editable);
        assert_eq!(package_partial.source, "none");
        assert_eq!(package_partial.url, "https://pkg.example.com/logs");
        assert!(package_partial.token.is_none());
    }

    #[test]
    fn token_is_masked_and_upload_url_is_validated() {
        assert_eq!(mask_token("sdw_secret_123456"), "sdw_…");
        assert_eq!(mask_token("short"), "••••");
        assert_eq!(
            validate_upload_url(" https://example.com/hook/ ").unwrap(),
            "https://example.com/hook"
        );
        assert!(validate_upload_url("ftp://example.com/hook").is_err());
        assert!(validate_upload_url("not a url").is_err());
    }

    #[test]
    fn writes_home_config_without_exposing_token() {
        let dir = std::env::temp_dir().join(format!(
            "sdw-log-upload-config-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        write_config(
            &dir,
            &LogUploadConfig {
                url: "https://example.com/logs".into(),
                token: "sdw_secret_123456".into(),
            },
        )
        .unwrap();
        let stored = read_json(&dir.join("log_upload.json")).unwrap();
        assert_eq!(stored.url, "https://example.com/logs");
        assert_eq!(stored.token, "sdw_secret_123456");
        let settings = settings(&dir);
        if settings.source == "file" {
            assert_eq!(settings.token_hint, "sdw_…");
            assert!(!format!("{settings:?}").contains("sdw_secret_123456"));
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
