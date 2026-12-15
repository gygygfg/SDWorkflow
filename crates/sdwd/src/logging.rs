//! 轻量结构化日志：JSON Lines + 大小轮转。
//!
//! 不引入 tracing/log 依赖；只记录对本机排障有用的事件。日志文件默认
//! `$SDW_HOME/logs/sdwd.log`，单个 5 MB，保留 3 个历史文件。
//!
//! 环境变量：
//! - `SDW_LOG_LEVEL`：`off|error|warn|info|debug`，默认 `info`
//! - `SDW_LOG_REQUESTS=1`：记录所有 HTTP 请求（默认只记 5xx 和 >=1s 的慢请求）

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

pub const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
pub const MAX_LOG_FILES: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Off = 0,
    Error = 1,
    Warn = 2,
    Info = 3,
    Debug = 4,
}

struct Logger {
    path: PathBuf,
    file: Mutex<Option<File>>,
    level: Level,
    requests: bool,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

pub fn init(home: &Path) {
    let dir = home.join("logs");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("sdwd.log");
    let level = parse_level(std::env::var("SDW_LOG_LEVEL").ok().as_deref());
    if level == Level::Off {
        let _ = LOGGER.set(Logger {
            path,
            file: Mutex::new(None),
            level,
            requests: false,
        });
        return;
    }
    let requests = std::env::var("SDW_LOG_REQUESTS").as_deref() == Ok("1");
    let Ok(file) = OpenOptions::new().create(true).append(true).open(&path) else {
        return;
    };
    let _ = LOGGER.set(Logger {
        path,
        file: Mutex::new(Some(file)),
        level,
        requests,
    });
}

pub fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = info.to_string();
        log(
            Level::Error,
            "panic",
            json!({ "message": message.lines().next().unwrap_or_default() }),
        );
        default(info);
    }));
}

pub fn log(level: Level, event: &str, fields: Value) {
    let Some(logger) = LOGGER.get() else {
        return;
    };
    if level == Level::Off || level > logger.level {
        return;
    }
    let line = format_line(level, event, fields);
    let Ok(mut slot) = logger.file.lock() else {
        return;
    };
    let Some(file) = slot.as_mut() else {
        return;
    };
    let _ = writeln!(file, "{line}");
    let _ = file.flush();
    if file
        .metadata()
        .map(|meta| meta.len() >= MAX_LOG_BYTES)
        .unwrap_or(false)
    {
        let _ = file.flush();
        // Windows 上不能 rename 自己还开着的文件，先释放句柄。
        *slot = None;
        rotate(&logger.path);
        *slot = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&logger.path)
            .ok();
    }
}

pub fn requests_enabled() -> bool {
    LOGGER.get().map(|logger| logger.requests).unwrap_or(false)
}

pub fn path() -> Option<PathBuf> {
    LOGGER.get().map(|logger| logger.path.clone())
}

pub fn log_path_hint(home: &Path) -> PathBuf {
    path().unwrap_or_else(|| home.join("logs").join("sdwd.log"))
}

pub fn parse_level(raw: Option<&str>) -> Level {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("off") | Some("none") => Level::Off,
        Some("error") => Level::Error,
        Some("warn") | Some("warning") => Level::Warn,
        Some("debug") | Some("trace") => Level::Debug,
        _ => Level::Info,
    }
}

fn format_line(level: Level, event: &str, fields: Value) -> String {
    let level = match level {
        Level::Off => "off",
        Level::Error => "error",
        Level::Warn => "warn",
        Level::Info => "info",
        Level::Debug => "debug",
    };
    json!({
        "ts": now_ms(),
        "level": level,
        "event": event,
        "fields": fields,
    })
    .to_string()
}

fn rotate(path: &Path) {
    for index in (1..MAX_LOG_FILES).rev() {
        let _ = std::fs::rename(rotated_path(path, index), rotated_path(path, index + 1));
    }
    let _ = std::fs::rename(path, rotated_path(path, 1));
}

fn rotated_path(path: &Path, index: usize) -> PathBuf {
    let name = path
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| "sdwd.log".into());
    path.with_file_name(format!("{name}.{index}"))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_are_filtered_by_threshold() {
        assert_eq!(parse_level(None), Level::Info);
        assert_eq!(parse_level(Some("debug")), Level::Debug);
        assert_eq!(parse_level(Some("WARN")), Level::Warn);
        assert_eq!(parse_level(Some("off")), Level::Off);
        assert!(Level::Error <= Level::Error);
        assert!(Level::Error < Level::Info);
        assert!(Level::Info < Level::Debug);
    }

    #[test]
    fn json_line_has_stable_fields() {
        let line = format_line(Level::Warn, "http_request", json!({ "status": 500 }));
        let value: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["level"], "warn");
        assert_eq!(value["event"], "http_request");
        assert_eq!(value["fields"]["status"], 500);
        assert!(value["ts"].as_i64().unwrap() > 0);
    }

    #[test]
    fn rotation_paths_are_siblings() {
        let path = Path::new("/tmp/a/sdwd.log");
        assert_eq!(rotated_path(path, 1), Path::new("/tmp/a/sdwd.log.1"));
        assert_eq!(rotated_path(path, 3), Path::new("/tmp/a/sdwd.log.3"));
    }
}
