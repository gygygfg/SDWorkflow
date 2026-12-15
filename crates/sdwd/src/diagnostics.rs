//! 本机诊断快照：只读数据库计数 + 路径/日志/配置状态。

use std::path::Path;

use sdw_contract::dto::{DiagnosticsCheck, DiagnosticsCounts, DiagnosticsResponse};
use sdw_store::StoreError;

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
            "未配置日志上传（缺少 SDW_LOG_UPLOAD_URL / SDW_LOG_UPLOAD_TOKEN）".into()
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
        let mut out = DiagnosticsCounts::default();
        out.projects = conn.query_row("SELECT COUNT(*) FROM project", [], |row| row.get(0))?;
        out.assets = conn.query_row("SELECT COUNT(*) FROM asset", [], |row| row.get(0))?;
        out.active_labels = conn.query_row(
            "SELECT COUNT(*) FROM asset_label WHERE removed_at IS NULL",
            [],
            |row| row.get(0),
        )?;
        out.events = conn.query_row("SELECT COUNT(*) FROM event_log", [], |row| row.get(0))?;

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
