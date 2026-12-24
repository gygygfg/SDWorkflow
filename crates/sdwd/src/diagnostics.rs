//! 本机诊断快照：只读数据库计数 + 路径/日志/配置状态。

use std::path::{Path, PathBuf};

use sdw_contract::dto::{
    DiagnosticsCheck, DiagnosticsCounts, DiagnosticsLogCounts, DiagnosticsLogEntry,
    DiagnosticsLogsResponse, DiagnosticsResponse,
};
use sdw_store::StoreError;
use serde_json::{json, Map, Value};

use crate::state::AppState;

pub fn snapshot(state: &AppState) -> DiagnosticsResponse {
    let home = &state.home;
    let db_path = home.join("sdw.db");
    let db_size = file_size(&db_path)
        + file_size(&home.join("sdw.db-wal"))
        + file_size(&home.join("sdw.db-shm"));
    let log_path = crate::logging::log_path_hint(home);
    let log_size = file_size(&log_path);

    let (counts, database_error) = match counts(state) {
        Ok(counts) => (counts, None),
        Err(error) => (DiagnosticsCounts::default(), Some(error.to_string())),
    };

    let mut checks = Vec::new();
    checks.push(DiagnosticsCheck {
        name: "database".into(),
        ok: database_error.is_none(),
        detail: match &database_error {
            Some(error) => error.clone(),
            None => format!("schema v{}", state.schema_version),
        },
    });

    let probe = home.join(".diagnostics-write-probe");
    let writable = std::fs::write(&probe, b"ok").is_ok() && std::fs::remove_file(&probe).is_ok();
    checks.push(DiagnosticsCheck {
        name: "data_dir".into(),
        ok: writable,
        detail: home.display().to_string(),
    });

    let ui_dir = std::env::var("SDW_UI_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::PathBuf::from("ui/dist"));
    let ui_ok = ui_dir.join("index.html").is_file();
    checks.push(DiagnosticsCheck {
        name: "ui".into(),
        ok: ui_ok,
        detail: ui_dir.display().to_string(),
    });

    checks.push(DiagnosticsCheck {
        name: "log".into(),
        ok: log_path.parent().map(Path::is_dir).unwrap_or(false),
        detail: log_path.display().to_string(),
    });

    let log_upload = crate::log_upload::configured(home);
    checks.push(DiagnosticsCheck {
        name: "log_upload".into(),
        ok: log_upload,
        detail: if log_upload {
            "已配置日志上传".into()
        } else {
            "未配置日志上传（可在「配置 → 诊断」设置，或由安装包 .env 提供）".into()
        },
    });

    let update = state.update.status();
    checks.push(DiagnosticsCheck {
        name: "update".into(),
        ok: update.error.is_none(),
        detail: if update.configured {
            update
                .error
                .clone()
                .unwrap_or_else(|| "已配置更新源".into())
        } else {
            "未配置更新源".into()
        },
    });

    DiagnosticsResponse {
        version: state.version.to_string(),
        schema_version: state.schema_version,
        uptime_ms: state.uptime_ms(),
        started_at_ms: state.started_at_ms,
        platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        home: home.display().to_string(),
        db_path: db_path.display().to_string(),
        db_size_bytes: db_size,
        log_path: log_path.display().to_string(),
        log_size_bytes: log_size,
        token_configured: state.token.is_some(),
        tls_enabled: std::env::var("SDW_TLS_CERT").is_ok() && std::env::var("SDW_TLS_KEY").is_ok(),
        update_configured: update.configured,
        log_upload_configured: log_upload,
        counts,
        checks,
    }
}

fn counts(state: &AppState) -> Result<DiagnosticsCounts, StoreError> {
    state.db.with_conn(|conn| {
        let mut out = DiagnosticsCounts {
            projects: conn.query_row("SELECT COUNT(*) FROM project", [], |row| row.get(0))?,
            assets: conn.query_row("SELECT COUNT(*) FROM asset", [], |row| row.get(0))?,
            active_labels: conn.query_row(
                "SELECT COUNT(*) FROM asset_label WHERE removed_at IS NULL",
                [],
                |row| row.get(0),
            )?,
            events: conn.query_row("SELECT COUNT(*) FROM event_log", [], |row| row.get(0))?,
            ..Default::default()
        };

        let mut statement = conn.prepare("SELECT state, COUNT(*) FROM job GROUP BY state")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        for row in rows {
            let (state, count) = row?;
            match state.as_str() {
                "queued" => out.jobs_queued = count,
                "running" => out.jobs_running = count,
                "succeeded" => out.jobs_succeeded = count,
                "failed" => out.jobs_failed = count,
                "cancelled" => out.jobs_cancelled = count,
                _ => {}
            }
        }
        Ok(out)
    })
}

fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0)
}

pub fn logs(
    state: &AppState,
    level: Option<&str>,
    limit: Option<u32>,
) -> Result<DiagnosticsLogsResponse, String> {
    let level = normalize_log_level(level)?;
    let limit = limit.unwrap_or(200).clamp(1, 1_000) as usize;
    let current = crate::logging::log_path_hint(&state.home);
    let files = ordered_log_files(&current);

    let mut all = Vec::new();
    for path in files {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            all.push(parse_log_line(line));
        }
    }

    let mut counts = DiagnosticsLogCounts::default();
    for entry in &all {
        match entry.level.as_str() {
            "error" => counts.error += 1,
            "warn" => counts.warn += 1,
            "info" => counts.info += 1,
            "debug" => counts.debug += 1,
            _ => counts.other += 1,
        }
    }

    let mut filtered: Vec<_> = all
        .into_iter()
        .filter(|entry| level == "all" || entry.level == level)
        .collect();
    let total = filtered.len();
    filtered.reverse();
    let truncated = total > limit;
    filtered.truncate(limit);

    Ok(DiagnosticsLogsResponse {
        path: current.display().to_string(),
        level,
        total,
        returned: filtered.len(),
        truncated,
        counts,
        entries: filtered,
    })
}

fn normalize_log_level(raw: Option<&str>) -> Result<String, String> {
    let value = raw.unwrap_or("all").trim().to_ascii_lowercase();
    let value = match value.as_str() {
        "" | "all" => "all",
        "error" => "error",
        "warn" | "warning" => "warn",
        "info" => "info",
        "debug" | "trace" => "debug",
        other => {
            return Err(format!(
                "日志级别只能是 all / error / warn / info / debug，收到 {other}"
            ));
        }
    };
    Ok(value.to_string())
}

fn ordered_log_files(current: &Path) -> Vec<PathBuf> {
    let name = current
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| "sdwd.log".into());
    let mut files = (1..=crate::logging::MAX_LOG_FILES)
        .rev()
        .map(|index| current.with_file_name(format!("{name}.{index}")))
        .collect::<Vec<_>>();
    files.push(current.to_path_buf());
    files
}

fn parse_log_line(line: &str) -> DiagnosticsLogEntry {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        let redacted = redact_text(line);
        return DiagnosticsLogEntry {
            ts: None,
            level: "info".into(),
            event: "raw".into(),
            fields: json!({ "message": redacted }),
            line: redacted,
        };
    };
    let ts = value.get("ts").and_then(Value::as_i64);
    let level = value
        .get("level")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "info".into());
    let event = value
        .get("event")
        .and_then(Value::as_str)
        .unwrap_or("log")
        .to_string();
    let fields = value
        .get("fields")
        .cloned()
        .map(redact_json)
        .unwrap_or_else(|| Value::Object(Map::new()));
    let line = json!({
        "ts": ts,
        "level": level,
        "event": event,
        "fields": fields,
    })
    .to_string();
    DiagnosticsLogEntry {
        ts,
        level,
        event,
        fields,
        line,
    }
}

fn redact_json(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, value)| {
                    if secret_key(&key) {
                        (key, Value::String("[已脱敏]".into()))
                    } else {
                        (key, redact_json(value))
                    }
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(redact_json).collect()),
        Value::String(text) => Value::String(redact_text(&text)),
        other => other,
    }
}

fn secret_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    [
        "api_key",
        "apikey",
        "secret",
        "token",
        "password",
        "cookie",
        "credential",
        "authorization",
        "private_key",
    ]
    .iter()
    .any(|needle| key.contains(needle))
}

fn redact_text(text: &str) -> String {
    const NEEDLES: &[&str] = &[
        "api_key",
        "apikey",
        "secret",
        "token",
        "password",
        "authorization",
        "private_key",
    ];
    let lower = text.to_ascii_lowercase();
    let bytes = text.as_bytes();
    let mut ranges = Vec::new();
    for needle in NEEDLES {
        let mut from = 0usize;
        while let Some(offset) = lower[from..].find(needle) {
            let start = from + offset;
            let after_key = start + needle.len();
            let search_end = (after_key + 32).min(lower.len());
            let Some(delimiter_offset) = lower[after_key..search_end].find(['=', ':']) else {
                from = after_key;
                continue;
            };
            let mut value_start = after_key + delimiter_offset + 1;
            while value_start < bytes.len()
                && (bytes[value_start].is_ascii_whitespace()
                    || matches!(bytes[value_start], b'"' | b'\''))
            {
                value_start += 1;
            }
            let mut value_end = value_start;
            while value_end < bytes.len()
                && !bytes[value_end].is_ascii_whitespace()
                && !matches!(
                    bytes[value_end],
                    b',' | b'&' | b'}' | b']' | b';' | b'"' | b'\''
                )
            {
                value_end += 1;
            }
            if value_end > value_start {
                ranges.push((value_start, value_end));
            }
            from = value_end.max(after_key);
        }
    }
    if ranges.is_empty() {
        return text.to_string();
    }
    ranges.sort_unstable();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    for (start, end) in ranges {
        if start < cursor {
            continue;
        }
        out.push_str(&text[cursor..start]);
        out.push_str("[已脱敏]");
        cursor = end;
    }
    out.push_str(&text[cursor..]);
    out
}
