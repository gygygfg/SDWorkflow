use std::path::Path;
use std::sync::Mutex;

use rusqlite::Connection;
use thiserror::Error;

pub const SCHEMA_VERSION: i64 = 27;

const MIGRATIONS: &[(&str, &str)] = &[
    ("0001_core", include_str!("../migrations/0001_core.sql")),
    ("0002_config", include_str!("../migrations/0002_config.sql")),
    (
        "0003_timeline",
        include_str!("../migrations/0003_timeline.sql"),
    ),
    ("0004_review", include_str!("../migrations/0004_review.sql")),
    ("0005_pack", include_str!("../migrations/0005_pack.sql")),
    ("0006_export", include_str!("../migrations/0006_export.sql")),
    ("0007_agent", include_str!("../migrations/0007_agent.sql")),
    ("0008_cost", include_str!("../migrations/0008_cost.sql")),
    ("0009_usage", include_str!("../migrations/0009_usage.sql")),
    (
        "0010_workflow",
        include_str!("../migrations/0010_workflow.sql"),
    ),
    (
        "0011_workflow_cancel",
        include_str!("../migrations/0011_workflow_cancel.sql"),
    ),
    (
        "0012_cost_bill",
        include_str!("../migrations/0012_cost_bill.sql"),
    ),
    (
        "0013_job_asr",
        include_str!("../migrations/0013_job_asr.sql"),
    ),
    (
        "0014_job_vision",
        include_str!("../migrations/0014_job_vision.sql"),
    ),
    (
        "0015_blockout",
        include_str!("../migrations/0015_blockout.sql"),
    ),
    (
        "0016_character",
        include_str!("../migrations/0016_character.sql"),
    ),
    (
        "0017_branch_timeline",
        include_str!("../migrations/0017_branch_timeline.sql"),
    ),
    (
        "0018_devices",
        include_str!("../migrations/0018_devices.sql"),
    ),
    (
        "0019_platform",
        include_str!("../migrations/0019_platform.sql"),
    ),
    (
        "0020_agent_identity",
        include_str!("../migrations/0020_agent_identity.sql"),
    ),
    (
        "0021_remove_legacy_text_model",
        include_str!("../migrations/0021_remove_legacy_text_model.sql"),
    ),
    (
        "0022_agent_fixed_identity",
        include_str!("../migrations/0022_agent_fixed_identity.sql"),
    ),
    (
        "0023_resource_scopes",
        include_str!("../migrations/0023_resource_scopes.sql"),
    ),
    (
        "0024_project_creative",
        include_str!("../migrations/0024_project_creative.sql"),
    ),
    (
        "0025_model_config",
        include_str!("../migrations/0025_model_config.sql"),
    ),
    (
        "0026_episodes_character_media",
        include_str!("../migrations/0026_episodes_character_media.sql"),
    ),
    (
        "0027_review_rework_parameters",
        include_str!("../migrations/0027_review_rework_parameters.sql"),
    ),
];

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("数据库错误: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("文件错误: {0}")]
    Io(#[from] std::io::Error),

    #[error("{0} 不存在")]
    NotFound(String),

    #[error("{0}")]
    Conflict(String),

    #[error("数据格式错误: {0}")]
    Data(String),
}

pub struct Db {
    conn: Mutex<Connection>,
}

impl Db {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(path)?;
        Self::from_conn(conn, true)
    }

    pub fn open_in_memory() -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory()?;
        Self::from_conn(conn, false)
    }

    fn from_conn(conn: Connection, file: bool) -> Result<Self, StoreError> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        if file {
            // 内存库不支持 WAL，开了也不会持久化。
            let _ = conn.pragma_update(None, "journal_mode", "WAL");
            // 大工程导入/长稳写压后，WAL 不要无限占盘：checkpoint 后截到 16MB。
            // 只影响磁盘占用，不影响 WAL 的崩溃恢复语义。
            let _ = conn.pragma_update(None, "journal_size_limit", 16 * 1024 * 1024);
        }
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.migrate()?;
        Ok(db)
    }

    pub fn migrate(&self) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let current: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        for (index, (_name, sql)) in MIGRATIONS.iter().enumerate() {
            let version = (index + 1) as i64;
            if current < version {
                conn.execute_batch(sql)?;
                conn.pragma_update(None, "user_version", version)?;
            }
        }
        Ok(())
    }

    pub fn schema_version(&self) -> Result<i64, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    pub fn with_conn<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        f(&conn)
    }

    pub fn with_tx<T>(
        &self,
        f: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        let value = f(&tx)?;
        tx.commit()?;
        Ok(value)
    }

    pub fn append_event(
        &self,
        topic: &str,
        project_id: Option<&str>,
        data: &serde_json::Value,
    ) -> Result<u64, StoreError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT INTO event_log (topic, project_id, data_json, created_at) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![
                topic,
                project_id,
                serde_json::to_string(data).map_err(|e| StoreError::Data(e.to_string()))?,
                sdw_domain::time::now_ms()
            ],
        )?;
        Ok(conn.last_insert_rowid() as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 建一个停在 0016 的旧库（模拟升级前的用户数据）。
    fn legacy_connection_at_16() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        for (index, (_name, sql)) in MIGRATIONS.iter().enumerate().take(16) {
            conn.execute_batch(sql).unwrap();
            conn.pragma_update(None, "user_version", (index + 1) as i64)
                .unwrap();
        }
        conn
    }

    #[test]
    fn migration_0017_backfills_main_branch_and_keeps_old_timeline() {
        let conn = legacy_connection_at_16();
        let project = "0190f000-0000-7000-8000-000000000001";
        let empty_project = "0190f000-0000-7000-8000-000000000002";
        conn.execute(
            "INSERT INTO project (id, name, status, root_path, revision, created_at, updated_at) \
             VALUES (?1, '旧工程', 'active', '/tmp/old', 1, 100, 200)",
            rusqlite::params![project],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO project (id, name, status, root_path, revision, created_at, updated_at) \
             VALUES (?1, '空工程', 'active', '/tmp/empty', 1, 300, 400)",
            rusqlite::params![empty_project],
        )
        .unwrap();
        let doc = r#"{"fps":24,"width":1280,"height":720,"tracks":[]}"#;
        conn.execute(
            "INSERT INTO timeline (project_id, doc_json, revision, created_at, updated_at) \
             VALUES (?1, ?2, 7, 500, 600)",
            rusqlite::params![project, doc],
        )
        .unwrap();

        let db = Db::from_conn(conn, false).unwrap();
        assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
        db.with_conn(|conn| {
            let branch: (String, String, i64, i64, i64) = conn.query_row(
                "SELECT id, name, is_current, created_at, updated_at FROM branch \
                 WHERE project_id = ?1",
                rusqlite::params![project],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )?;
            assert_eq!(branch.1, "main");
            assert_eq!(branch.2, 1);
            assert_eq!(branch.3, 500);
            assert_eq!(branch.4, 600);
            // 迁移里生成的 id 必须能被 uuid crate 解析。
            branch.0.parse::<uuid::Uuid>().unwrap();
            let (branch_id, doc_json, revision): (String, String, i64) = conn.query_row(
                "SELECT branch_id, doc_json, revision FROM timeline WHERE project_id = ?1",
                rusqlite::params![project],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            assert_eq!(branch_id, branch.0);
            assert_eq!(doc_json, doc);
            assert_eq!(revision, 7);

            let empty_main: i64 = conn.query_row(
                "SELECT COUNT(*) FROM branch WHERE project_id = ?1 AND is_current = 1",
                rusqlite::params![empty_project],
                |row| row.get(0),
            )?;
            assert_eq!(empty_main, 1);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn migration_0017_normalizes_multiple_current_branches() {
        let conn = legacy_connection_at_16();
        let project = "0190f000-0000-7000-8000-000000000003";
        conn.execute(
            "INSERT INTO project (id, name, status, root_path, revision, created_at, updated_at) \
             VALUES (?1, '多分支', 'active', '/tmp/multi', 1, 1, 1)",
            rusqlite::params![project],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO branch (id, project_id, name, is_current, revision, created_at, updated_at) \
             VALUES ('0190f000-0000-7000-8000-000000000011', ?1, 'main', 1, 1, 10, 10), \
                    ('0190f000-0000-7000-8000-000000000012', ?1, 'alt', 1, 1, 20, 20)",
            rusqlite::params![project],
        )
        .unwrap();

        let db = Db::from_conn(conn, false).unwrap();
        db.with_conn(|conn| {
            let current: i64 = conn.query_row(
                "SELECT COUNT(*) FROM branch WHERE project_id = ?1 AND is_current = 1",
                rusqlite::params![project],
                |row| row.get(0),
            )?;
            assert_eq!(current, 1);
            let name: String = conn.query_row(
                "SELECT name FROM branch WHERE project_id = ?1 AND is_current = 1",
                rusqlite::params![project],
                |row| row.get(0),
            )?;
            assert_eq!(name, "main");
            // 部分唯一索引生效。
            let duplicate = conn.execute(
                "INSERT INTO branch (id, project_id, name, is_current, revision, created_at, updated_at) \
                 VALUES ('0190f000-0000-7000-8000-000000000013', ?1, 'third', 1, 1, 30, 30)",
                rusqlite::params![project],
            );
            assert!(duplicate.is_err());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn migration_0021_removes_legacy_placeholder_text_model_config() {
        let conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        for (index, (_name, sql)) in MIGRATIONS.iter().enumerate().take(20) {
            conn.execute_batch(sql).unwrap();
            conn.pragma_update(None, "user_version", (index + 1) as i64)
                .unwrap();
        }
        conn.execute(
            "INSERT INTO config_item (row_id, kind, name, scope, project_id, value_json, revision, created_at, updated_at) VALUES \
             ('r1', 'models', 'text', 'global', NULL, \
              '{\"enabled\":true,\"provider\":\"openai_compatible\",\"base_url\":\"http://127.0.0.1:8080/v1\",\"model\":\"local-text\",\"api_key_env\":\"SDW_TEXT_KEY\"}', \
              1, 1, 1), \
             ('r2', 'models', 'image', 'global', NULL, \
              '{\"enabled\":true,\"provider\":\"openai_compatible\",\"base_url\":\"http://127.0.0.1:8080/v1\",\"model\":\"local-image\"}', \
              1, 1, 1)",
            [],
        )
        .unwrap();
        let db = Db::from_conn(conn, false).unwrap();
        assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
        let remaining: Vec<String> = db
            .with_conn(|conn| {
                let mut stmt = conn.prepare("SELECT name FROM config_item ORDER BY name")?;
                let rows = stmt.query_map([], |row| row.get(0))?;
                Ok(rows.collect::<Result<Vec<String>, _>>()?)
            })
            .unwrap();
        assert_eq!(remaining, vec!["image".to_string()]);
    }

    #[test]
    fn migration_0023_adds_scopes_without_losing_workflow_runs() {
        let conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        for (index, (_name, sql)) in MIGRATIONS.iter().enumerate().take(22) {
            conn.execute_batch(sql).unwrap();
            conn.pragma_update(None, "user_version", (index + 1) as i64)
                .unwrap();
        }
        let project = "0190f000-0000-7000-8000-000000000001";
        conn.execute(
            "INSERT INTO project (id, name, status, root_path, created_at, updated_at) \
             VALUES (?1, 'legacy', 'active', '/tmp/legacy', 1, 1)",
            rusqlite::params![project],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO workflow (id, project_id, name, doc_json, revision, created_at, updated_at) \
             VALUES ('0190f000-0000-7000-8000-000000000020', ?1, '旧流程', '{\"nodes\":[]}', 1, 1, 1)",
            rusqlite::params![project],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO workflow_run \
             (id, workflow_id, project_id, state, doc_json, input_json, output_json, created_at) \
             VALUES ('0190f000-0000-7000-8000-000000000030', \
                     '0190f000-0000-7000-8000-000000000020', ?1, 'succeeded', \
                     '{\"nodes\":[]}', '{}', '{}', 1)",
            rusqlite::params![project],
        )
        .unwrap();

        let db = Db::from_conn(conn, false).unwrap();
        db.with_conn(|conn| {
            let (scope, project_id): (String, Option<String>) = conn.query_row(
                "SELECT scope, project_id FROM workflow WHERE id = '0190f000-0000-7000-8000-000000000020'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            assert_eq!(scope, "project");
            assert_eq!(project_id.as_deref(), Some(project));
            let runs: i64 = conn.query_row(
                "SELECT COUNT(*) FROM workflow_run WHERE id = '0190f000-0000-7000-8000-000000000030'",
                [],
                |row| row.get(0),
            )?;
            assert_eq!(runs, 1);
            let fk_issues: i64 = conn.query_row(
                "SELECT COUNT(*) FROM pragma_foreign_key_check",
                [],
                |row| row.get(0),
            )?;
            assert_eq!(fk_issues, 0);

            conn.execute(
                "INSERT INTO workflow (id, scope, project_id, name, doc_json, revision, created_at, updated_at) \
                 VALUES ('0190f000-0000-7000-8000-000000000021', 'global', NULL, '全局流程', '{\"nodes\":[]}', 1, 1, 1)",
                [],
            )?;
            let invalid = conn.execute(
                "INSERT INTO workflow (id, scope, project_id, name, doc_json, revision, created_at, updated_at) \
                 VALUES ('0190f000-0000-7000-8000-000000000022', 'global', ?1, '坏流程', '{\"nodes\":[]}', 1, 1, 1)",
                rusqlite::params![project],
            );
            assert!(invalid.is_err());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn memory_db_migrates_to_current_version() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
    }

    #[test]
    fn migrate_is_idempotent() {
        let db = Db::open_in_memory().unwrap();
        db.migrate().unwrap();
        db.migrate().unwrap();
        assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
    }

    #[test]
    fn foreign_keys_are_enforced() {
        let db = Db::open_in_memory().unwrap();
        let err = db
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO asset (id, project_id, kind, hash, rel_path, size_bytes, media_state, review_state, quality, created_at, updated_at) \
                     VALUES ('a', 'missing-project', 'image', 'h', 'p', 1, 'ready', 'pending', 'unchecked', 1, 1)",
                    [],
                )?;
                Ok(())
            })
            .unwrap_err();
        assert!(matches!(err, StoreError::Sqlite(_)));
    }

    #[test]
    fn event_log_gets_monotonic_seq() {
        let db = Db::open_in_memory().unwrap();
        let a = db
            .append_event("projects", None, &serde_json::json!({"x": 1}))
            .unwrap();
        let b = db
            .append_event("projects", None, &serde_json::json!({"x": 2}))
            .unwrap();
        assert!(b > a);
    }

    #[test]
    fn concurrent_readers_do_not_deadlock() {
        let db = std::sync::Arc::new(Db::open_in_memory().unwrap());
        let mut handles = Vec::new();
        for _ in 0..8 {
            let db = db.clone();
            handles.push(std::thread::spawn(move || {
                for _ in 0..20 {
                    db.with_conn(|conn| {
                        let n: i64 =
                            conn.query_row("SELECT COUNT(*) FROM project", [], |r| r.get(0))?;
                        assert_eq!(n, 0);
                        Ok(())
                    })
                    .unwrap();
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
    }
}
