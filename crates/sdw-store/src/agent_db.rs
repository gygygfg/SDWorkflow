//! Agent 隔离数据库：导出当前作用域的镜像，校验差异后原子合并。
//!
//! 镜像库去掉 `project_id`/`scope` 等内部字段，也不包含其它工程的数据。Agent 可以先用
//! 结构化查询读取，或者通过 Python/Shell 修改镜像；合并时只接受白名单表和固定列，
//! 所有新行由系统补回当前作用域，修改其他作用域或 DDL 会整批拒绝。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;

use rusqlite::types::ValueRef;
use rusqlite::{params, params_from_iter, Connection, OpenFlags, OptionalExtension, Transaction};
use serde_json::{json, Value};

use sdw_app::ports::{AgentDatabase, AgentDatabaseMerge, AgentDatabaseQuery, SqlQueryResult};
use sdw_domain::ids::ProjectId;
use sdw_domain::timeline::TimelineDoc;

use crate::db::{Db, StoreError};

const MAX_COLUMNS: usize = 80;
const MAX_OUTPUT_BYTES: usize = 256 * 1024;
const MAX_TEXT_CHARS: usize = 4_000;

const MIRROR_SCHEMA: &str = r#"
CREATE TABLE branch (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    is_current INTEGER NOT NULL,
    revision INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    parent_branch_id TEXT,
    color TEXT
);
CREATE TABLE asset (
    id TEXT PRIMARY KEY,
    slot_id TEXT,
    kind TEXT NOT NULL,
    hash TEXT NOT NULL,
    rel_path TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    media_state TEXT NOT NULL,
    review_state TEXT NOT NULL,
    quality TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE asset_label (
    id INTEGER PRIMARY KEY,
    asset_id TEXT NOT NULL,
    key TEXT NOT NULL,
    value TEXT NOT NULL,
    source TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    removed_at INTEGER
);
CREATE TABLE job (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    state TEXT NOT NULL,
    input_json TEXT NOT NULL,
    output_json TEXT,
    error TEXT,
    attempt INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    started_at INTEGER,
    finished_at INTEGER
);
CREATE TABLE timeline (
    branch_id TEXT PRIMARY KEY,
    doc_json TEXT NOT NULL,
    revision INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE review_note (
    id INTEGER PRIMARY KEY,
    asset_id TEXT NOT NULL,
    action TEXT NOT NULL,
    note TEXT NOT NULL,
    parameters_json TEXT NOT NULL DEFAULT '{}',
    created_at INTEGER NOT NULL
);
CREATE TABLE workflow (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    doc_json TEXT NOT NULL,
    revision INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE workflow_run (
    id TEXT PRIMARY KEY,
    workflow_id TEXT NOT NULL,
    state TEXT NOT NULL,
    doc_json TEXT NOT NULL,
    input_json TEXT NOT NULL,
    output_json TEXT NOT NULL,
    error TEXT,
    created_at INTEGER NOT NULL,
    started_at INTEGER,
    finished_at INTEGER,
    cancel_requested INTEGER NOT NULL
);
CREATE TABLE character_card (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    appearance TEXT NOT NULL,
    wardrobe TEXT NOT NULL,
    consistency TEXT NOT NULL,
    negative TEXT NOT NULL,
    ref_asset_ids TEXT NOT NULL,
    turnaround_asset_ids TEXT NOT NULL,
    thumbnail_asset_id TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE blockout_scene (
    row_id INTEGER PRIMARY KEY CHECK (row_id = 1),
    revision INTEGER NOT NULL,
    doc TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE cost_usage (
    id TEXT PRIMARY KEY,
    subject TEXT NOT NULL,
    kind TEXT NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    total REAL NOT NULL,
    currency TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    actual_total REAL,
    prompt_tokens INTEGER,
    completion_tokens INTEGER,
    media_seconds REAL,
    characters INTEGER,
    settled INTEGER
);
CREATE TABLE export (
    id TEXT PRIMARY KEY,
    branch_id TEXT,
    rel_path TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE TABLE pack (
    id TEXT PRIMARY KEY,
    rel_path TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE TABLE resource_card (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    doc_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE model_config (
    role TEXT PRIMARY KEY,
    provider TEXT,
    base_url TEXT,
    model TEXT,
    key_env TEXT,
    enabled INTEGER NOT NULL,
    timeout_secs INTEGER,
    options_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE config_item (
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    value_json TEXT NOT NULL,
    revision INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (kind, name)
);
CREATE TABLE episode (
    id TEXT PRIMARY KEY,
    number INTEGER NOT NULL,
    title TEXT NOT NULL,
    summary TEXT NOT NULL,
    status TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
"#;

#[derive(Debug, Clone, PartialEq)]
enum Cell {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl Cell {
    fn from_ref(value: ValueRef<'_>) -> Self {
        match value {
            ValueRef::Null => Self::Null,
            ValueRef::Integer(value) => Self::Integer(value),
            ValueRef::Real(value) => Self::Real(value),
            ValueRef::Text(value) => Self::Text(String::from_utf8_lossy(value).into_owned()),
            ValueRef::Blob(value) => Self::Blob(value.to_vec()),
        }
    }

    fn text(&self) -> Option<&str> {
        match self {
            Self::Text(value) => Some(value),
            _ => None,
        }
    }

    fn integer(&self) -> Option<i64> {
        match self {
            Self::Integer(value) => Some(*value),
            _ => None,
        }
    }

    fn required_text(&self, context: &str) -> Result<String, String> {
        self.text()
            .map(str::to_string)
            .ok_or_else(|| format!("{context} 必须是字符串"))
    }

    fn optional_text(&self, context: &str) -> Result<Option<String>, String> {
        match self {
            Self::Null => Ok(None),
            Self::Text(value) => Ok(Some(value.clone())),
            _ => Err(format!("{context} 必须是字符串或 NULL")),
        }
    }

    fn required_integer(&self, context: &str) -> Result<i64, String> {
        self.integer()
            .ok_or_else(|| format!("{context} 必须是整数"))
    }

    fn key_part(&self) -> String {
        match self {
            Self::Null => "n".into(),
            Self::Integer(value) => format!("i:{value}"),
            Self::Real(value) => format!("r:{:016x}", value.to_bits()),
            Self::Text(value) => format!("s:{}", value.len()) + ":" + value,
            Self::Blob(value) => format!("b:{}", value.len()),
        }
    }
}

#[derive(Debug, Clone)]
struct TableSpec {
    name: &'static str,
    columns: &'static [&'static str],
    key: &'static [&'static str],
    writable: bool,
}

const TABLES: &[TableSpec] = &[
    TableSpec {
        name: "branch",
        columns: &[
            "id",
            "name",
            "is_current",
            "revision",
            "created_at",
            "updated_at",
            "parent_branch_id",
            "color",
        ],
        key: &["id"],
        writable: false,
    },
    TableSpec {
        name: "asset",
        columns: &[
            "id",
            "slot_id",
            "kind",
            "hash",
            "rel_path",
            "size_bytes",
            "media_state",
            "review_state",
            "quality",
            "created_at",
            "updated_at",
        ],
        key: &["id"],
        writable: false,
    },
    TableSpec {
        name: "asset_label",
        columns: &[
            "id",
            "asset_id",
            "key",
            "value",
            "source",
            "created_at",
            "removed_at",
        ],
        key: &["id"],
        writable: false,
    },
    TableSpec {
        name: "job",
        columns: &[
            "id",
            "kind",
            "state",
            "input_json",
            "output_json",
            "error",
            "attempt",
            "created_at",
            "updated_at",
            "started_at",
            "finished_at",
        ],
        key: &["id"],
        writable: false,
    },
    TableSpec {
        name: "timeline",
        columns: &[
            "branch_id",
            "doc_json",
            "revision",
            "created_at",
            "updated_at",
        ],
        key: &["branch_id"],
        writable: true,
    },
    TableSpec {
        name: "review_note",
        columns: &[
            "id",
            "asset_id",
            "action",
            "note",
            "parameters_json",
            "created_at",
        ],
        key: &["id"],
        writable: false,
    },
    TableSpec {
        name: "workflow",
        columns: &[
            "id",
            "name",
            "doc_json",
            "revision",
            "created_at",
            "updated_at",
        ],
        key: &["id"],
        writable: true,
    },
    TableSpec {
        name: "workflow_run",
        columns: &[
            "id",
            "workflow_id",
            "state",
            "doc_json",
            "input_json",
            "output_json",
            "error",
            "created_at",
            "started_at",
            "finished_at",
            "cancel_requested",
        ],
        key: &["id"],
        writable: false,
    },
    TableSpec {
        name: "character_card",
        columns: &[
            "id",
            "name",
            "appearance",
            "wardrobe",
            "consistency",
            "negative",
            "ref_asset_ids",
            "turnaround_asset_ids",
            "thumbnail_asset_id",
            "created_at",
            "updated_at",
        ],
        key: &["id"],
        writable: true,
    },
    TableSpec {
        name: "blockout_scene",
        columns: &["row_id", "revision", "doc", "updated_at"],
        key: &["row_id"],
        writable: true,
    },
    TableSpec {
        name: "cost_usage",
        columns: &[
            "id",
            "subject",
            "kind",
            "provider",
            "model",
            "total",
            "currency",
            "created_at",
            "actual_total",
            "prompt_tokens",
            "completion_tokens",
            "media_seconds",
            "characters",
            "settled",
        ],
        key: &["id"],
        writable: false,
    },
    TableSpec {
        name: "export",
        columns: &[
            "id",
            "branch_id",
            "rel_path",
            "size_bytes",
            "sha256",
            "created_at",
        ],
        key: &["id"],
        writable: false,
    },
    TableSpec {
        name: "pack",
        columns: &["id", "rel_path", "size_bytes", "sha256", "created_at"],
        key: &["id"],
        writable: false,
    },
    TableSpec {
        name: "resource_card",
        columns: &["id", "kind", "doc_json", "created_at", "updated_at"],
        key: &["id"],
        writable: true,
    },
    TableSpec {
        name: "model_config",
        columns: &[
            "role",
            "provider",
            "base_url",
            "model",
            "key_env",
            "enabled",
            "timeout_secs",
            "options_json",
            "updated_at",
        ],
        key: &["role"],
        writable: true,
    },
    TableSpec {
        name: "config_item",
        columns: &[
            "kind",
            "name",
            "value_json",
            "revision",
            "created_at",
            "updated_at",
        ],
        key: &["kind", "name"],
        writable: true,
    },
    TableSpec {
        name: "episode",
        columns: &[
            "id",
            "number",
            "title",
            "summary",
            "status",
            "created_at",
            "updated_at",
        ],
        key: &["id"],
        writable: true,
    },
];

#[derive(Debug, Default)]
struct TableDiff {
    inserted: Vec<Vec<Cell>>,
    updated: Vec<Vec<Cell>>,
    deleted: Vec<Vec<Cell>>,
}

impl TableDiff {
    fn changed(&self) -> usize {
        self.inserted.len() + self.updated.len() + self.deleted.len()
    }
}

impl AgentDatabase for Db {
    fn export_agent_database(
        &self,
        project_id: &ProjectId,
        mirror_path: &Path,
    ) -> Result<(), String> {
        remove_sqlite_file(mirror_path)?;
        let mirror = Connection::open(mirror_path)
            .map_err(|error| format!("创建数据库副本失败: {error}"))?;
        mirror
            .execute_batch("PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF;")
            .map_err(|error| format!("初始化数据库副本失败: {error}"))?;
        mirror
            .execute_batch(MIRROR_SCHEMA)
            .map_err(|error| format!("创建数据库副本结构失败: {error}"))?;

        let scope = project_id.to_string();
        self.with_conn(|main| {
            populate_mirror(main, &mirror, &scope)?;
            Ok(())
        })
        .map_err(store_message)
    }

    fn merge_agent_database(
        &self,
        project_id: &ProjectId,
        mirror_path: &Path,
        baseline_path: &Path,
    ) -> Result<AgentDatabaseMerge, String> {
        let baseline = open_read_only(baseline_path, "基线数据库")?;
        let mirror = open_read_only(mirror_path, "修改后的数据库")?;
        validate_schema(&mirror)?;

        let mut changed_tables = Vec::new();
        let mut total_changes = 0usize;
        for spec in TABLES {
            let before = read_rows(&baseline, spec)?;
            let after = read_rows(&mirror, spec)?;
            let diff = diff_rows(spec, &before, &after)?;
            if diff.changed() == 0 {
                continue;
            }
            if !spec.writable {
                return Err(format!(
                    "表 {} 是只读表，不能修改；本次修改未合并",
                    spec.name
                ));
            }
            total_changes += diff.changed();
            changed_tables.push((spec.name, diff));
        }
        if total_changes == 0 {
            return Ok(AgentDatabaseMerge::default());
        }

        let pid = project_id.to_string();
        self.with_tx(|tx| {
            for (table, diff) in &changed_tables {
                match *table {
                    "workflow" => merge_workflows(tx, &pid, diff)?,
                    "character_card" => merge_characters(tx, &pid, diff)?,
                    "blockout_scene" => merge_blockout(tx, &pid, diff)?,
                    "resource_card" => merge_resource_cards(tx, &pid, diff)?,
                    "episode" => merge_episodes(tx, &pid, diff)?,
                    "timeline" => merge_timelines(tx, &pid, diff)?,
                    "config_item" => merge_config_items(tx, &pid, diff)?,
                    "model_config" => merge_model_configs(tx, &pid, diff)?,
                    other => {
                        return Err(StoreError::Data(format!(
                            "表 {other} 没有合并处理器，本次修改已拒绝"
                        )));
                    }
                }
            }
            Ok(())
        })
        .map_err(store_message)?;

        Ok(AgentDatabaseMerge {
            changed_rows: total_changes,
            tables: changed_tables
                .into_iter()
                .map(|(name, _)| name.to_string())
                .collect(),
        })
    }

    fn query_agent_database(
        &self,
        mirror_path: &Path,
        query: &AgentDatabaseQuery,
    ) -> Result<SqlQueryResult, String> {
        let started = Instant::now();
        let AgentDatabaseQuery {
            table,
            columns,
            filters,
            order_by,
            descending,
            limit,
        } = query;
        let table = table.as_str();
        let spec = table_spec(table).ok_or_else(|| format!("表 {table} 不可查询"))?;
        let selected = match columns {
            Some(columns) if !columns.is_empty() => {
                let mut seen = BTreeSet::new();
                for column in columns {
                    if !spec.columns.contains(&column.as_str()) {
                        return Err(format!("表 {table} 没有列 {column}"));
                    }
                    if !seen.insert(column.as_str()) {
                        return Err(format!("查询列 {column} 重复"));
                    }
                }
                if columns.len() > MAX_COLUMNS {
                    return Err(format!("查询列超过 {MAX_COLUMNS} 列上限"));
                }
                columns.iter().map(String::as_str).collect::<Vec<_>>()
            }
            _ => spec.columns.to_vec(),
        };
        if let Some(column) = order_by.as_deref() {
            if !spec.columns.contains(&column) {
                return Err(format!("表 {table} 没有排序列 {column}"));
            }
        }
        let mut parameters = Vec::new();
        let mut clauses = Vec::new();
        for (column, value) in filters {
            if !spec.columns.contains(&column.as_str()) {
                return Err(format!("表 {table} 没有过滤列 {column}"));
            }
            match value {
                Value::Null => clauses.push(format!("{} IS NULL", quote_ident(column))),
                Value::Bool(value) => {
                    clauses.push(format!("{} = ?", quote_ident(column)));
                    parameters.push(rusqlite::types::Value::Integer(i64::from(*value)));
                }
                Value::Number(number) => {
                    clauses.push(format!("{} = ?", quote_ident(column)));
                    parameters.push(if let Some(value) = number.as_i64() {
                        rusqlite::types::Value::Integer(value)
                    } else if let Some(value) = number.as_f64() {
                        rusqlite::types::Value::Real(value)
                    } else {
                        return Err(format!("过滤值 {column} 不是有效数字"));
                    });
                }
                Value::String(value) => {
                    clauses.push(format!("{} = ?", quote_ident(column)));
                    parameters.push(rusqlite::types::Value::Text(value.clone()));
                }
                _ => {
                    return Err(format!("过滤列 {column} 只支持标量值"));
                }
            }
        }
        if clauses.len() > 20 {
            return Err("过滤条件最多 20 个".into());
        }
        let limit = (*limit).clamp(1, 500);
        parameters.push(rusqlite::types::Value::Integer(limit as i64));
        let mut sql = format!(
            "SELECT {} FROM {}",
            selected
                .iter()
                .map(|column| quote_ident(column))
                .collect::<Vec<_>>()
                .join(", "),
            quote_ident(spec.name)
        );
        if !clauses.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&clauses.join(" AND "));
        }
        if let Some(column) = order_by.as_deref() {
            sql.push_str(" ORDER BY ");
            sql.push_str(&quote_ident(column));
            if *descending {
                sql.push_str(" DESC");
            }
        }
        sql.push_str(" LIMIT ?");

        let conn = open_read_only(mirror_path, "数据库副本")?;
        let mut statement = conn
            .prepare(&sql)
            .map_err(|error| format!("准备查询失败: {error}"))?;
        if statement.column_count() > MAX_COLUMNS {
            return Err(format!(
                "查询返回 {} 列，超过 {MAX_COLUMNS} 列上限",
                statement.column_count()
            ));
        }
        let column_count = statement.column_count();
        let result_columns = (0..column_count)
            .map(|index| {
                statement
                    .column_name(index)
                    .map(str::to_string)
                    .unwrap_or_else(|_| format!("column_{}", index + 1))
            })
            .collect::<Vec<_>>();
        let mut rows = statement
            .query(params_from_iter(parameters))
            .map_err(|error| format!("执行查询失败: {error}"))?;
        let mut result_rows = Vec::new();
        let mut truncated = false;
        let mut output_bytes = 0usize;
        while let Some(row) = rows
            .next()
            .map_err(|error| format!("读取查询结果失败: {error}"))?
        {
            let mut cells = Vec::with_capacity(column_count);
            let mut row_bytes = 2usize;
            for index in 0..column_count {
                let value = row
                    .get_ref(index)
                    .map_err(|error| format!("读取查询列失败: {error}"))?;
                let (value, was_truncated) = value_to_json(value);
                truncated |= was_truncated;
                row_bytes += value_size(&value) + 1;
                cells.push(value);
            }
            if output_bytes + row_bytes > MAX_OUTPUT_BYTES {
                truncated = true;
                break;
            }
            output_bytes += row_bytes;
            result_rows.push(cells);
        }
        Ok(SqlQueryResult {
            columns: result_columns,
            rows: result_rows,
            truncated,
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    }

    fn set_agent_model_config(
        &self,
        mirror_path: &Path,
        role: &str,
        patch: &Value,
    ) -> Result<(), String> {
        if !matches!(
            role,
            "text" | "image" | "video" | "vision" | "asr" | "audio"
        ) {
            return Err(format!("未知模型角色 {role}"));
        }
        let patch = patch
            .as_object()
            .ok_or_else(|| "模型配置修改必须是 JSON 对象".to_string())?;
        let conn = Connection::open(mirror_path)
            .map_err(|error| format!("打开数据库副本失败: {error}"))?;
        let existing = conn
            .query_row(
                "SELECT provider, base_url, model, key_env, enabled, timeout_secs, options_json, updated_at \
                 FROM model_config WHERE role = ?1",
                params![role],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, i64>(4)?,
                        row.get::<_, Option<i64>>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, i64>(7)?,
                    ))
                },
            )
            .optional()
            .map_err(|error| format!("读取模型配置副本失败: {error}"))?;

        let (
            mut provider,
            mut base_url,
            mut model,
            key_env,
            mut enabled,
            mut timeout_secs,
            raw_options,
            _,
        ) = existing.unwrap_or_else(|| (None, None, None, None, 1, None, "{}".to_string(), 0));
        if let Some(value) = patch.get("provider").and_then(Value::as_str) {
            provider = Some(value.to_string());
        }
        if let Some(value) = patch.get("base_url").and_then(Value::as_str) {
            base_url = Some(value.to_string());
        }
        if let Some(value) = patch.get("model").and_then(Value::as_str) {
            model = Some(value.to_string());
        }
        if let Some(value) = patch.get("enabled").and_then(Value::as_bool) {
            enabled = i64::from(value);
        }
        if let Some(value) = patch.get("timeout_secs") {
            timeout_secs = Some(
                value
                    .as_i64()
                    .ok_or_else(|| "timeout_secs 必须是整数".to_string())?,
            );
        }
        let parsed_options: Value = serde_json::from_str(&raw_options)
            .map_err(|error| format!("现有模型 options_json 损坏: {error}"))?;
        let mut options = parsed_options
            .as_object()
            .cloned()
            .ok_or_else(|| "现有模型 options_json 必须是对象".to_string())?;
        for key in ["workflow", "workflow_ref", "call_method"] {
            if let Some(value) = patch.get(key) {
                options.insert(key.to_string(), value.clone());
            }
        }
        let options_json = serde_json::to_string(&Value::Object(options))
            .map_err(|error| format!("模型 options_json 序列化失败: {error}"))?;
        let updated_at = sdw_domain::time::now_ms();
        conn.execute(
            "INSERT INTO model_config \
             (role, provider, base_url, model, key_env, enabled, timeout_secs, options_json, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) \
             ON CONFLICT(role) DO UPDATE SET \
               provider = excluded.provider, base_url = excluded.base_url, \
               model = excluded.model, key_env = excluded.key_env, \
               enabled = excluded.enabled, timeout_secs = excluded.timeout_secs, \
               options_json = excluded.options_json, updated_at = excluded.updated_at",
            params![
                role,
                provider,
                base_url,
                model,
                key_env,
                enabled,
                timeout_secs,
                options_json,
                updated_at
            ],
        )
        .map_err(|error| format!("写入模型配置副本失败: {error}"))?;
        Ok(())
    }

    fn remove_agent_model_config(&self, mirror_path: &Path, role: &str) -> Result<(), String> {
        let conn = Connection::open(mirror_path)
            .map_err(|error| format!("打开数据库副本失败: {error}"))?;
        conn.execute("DELETE FROM model_config WHERE role = ?1", params![role])
            .map_err(|error| format!("移除不可用模型配置失败: {error}"))?;
        Ok(())
    }
}

fn populate_mirror(
    main: &Connection,
    mirror: &Connection,
    project_id: &str,
) -> Result<(), StoreError> {
    let statements: &[(&str, &str)] = &[
        (
            "branch",
            "SELECT id, name, is_current, revision, created_at, updated_at, parent_branch_id, color \
             FROM main.branch WHERE project_id = ?1",
        ),
        (
            "asset",
            "SELECT id, slot_id, kind, hash, rel_path, size_bytes, media_state, review_state, \
                    quality, created_at, updated_at \
             FROM main.asset WHERE project_id = ?1",
        ),
        (
            "asset_label",
            "SELECT id, asset_id, key, value, source, created_at, removed_at \
             FROM main.asset_label \
             WHERE asset_id IN (SELECT id FROM main.asset WHERE project_id = ?1)",
        ),
        (
            "job",
            "SELECT id, kind, state, input_json, output_json, error, attempt, created_at, \
                    updated_at, started_at, finished_at \
             FROM main.job WHERE project_id = ?1",
        ),
        (
            "timeline",
            "SELECT branch_id, doc_json, revision, created_at, updated_at \
             FROM main.timeline WHERE project_id = ?1",
        ),
        (
            "review_note",
            "SELECT id, asset_id, action, note, parameters_json, created_at \
             FROM main.review_note \
             WHERE asset_id IN (SELECT id FROM main.asset WHERE project_id = ?1)",
        ),
        (
            "workflow",
            "SELECT id, name, doc_json, revision, created_at, updated_at \
             FROM main.workflow WHERE project_id = ?1 AND scope = 'project'",
        ),
        (
            "workflow_run",
            "SELECT id, workflow_id, state, doc_json, input_json, output_json, error, \
                    created_at, started_at, finished_at, cancel_requested \
             FROM main.workflow_run WHERE project_id = ?1",
        ),
        (
            "character_card",
            "SELECT id, name, appearance, wardrobe, consistency, negative, ref_asset_ids, \
                    turnaround_asset_ids, thumbnail_asset_id, created_at, updated_at \
             FROM main.character_card WHERE project_id = ?1 AND scope = 'project'",
        ),
        (
            "blockout_scene",
            "SELECT 1, revision, doc, updated_at FROM main.blockout_scene WHERE project_id = ?1",
        ),
        (
            "cost_usage",
            "SELECT id, subject, kind, provider, model, total, currency, created_at, actual_total, \
                    prompt_tokens, completion_tokens, media_seconds, characters, settled \
             FROM main.cost_usage WHERE project_id = ?1",
        ),
        (
            "export",
            "SELECT id, branch_id, rel_path, size_bytes, sha256, created_at \
             FROM main.project_export WHERE project_id = ?1",
        ),
        (
            "pack",
            "SELECT id, rel_path, size_bytes, sha256, created_at \
             FROM main.project_pack WHERE project_id = ?1",
        ),
        (
            "resource_card",
            "SELECT id, kind, json_remove(doc_json, '$.project_id', '$.scope'), created_at, updated_at \
             FROM main.resource_card WHERE project_id = ?1 AND scope = 'project'",
        ),
        (
            "model_config",
            "SELECT role, provider, base_url, model, key_env, enabled, timeout_secs, options_json, updated_at \
             FROM main.model_config WHERE project_id = ?1 AND scope = 'project'",
        ),
        (
            "config_item",
            "SELECT kind, name, value_json, revision, created_at, updated_at \
             FROM main.config_item \
             WHERE project_id = ?1 AND scope = 'project' AND kind <> 'models'",
        ),
        (
            "episode",
            "SELECT id, number, title, summary, status, created_at, updated_at \
             FROM main.episode WHERE project_id = ?1",
        ),
    ];
    for (table, select) in statements {
        let mut source = main.prepare(select)?;
        let column_count = source.column_count();
        let placeholders = (1..=column_count)
            .map(|index| format!("?{index}"))
            .collect::<Vec<_>>()
            .join(", ");
        let insert_sql = format!("INSERT INTO {table} VALUES ({placeholders})");
        let mut target = mirror.prepare(&insert_sql)?;
        let mut rows = source.query(params![project_id])?;
        while let Some(row) = rows.next()? {
            let mut values = Vec::with_capacity(column_count);
            for index in 0..column_count {
                values.push(owned_value(row.get_ref(index)?));
            }
            target.execute(params_from_iter(values))?;
        }
    }
    Ok(())
}

fn owned_value(value: ValueRef<'_>) -> rusqlite::types::Value {
    match value {
        ValueRef::Null => rusqlite::types::Value::Null,
        ValueRef::Integer(value) => rusqlite::types::Value::Integer(value),
        ValueRef::Real(value) => rusqlite::types::Value::Real(value),
        ValueRef::Text(value) => {
            rusqlite::types::Value::Text(String::from_utf8_lossy(value).into_owned())
        }
        ValueRef::Blob(value) => rusqlite::types::Value::Blob(value.to_vec()),
    }
}

fn validate_schema(mirror: &Connection) -> Result<(), String> {
    let expected_conn =
        Connection::open_in_memory().map_err(|error| format!("创建结构校验数据库失败: {error}"))?;
    expected_conn
        .execute_batch(MIRROR_SCHEMA)
        .map_err(|error| format!("创建结构校验数据库失败: {error}"))?;
    let expected = schema_objects(&expected_conn)?;
    let actual = schema_objects(mirror)?;

    for (name, sql) in &actual {
        let Some(expected_sql) = expected.get(name) else {
            return Err(format!("不允许新增或保留数据库对象 {name}；本次修改未合并"));
        };
        if expected_sql != sql {
            return Err(format!(
                "不允许修改表 {name} 的结构、约束或触发器；本次修改未合并"
            ));
        }
    }
    for name in expected.keys() {
        if !actual.contains_key(name) {
            return Err(format!("不允许删除表 {name}；本次修改未合并"));
        }
    }
    for spec in TABLES {
        let columns = table_columns(mirror, spec.name)?;
        if columns != spec.columns {
            return Err(format!("表 {} 的列被改动；本次修改未合并", spec.name));
        }
    }
    Ok(())
}

fn schema_objects(conn: &Connection) -> Result<BTreeMap<String, String>, String> {
    let mut statement = conn
        .prepare(
            "SELECT type, name, tbl_name, COALESCE(sql, '') \
             FROM sqlite_master ORDER BY type, name",
        )
        .map_err(|error| format!("读取数据库结构失败: {error}"))?;
    let mut rows = statement
        .query([])
        .map_err(|error| format!("读取数据库结构失败: {error}"))?;
    let mut objects = BTreeMap::new();
    while let Some(row) = rows
        .next()
        .map_err(|error| format!("读取数据库结构失败: {error}"))?
    {
        let kind: String = row.get(0).map_err(string_sql_error)?;
        let name: String = row.get(1).map_err(string_sql_error)?;
        let table: String = row.get(2).map_err(string_sql_error)?;
        let sql: String = row.get(3).map_err(string_sql_error)?;
        if kind == "index" && name.starts_with("sqlite_autoindex_") && table_spec(&table).is_some()
        {
            continue;
        }
        if kind != "table" || table_spec(&name).is_none() {
            return Err(format!(
                "不允许创建 {kind} 对象 {name}；只允许修改白名单数据表"
            ));
        }
        objects.insert(name, normalize_sql(&sql));
    }
    Ok(objects)
}

fn normalize_sql(sql: &str) -> String {
    sql.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn table_columns(conn: &Connection, table: &str) -> Result<Vec<&'static str>, String> {
    let sql = format!("PRAGMA table_info({})", quote_ident(table));
    let mut statement = conn
        .prepare(&sql)
        .map_err(|error| format!("读取表 {table} 结构失败: {error}"))?;
    let mut rows = statement
        .query([])
        .map_err(|error| format!("读取表 {table} 结构失败: {error}"))?;
    let mut names = Vec::new();
    while let Some(row) = rows
        .next()
        .map_err(|error| format!("读取表 {table} 结构失败: {error}"))?
    {
        names.push(row.get::<_, String>(1).map_err(string_sql_error)?);
    }
    let spec = table_spec(table).ok_or_else(|| format!("未知表 {table}"))?;
    if names != spec.columns {
        return Err(format!("表 {table} 的列与白名单不一致"));
    }
    Ok(spec.columns.to_vec())
}

fn read_rows(conn: &Connection, spec: &TableSpec) -> Result<BTreeMap<String, Vec<Cell>>, String> {
    let columns = spec
        .columns
        .iter()
        .map(|column| quote_ident(column))
        .collect::<Vec<_>>()
        .join(", ");
    let mut statement = conn
        .prepare(&format!("SELECT {columns} FROM {}", quote_ident(spec.name)))
        .map_err(|error| format!("读取表 {} 失败: {error}", spec.name))?;
    let mut rows = statement
        .query([])
        .map_err(|error| format!("读取表 {} 失败: {error}", spec.name))?;
    let mut result = BTreeMap::new();
    while let Some(row) = rows
        .next()
        .map_err(|error| format!("读取表 {} 失败: {error}", spec.name))?
    {
        let mut values = Vec::with_capacity(spec.columns.len());
        for index in 0..spec.columns.len() {
            values.push(Cell::from_ref(row.get_ref(index).map_err(|error| {
                format!("读取表 {} 单元格失败: {error}", spec.name)
            })?));
        }
        let key = row_key(spec, &values)?;
        if result.insert(key.clone(), values).is_some() {
            return Err(format!("表 {} 出现重复主键 {key}", spec.name));
        }
    }
    Ok(result)
}

fn row_key(spec: &TableSpec, row: &[Cell]) -> Result<String, String> {
    let mut parts = Vec::with_capacity(spec.key.len());
    for key in spec.key {
        let index = spec
            .columns
            .iter()
            .position(|column| column == key)
            .ok_or_else(|| format!("表 {} 缺少主键列 {key}", spec.name))?;
        parts.push(row[index].key_part());
    }
    Ok(parts.join("\u{1f}"))
}

fn diff_rows(
    spec: &TableSpec,
    before: &BTreeMap<String, Vec<Cell>>,
    after: &BTreeMap<String, Vec<Cell>>,
) -> Result<TableDiff, String> {
    let mut diff = TableDiff::default();
    for (key, row) in after {
        match before.get(key) {
            None => diff.inserted.push(row.clone()),
            Some(previous) if previous != row => diff.updated.push(row.clone()),
            Some(_) => {}
        }
    }
    for (key, row) in before {
        if !after.contains_key(key) {
            diff.deleted.push(row.clone());
        }
    }
    let _ = spec;
    Ok(diff)
}

fn merge_workflows(
    tx: &Transaction<'_>,
    project_id: &str,
    diff: &TableDiff,
) -> Result<(), StoreError> {
    for row in &diff.deleted {
        let id = cell_text(row, 0, "workflow.id")?;
        tx.execute(
            "DELETE FROM workflow WHERE id = ?1 AND project_id = ?2 AND scope = 'project'",
            params![id, project_id],
        )?;
    }
    for row in &diff.inserted {
        validate_workflow_row(row)?;
        let id = cell_text(row, 0, "workflow.id")?;
        let name = cell_text(row, 1, "workflow.name")?;
        let doc = cell_text(row, 2, "workflow.doc_json")?;
        let parsed: sdw_domain::workflow::WorkflowDoc = serde_json::from_str(&doc)
            .map_err(|error| StoreError::Data(format!("工作流 doc_json 不是合法 JSON: {error}")))?;
        let value = serde_json::to_value(&parsed)
            .map_err(|error| StoreError::Data(format!("工作流序列化失败: {error}")))?;
        ensure_json_asset_refs(tx, project_id, &value, "workflow.doc_json")?;
        let revision = cell_i64(row, 3, "workflow.revision")?;
        let created = cell_i64(row, 4, "workflow.created_at")?;
        let updated = cell_i64(row, 5, "workflow.updated_at")?;
        tx.execute(
            "INSERT INTO workflow \
             (id, scope, project_id, name, doc_json, revision, created_at, updated_at) \
             VALUES (?1, 'project', ?2, ?3, ?4, ?5, ?6, ?7)",
            params![id, project_id, name, doc, revision, created, updated],
        )?;
    }
    for row in &diff.updated {
        validate_workflow_row(row)?;
        let id = cell_text(row, 0, "workflow.id")?;
        let name = cell_text(row, 1, "workflow.name")?;
        let doc = cell_text(row, 2, "workflow.doc_json")?;
        let parsed: sdw_domain::workflow::WorkflowDoc = serde_json::from_str(&doc)
            .map_err(|error| StoreError::Data(format!("工作流 doc_json 不是合法 JSON: {error}")))?;
        let value = serde_json::to_value(&parsed)
            .map_err(|error| StoreError::Data(format!("工作流序列化失败: {error}")))?;
        ensure_json_asset_refs(tx, project_id, &value, "workflow.doc_json")?;
        let revision = cell_i64(row, 3, "workflow.revision")?;
        let updated = cell_i64(row, 5, "workflow.updated_at")?;
        let changed = tx.execute(
            "UPDATE workflow SET name = ?3, doc_json = ?4, revision = ?5, updated_at = ?6 \
             WHERE id = ?1 AND project_id = ?2 AND scope = 'project'",
            params![id, project_id, name, doc, revision, updated],
        )?;
        if changed == 0 {
            return Err(StoreError::Data(format!(
                "工作流 {id} 不在当前作用域，修改已拒绝"
            )));
        }
    }
    Ok(())
}

fn validate_workflow_row(row: &[Cell]) -> Result<(), StoreError> {
    let name = cell_text(row, 1, "workflow.name")?;
    if name.trim().is_empty() {
        return Err(StoreError::Data("工作流名称不能为空".into()));
    }
    let doc = cell_text(row, 2, "workflow.doc_json")?;
    let parsed: sdw_domain::workflow::WorkflowDoc = serde_json::from_str(&doc)
        .map_err(|error| StoreError::Data(format!("工作流 doc_json 不是合法 JSON: {error}")))?;
    parsed
        .validate()
        .map_err(|error| StoreError::Data(format!("工作流校验失败: {error}")))?;
    let revision = cell_i64(row, 3, "workflow.revision")?;
    if revision < 1 {
        return Err(StoreError::Data("工作流 revision 必须大于 0".into()));
    }
    Ok(())
}

fn merge_characters(
    tx: &Transaction<'_>,
    project_id: &str,
    diff: &TableDiff,
) -> Result<(), StoreError> {
    for row in &diff.deleted {
        let id = cell_text(row, 0, "character_card.id")?;
        tx.execute(
            "DELETE FROM character_card WHERE id = ?1 AND project_id = ?2 AND scope = 'project'",
            params![id, project_id],
        )?;
    }
    for (row, insert) in diff
        .inserted
        .iter()
        .map(|row| (row, true))
        .chain(diff.updated.iter().map(|row| (row, false)))
    {
        validate_character_row(tx, project_id, row)?;
        let id = cell_text(row, 0, "character_card.id")?;
        let name = cell_text(row, 1, "character_card.name")?;
        let appearance = cell_text(row, 2, "character_card.appearance")?;
        let wardrobe = cell_text(row, 3, "character_card.wardrobe")?;
        let consistency = cell_text(row, 4, "character_card.consistency")?;
        let negative = cell_text(row, 5, "character_card.negative")?;
        let refs = cell_text(row, 6, "character_card.ref_asset_ids")?;
        let turnarounds = cell_text(row, 7, "character_card.turnaround_asset_ids")?;
        let thumbnail = cell_optional_text(row, 8, "character_card.thumbnail_asset_id")?;
        let created = cell_i64(row, 9, "character_card.created_at")?;
        let updated = cell_i64(row, 10, "character_card.updated_at")?;
        if insert {
            tx.execute(
                "INSERT INTO character_card \
                 (id, scope, project_id, name, appearance, wardrobe, consistency, negative, \
                  ref_asset_ids, turnaround_asset_ids, thumbnail_asset_id, created_at, updated_at) \
                 VALUES (?1, 'project', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    id,
                    project_id,
                    name,
                    appearance,
                    wardrobe,
                    consistency,
                    negative,
                    refs,
                    turnarounds,
                    thumbnail,
                    created,
                    updated
                ],
            )?;
        } else {
            let changed = tx.execute(
                "UPDATE character_card SET name = ?3, appearance = ?4, wardrobe = ?5, \
                 consistency = ?6, negative = ?7, ref_asset_ids = ?8, \
                 turnaround_asset_ids = ?9, thumbnail_asset_id = ?10, updated_at = ?11 \
                 WHERE id = ?1 AND project_id = ?2 AND scope = 'project'",
                params![
                    id,
                    project_id,
                    name,
                    appearance,
                    wardrobe,
                    consistency,
                    negative,
                    refs,
                    turnarounds,
                    thumbnail,
                    updated
                ],
            )?;
            if changed == 0 {
                return Err(StoreError::Data(format!(
                    "角色卡 {id} 不在当前作用域，修改已拒绝"
                )));
            }
        }
    }
    Ok(())
}

fn validate_character_row(
    tx: &Transaction<'_>,
    project_id: &str,
    row: &[Cell],
) -> Result<(), StoreError> {
    let id = cell_text(row, 0, "character_card.id")?;
    if id.trim().is_empty() {
        return Err(StoreError::Data("角色卡 id 不能为空".into()));
    }
    if cell_text(row, 1, "character_card.name")?.trim().is_empty() {
        return Err(StoreError::Data("角色卡名称不能为空".into()));
    }
    for (index, label) in [(6, "ref_asset_ids"), (7, "turnaround_asset_ids")] {
        let raw = cell_text(row, index, label)?;
        let ids: Vec<String> = serde_json::from_str(&raw)
            .map_err(|error| StoreError::Data(format!("{label} 必须是字符串数组: {error}")))?;
        for asset_id in ids {
            ensure_asset_in_project(tx, project_id, &asset_id, label)?;
        }
    }
    if let Some(asset_id) = cell_optional_text(row, 8, "character_card.thumbnail_asset_id")? {
        ensure_asset_in_project(tx, project_id, &asset_id, "thumbnail_asset_id")?;
    }
    Ok(())
}

fn ensure_asset_in_project(
    tx: &Transaction<'_>,
    project_id: &str,
    asset_id: &str,
    field: &str,
) -> Result<(), StoreError> {
    let exists = tx
        .query_row(
            "SELECT 1 FROM asset WHERE id = ?1 AND project_id = ?2",
            params![asset_id, project_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if exists {
        Ok(())
    } else {
        Err(StoreError::Data(format!(
            "{field} 引用了当前作用域不存在的素材 {asset_id}"
        )))
    }
}

fn ensure_json_asset_refs(
    tx: &Transaction<'_>,
    project_id: &str,
    value: &Value,
    context: &str,
) -> Result<(), StoreError> {
    match value {
        Value::Object(object) => {
            for (key, item) in object {
                let lower = key.to_ascii_lowercase();
                if lower.ends_with("_asset_ids") {
                    if let Some(ids) = item.as_array() {
                        for id in ids {
                            if let Some(id) = id
                                .as_str()
                                .filter(|id| id.parse::<sdw_domain::ids::AssetId>().is_ok())
                            {
                                ensure_asset_in_project(tx, project_id, id, context)?;
                            }
                        }
                    }
                } else if lower == "asset_id" || lower.ends_with("_asset_id") {
                    if let Some(id) = item
                        .as_str()
                        .filter(|id| id.parse::<sdw_domain::ids::AssetId>().is_ok())
                    {
                        ensure_asset_in_project(tx, project_id, id, context)?;
                    }
                }
                ensure_json_asset_refs(tx, project_id, item, context)?;
            }
        }
        Value::Array(items) => {
            for item in items {
                ensure_json_asset_refs(tx, project_id, item, context)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn merge_blockout(
    tx: &Transaction<'_>,
    project_id: &str,
    diff: &TableDiff,
) -> Result<(), StoreError> {
    for _ in &diff.deleted {
        tx.execute(
            "DELETE FROM blockout_scene WHERE project_id = ?1",
            params![project_id],
        )?;
    }
    for row in diff.inserted.iter().chain(&diff.updated) {
        if cell_i64(row, 0, "blockout_scene.row_id")? != 1 {
            return Err(StoreError::Data("blockout_scene 只能有一行".into()));
        }
        let revision = cell_i64(row, 1, "blockout_scene.revision")?;
        if revision < 1 {
            return Err(StoreError::Data(
                "blockout_scene.revision 必须大于 0".into(),
            ));
        }
        let doc = cell_text(row, 2, "blockout_scene.doc")?;
        let parsed: Value = serde_json::from_str(&doc)
            .map_err(|error| StoreError::Data(format!("白模 doc 不是合法 JSON: {error}")))?;
        if !parsed.is_object() {
            return Err(StoreError::Data("白模 doc 必须是 JSON 对象".into()));
        }
        let updated = cell_i64(row, 3, "blockout_scene.updated_at")?;
        tx.execute(
            "INSERT INTO blockout_scene (project_id, revision, doc, updated_at) \
             VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT(project_id) DO UPDATE SET \
               revision = excluded.revision, doc = excluded.doc, updated_at = excluded.updated_at",
            params![project_id, revision, doc, updated],
        )?;
    }
    Ok(())
}

fn merge_resource_cards(
    tx: &Transaction<'_>,
    project_id: &str,
    diff: &TableDiff,
) -> Result<(), StoreError> {
    for row in &diff.deleted {
        let id = cell_text(row, 0, "resource_card.id")?;
        tx.execute(
            "DELETE FROM resource_card WHERE id = ?1 AND project_id = ?2 AND scope = 'project'",
            params![id, project_id],
        )?;
    }
    for (row, insert) in diff
        .inserted
        .iter()
        .map(|row| (row, true))
        .chain(diff.updated.iter().map(|row| (row, false)))
    {
        let id = cell_text(row, 0, "resource_card.id")?;
        if id.trim().is_empty() {
            return Err(StoreError::Data("资源 id 不能为空".into()));
        }
        let kind = cell_text(row, 1, "resource_card.kind")?;
        if !matches!(kind.as_str(), "style" | "effect") {
            return Err(StoreError::Data(format!("未知资源类型 {kind}")));
        }
        let raw_doc = cell_text(row, 2, "resource_card.doc_json")?;
        let mut doc: Value = serde_json::from_str(&raw_doc)
            .map_err(|error| StoreError::Data(format!("资源 doc_json 不是合法 JSON: {error}")))?;
        let object = doc
            .as_object_mut()
            .ok_or_else(|| StoreError::Data("资源 doc_json 必须是 JSON 对象".into()))?;
        object.insert("scope".into(), json!("project"));
        object.insert("project_id".into(), json!(project_id));
        ensure_json_asset_refs(tx, project_id, &doc, "resource_card.doc_json")?;
        let doc = serde_json::to_string(&doc)
            .map_err(|error| StoreError::Data(format!("资源序列化失败: {error}")))?;
        let created = cell_i64(row, 3, "resource_card.created_at")?;
        let updated = cell_i64(row, 4, "resource_card.updated_at")?;
        if insert {
            tx.execute(
                "INSERT INTO resource_card \
                 (id, kind, scope, project_id, doc_json, created_at, updated_at) \
                 VALUES (?1, ?2, 'project', ?3, ?4, ?5, ?6)",
                params![id, kind, project_id, doc, created, updated],
            )?;
        } else {
            let changed = tx.execute(
                "UPDATE resource_card SET kind = ?3, doc_json = ?4, updated_at = ?5 \
                 WHERE id = ?1 AND project_id = ?2 AND scope = 'project'",
                params![id, project_id, kind, doc, updated],
            )?;
            if changed == 0 {
                return Err(StoreError::Data(format!(
                    "资源 {id} 不在当前作用域，修改已拒绝"
                )));
            }
        }
    }
    Ok(())
}

fn merge_episodes(
    tx: &Transaction<'_>,
    project_id: &str,
    diff: &TableDiff,
) -> Result<(), StoreError> {
    for row in &diff.deleted {
        let id = cell_text(row, 0, "episode.id")?;
        tx.execute(
            "DELETE FROM episode WHERE id = ?1 AND project_id = ?2",
            params![id, project_id],
        )?;
    }
    for (row, insert) in diff
        .inserted
        .iter()
        .map(|row| (row, true))
        .chain(diff.updated.iter().map(|row| (row, false)))
    {
        let id = cell_text(row, 0, "episode.id")?;
        let number = cell_i64(row, 1, "episode.number")?;
        if number <= 0 {
            return Err(StoreError::Data("集数编号必须大于 0".into()));
        }
        let title = cell_text(row, 2, "episode.title")?;
        if title.trim().is_empty() {
            return Err(StoreError::Data("集数标题不能为空".into()));
        }
        let summary = cell_text(row, 3, "episode.summary")?;
        let status = cell_text(row, 4, "episode.status")?;
        if !matches!(status.as_str(), "planned" | "active" | "done") {
            return Err(StoreError::Data(format!("未知集数状态 {status}")));
        }
        let created = cell_i64(row, 5, "episode.created_at")?;
        let updated = cell_i64(row, 6, "episode.updated_at")?;
        if insert {
            tx.execute(
                "INSERT INTO episode \
                 (id, project_id, number, title, summary, status, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![id, project_id, number, title, summary, status, created, updated],
            )?;
        } else {
            let changed = tx.execute(
                "UPDATE episode SET number = ?3, title = ?4, summary = ?5, status = ?6, \
                 updated_at = ?7 WHERE id = ?1 AND project_id = ?2",
                params![id, project_id, number, title, summary, status, updated],
            )?;
            if changed == 0 {
                return Err(StoreError::Data(format!(
                    "集数 {id} 不在当前作用域，修改已拒绝"
                )));
            }
        }
    }
    Ok(())
}

fn merge_timelines(
    tx: &Transaction<'_>,
    project_id: &str,
    diff: &TableDiff,
) -> Result<(), StoreError> {
    for row in &diff.deleted {
        let branch = cell_text(row, 0, "timeline.branch_id")?;
        tx.execute(
            "DELETE FROM timeline WHERE project_id = ?1 AND branch_id = ?2",
            params![project_id, branch],
        )?;
    }
    for row in diff.inserted.iter().chain(&diff.updated) {
        let branch = cell_text(row, 0, "timeline.branch_id")?;
        ensure_branch_in_project(tx, project_id, &branch)?;
        let raw_doc = cell_text(row, 1, "timeline.doc_json")?;
        let doc: TimelineDoc = serde_json::from_str(&raw_doc)
            .map_err(|error| StoreError::Data(format!("时间轴不是合法 JSON: {error}")))?;
        doc.validate()
            .map_err(|error| StoreError::Data(format!("时间轴校验失败: {error}")))?;
        for track in &doc.tracks {
            for clip in &track.clips {
                if let Some(asset_id) = clip.asset_id {
                    ensure_asset_in_project(
                        tx,
                        project_id,
                        &asset_id.to_string(),
                        "timeline.asset_id",
                    )?;
                }
            }
        }
        let doc = serde_json::to_string(&doc)
            .map_err(|error| StoreError::Data(format!("时间轴序列化失败: {error}")))?;
        let revision = cell_i64(row, 2, "timeline.revision")?;
        if revision < 1 {
            return Err(StoreError::Data("时间轴 revision 必须大于 0".into()));
        }
        let created = cell_i64(row, 3, "timeline.created_at")?;
        let updated = cell_i64(row, 4, "timeline.updated_at")?;
        tx.execute(
            "INSERT INTO timeline \
             (project_id, branch_id, doc_json, revision, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             ON CONFLICT(project_id, branch_id) DO UPDATE SET \
               doc_json = excluded.doc_json, revision = excluded.revision, \
               updated_at = excluded.updated_at",
            params![project_id, branch, doc, revision, created, updated],
        )?;
    }
    Ok(())
}

fn ensure_branch_in_project(
    tx: &Transaction<'_>,
    project_id: &str,
    branch: &str,
) -> Result<(), StoreError> {
    let exists = tx
        .query_row(
            "SELECT 1 FROM branch WHERE id = ?1 AND project_id = ?2",
            params![branch, project_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if exists {
        Ok(())
    } else {
        Err(StoreError::Data(format!(
            "时间轴引用了当前作用域不存在的分支 {branch}"
        )))
    }
}

fn merge_config_items(
    tx: &Transaction<'_>,
    project_id: &str,
    diff: &TableDiff,
) -> Result<(), StoreError> {
    for row in &diff.deleted {
        let kind = cell_text(row, 0, "config_item.kind")?;
        let name = cell_text(row, 1, "config_item.name")?;
        reject_protected_config_write(&kind, &name)?;
        tx.execute(
            "DELETE FROM config_item \
             WHERE kind = ?1 AND name = ?2 AND scope = 'project' AND project_id = ?3",
            params![kind, name, project_id],
        )?;
        if kind == "models" {
            tx.execute(
                "DELETE FROM model_config \
                 WHERE role = ?1 AND scope = 'project' AND project_id = ?2",
                params![name, project_id],
            )?;
        }
    }
    for row in diff.inserted.iter().chain(&diff.updated) {
        let kind = cell_text(row, 0, "config_item.kind")?;
        let name = cell_text(row, 1, "config_item.name")?;
        reject_protected_config_write(&kind, &name)?;
        if kind.trim().is_empty() || name.trim().is_empty() {
            return Err(StoreError::Data("配置 kind/name 不能为空".into()));
        }
        let raw = cell_text(row, 2, "config_item.value_json")?;
        let value: Value = serde_json::from_str(&raw)
            .map_err(|error| StoreError::Data(format!("配置 value_json 不是合法 JSON: {error}")))?;
        reject_secret_config_value(&value)?;
        upsert_project_config(tx, project_id, &kind, &name, &value)?;
    }
    Ok(())
}

fn reject_protected_config_write(kind: &str, name: &str) -> Result<(), StoreError> {
    let reason = match (kind, name) {
        ("models", _) => "模型配置请通过 model_config 表或 model_config_set 修改",
        ("agent", "approval") => "Agent 不能修改自身的工具审批策略",
        ("cost", "confirmation") => "Agent 不能修改用户的云端花费确认策略",
        ("review", "manual_import") => "Agent 不能修改用户的手动导入审阅策略",
        ("review", "auto_check") => "Agent 不能修改用户的大模型自动检查策略",
        _ => return Ok(()),
    };
    Err(StoreError::Data(format!(
        "配置 {kind}/{name} 已拒绝：{reason}；本次修改未合并"
    )))
}

fn merge_model_configs(
    tx: &Transaction<'_>,
    project_id: &str,
    diff: &TableDiff,
) -> Result<(), StoreError> {
    for row in &diff.deleted {
        let role = cell_text(row, 0, "model_config.role")?;
        tx.execute(
            "DELETE FROM config_item \
             WHERE kind = 'models' AND name = ?1 AND scope = 'project' AND project_id = ?2",
            params![role, project_id],
        )?;
        tx.execute(
            "DELETE FROM model_config \
             WHERE role = ?1 AND scope = 'project' AND project_id = ?2",
            params![role, project_id],
        )?;
    }
    for row in diff.inserted.iter().chain(&diff.updated) {
        let role = cell_text(row, 0, "model_config.role")?;
        if !matches!(
            role.as_str(),
            "text" | "image" | "video" | "vision" | "asr" | "audio"
        ) {
            return Err(StoreError::Data(format!("未知模型角色 {role}")));
        }
        let provider = cell_optional_text(row, 1, "model_config.provider")?;
        let base_url = cell_optional_text(row, 2, "model_config.base_url")?;
        let model = cell_optional_text(row, 3, "model_config.model")?;
        let key_env = cell_optional_text(row, 4, "model_config.key_env")?;
        let enabled = cell_i64(row, 5, "model_config.enabled")?;
        if !matches!(enabled, 0 | 1) {
            return Err(StoreError::Data(
                "model_config.enabled 只能是 0 或 1".into(),
            ));
        }
        let timeout = match row[6] {
            Cell::Null => None,
            Cell::Integer(value) if (1..=3600).contains(&value) => Some(value),
            _ => {
                return Err(StoreError::Data(
                    "model_config.timeout_secs 必须是 1 到 3600 的整数".into(),
                ));
            }
        };
        let options_raw = cell_text(row, 7, "model_config.options_json")?;
        let options: Value = serde_json::from_str(&options_raw).map_err(|error| {
            StoreError::Data(format!("model_config.options_json 不是合法 JSON: {error}"))
        })?;
        let options = options
            .as_object()
            .ok_or_else(|| StoreError::Data("model_config.options_json 必须是对象".into()))?;
        reject_secret_config_value(&Value::Object(options.clone()))?;

        let existing = tx
            .query_row(
                "SELECT value_json FROM config_item \
                 WHERE kind = 'models' AND name = ?1 AND scope = 'project' AND project_id = ?2",
                params![role, project_id],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        let mut value = existing
            .as_deref()
            .map(serde_json::from_str::<Value>)
            .transpose()
            .map_err(|error| StoreError::Data(format!("现有模型配置损坏: {error}")))?
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
        set_optional(&mut value, "provider", provider);
        set_optional(&mut value, "base_url", base_url);
        set_optional(&mut value, "model", model);
        value.insert("enabled".into(), json!(enabled == 1));
        if let Some(timeout) = timeout {
            value.insert("timeout_secs".into(), json!(timeout));
        } else {
            value.remove("timeout_secs");
        }
        if let Some(key_env) = key_env {
            value.insert("api_key_env".into(), json!(key_env));
        } else {
            value.remove("key_env");
            value.remove("api_key_env");
        }
        for (key, item) in options {
            if !matches!(
                key.as_str(),
                "provider"
                    | "base_url"
                    | "model"
                    | "api_key_env"
                    | "key_env"
                    | "enabled"
                    | "timeout_secs"
            ) {
                value.insert(key.clone(), item.clone());
            }
        }
        upsert_project_config(tx, project_id, "models", &role, &Value::Object(value))?;
    }
    Ok(())
}

fn upsert_project_config(
    tx: &Transaction<'_>,
    project_id: &str,
    kind: &str,
    name: &str,
    value: &Value,
) -> Result<(), StoreError> {
    let raw = serde_json::to_string(value)
        .map_err(|error| StoreError::Data(format!("配置序列化失败: {error}")))?;
    let existing = tx
        .query_row(
            "SELECT row_id, revision, created_at FROM config_item \
             WHERE kind = ?1 AND name = ?2 AND scope = 'project' AND project_id = ?3",
            params![kind, name, project_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            },
        )
        .optional()?;
    let now = sdw_domain::time::now_ms();
    let (revision, created_at) = match &existing {
        Some((row_id, revision, created_at)) => {
            let next = revision.saturating_add(1);
            tx.execute(
                "UPDATE config_item SET value_json = ?2, revision = ?3, updated_at = ?4 \
                 WHERE row_id = ?1",
                params![row_id, raw, next, now],
            )?;
            (next, *created_at)
        }
        None => {
            tx.execute(
                "INSERT INTO config_item \
                 (row_id, kind, name, scope, project_id, value_json, revision, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, 'project', ?4, ?5, 1, ?6, ?6)",
                params![
                    uuid::Uuid::now_v7().to_string(),
                    kind,
                    name,
                    project_id,
                    raw,
                    now
                ],
            )?;
            (1, now)
        }
    };
    tx.execute(
        "INSERT INTO config_version \
         (kind, name, scope, project_id, revision, value_json, created_at) \
         VALUES (?1, ?2, 'project', ?3, ?4, ?5, ?6)",
        params![kind, name, project_id, revision, raw, now],
    )?;
    let _ = created_at;
    if kind == "models"
        && matches!(
            name,
            "text" | "image" | "video" | "vision" | "asr" | "audio"
        )
    {
        crate::repo::config::sync_model_config_row(
            tx,
            name,
            "project",
            Some(project_id.to_string()),
            value,
            now,
        )?;
    }
    Ok(())
}

fn set_optional(object: &mut serde_json::Map<String, Value>, key: &str, value: Option<String>) {
    if let Some(value) = value {
        object.insert(key.into(), Value::String(value));
    } else {
        object.remove(key);
    }
}

fn reject_secret_config_value(value: &Value) -> Result<(), StoreError> {
    fn walk(value: &Value, path: &str) -> Result<(), StoreError> {
        match value {
            Value::Object(object) => {
                for (key, item) in object {
                    let lower = key.to_ascii_lowercase();
                    let secret = !matches!(lower.as_str(), "api_key_env" | "key_env")
                        && [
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
                        .any(|needle| lower.contains(needle));
                    if secret {
                        return Err(StoreError::Data(format!(
                            "配置不能写入密钥字段 {path}.{key}；密钥只能由用户设置"
                        )));
                    }
                    walk(item, &format!("{path}.{key}"))?;
                }
            }
            Value::Array(items) => {
                for (index, item) in items.iter().enumerate() {
                    walk(item, &format!("{path}[{index}]"))?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    walk(value, "$")
}

fn cell_text(row: &[Cell], index: usize, field: &str) -> Result<String, StoreError> {
    row.get(index)
        .ok_or_else(|| StoreError::Data(format!("缺少字段 {field}")))?
        .required_text(field)
        .map_err(StoreError::Data)
}

fn cell_optional_text(
    row: &[Cell],
    index: usize,
    field: &str,
) -> Result<Option<String>, StoreError> {
    row.get(index)
        .ok_or_else(|| StoreError::Data(format!("缺少字段 {field}")))?
        .optional_text(field)
        .map_err(StoreError::Data)
}

fn cell_i64(row: &[Cell], index: usize, field: &str) -> Result<i64, StoreError> {
    row.get(index)
        .ok_or_else(|| StoreError::Data(format!("缺少字段 {field}")))?
        .required_integer(field)
        .map_err(StoreError::Data)
}

fn table_spec(name: &str) -> Option<&'static TableSpec> {
    let canonical = match name {
        "project_export" => "export",
        "project_pack" => "pack",
        other => other,
    };
    TABLES.iter().find(|spec| spec.name == canonical)
}

fn quote_ident(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}

fn open_read_only(path: &Path, label: &str) -> Result<Connection, String> {
    Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|error| format!("打开{label}失败（{}）: {error}", path.display()))
}

fn remove_sqlite_file(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("创建数据库副本目录失败: {error}"))?;
    }
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let target = if suffix.is_empty() {
            path.to_path_buf()
        } else {
            path.with_file_name(format!(
                "{}{suffix}",
                path.file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("agent.sqlite")
            ))
        };
        match std::fs::remove_file(&target) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "清理旧数据库副本失败（{}）: {error}",
                    target.display()
                ));
            }
        }
    }
    Ok(())
}

fn store_message(error: StoreError) -> String {
    match error {
        StoreError::Data(message) => message,
        other => other.to_string(),
    }
}

fn string_sql_error(error: rusqlite::Error) -> String {
    format!("读取数据库字段失败: {error}")
}

fn value_to_json(value: ValueRef<'_>) -> (Value, bool) {
    match value {
        ValueRef::Null => (Value::Null, false),
        ValueRef::Integer(number) => (json!(number), false),
        ValueRef::Real(number) => {
            if number.is_finite() {
                (json!(number), false)
            } else {
                (Value::Null, false)
            }
        }
        ValueRef::Text(bytes) => {
            let text = String::from_utf8_lossy(bytes);
            if text.chars().count() > MAX_TEXT_CHARS {
                (
                    Value::String(text.chars().take(MAX_TEXT_CHARS).collect()),
                    true,
                )
            } else {
                (Value::String(text.into_owned()), false)
            }
        }
        ValueRef::Blob(bytes) => (json!(format!("<blob {} bytes>", bytes.len())), false),
    }
}

fn value_size(value: &Value) -> usize {
    match value {
        Value::Null => 4,
        Value::Bool(value) => {
            if *value {
                4
            } else {
                5
            }
        }
        Value::Number(number) => number.to_string().len(),
        Value::String(text) => text.len() + 2,
        Value::Array(values) => 2 + values.iter().map(value_size).sum::<usize>() + values.len(),
        Value::Object(map) => {
            2 + map
                .iter()
                .map(|(key, value)| key.len() + value_size(value) + 4)
                .sum::<usize>()
                + map.len()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::make_project;
    use crate::seed_model_config_defaults;
    use rusqlite::Connection;
    use sdw_domain::ids::{AssetId, BranchId};

    fn fixture() -> (Db, ProjectId, ProjectId, std::path::PathBuf) {
        let db = Db::open_in_memory().unwrap();
        let first = make_project(&db, "first");
        let second = make_project(&db, "second");
        let branch = BranchId::new();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO branch \
                 (id, project_id, name, is_current, revision, created_at, updated_at) \
                 VALUES (?1, ?2, 'main', 1, 1, 1, 1)",
                params![branch.to_string(), first.id.to_string()],
            )?;
            conn.execute(
                "INSERT INTO asset \
                 (id, project_id, kind, hash, rel_path, size_bytes, media_state, review_state, \
                  quality, created_at, updated_at) \
                 VALUES ('asset-first', ?1, 'image', 'hash', 'a.png', 1, 'ready', 'pending', \
                         'unchecked', 1, 1)",
                params![first.id.to_string()],
            )?;
            conn.execute(
                "INSERT INTO asset \
                 (id, project_id, kind, hash, rel_path, size_bytes, media_state, review_state, \
                  quality, created_at, updated_at) \
                 VALUES ('asset-second', ?1, 'image', 'hash2', 'b.png', 1, 'ready', 'pending', \
                         'unchecked', 1, 1)",
                params![second.id.to_string()],
            )?;
            Ok(())
        })
        .unwrap();
        let root = std::env::temp_dir().join(format!("sdw-agent-db-test-{}", ProjectId::new()));
        std::fs::create_dir_all(&root).unwrap();
        (db, first.id, second.id, root)
    }

    #[test]
    fn mirror_strips_scope_and_merges_valid_changes_transactionally() {
        let (db, first, second, root) = fixture();
        let mirror = root.join("mirror.sqlite");
        let baseline = root.join("baseline.sqlite");
        db.export_agent_database(&first, &baseline).unwrap();
        db.export_agent_database(&first, &mirror).unwrap();
        let conn = Connection::open(&mirror).unwrap();
        let columns: Vec<String> = conn
            .prepare("PRAGMA table_info(asset)")
            .unwrap()
            .query_map([], |row| row.get(1))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(!columns.iter().any(|column| column == "project_id"));
        let objects: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_master WHERE type IN ('table', 'view') ORDER BY name")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(
            objects
                .iter()
                .all(|name| !name.starts_with("project_") && name != "project"),
            "镜像库不应暴露工程表或工程字段: {objects:?}"
        );
        for table in &objects {
            let columns: Vec<String> = conn
                .prepare(&format!(
                    "PRAGMA table_info(\"{}\")",
                    table.replace('"', "\"\"")
                ))
                .unwrap()
                .query_map([], |row| row.get(1))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            assert!(
                !columns
                    .iter()
                    .any(|column| column == "project_id" || column == "scope"),
                "镜像表 {table} 不应包含 project_id/scope: {columns:?}"
            );
        }
        conn.execute(
            "INSERT INTO episode \
             (id, number, title, summary, status, created_at, updated_at) \
             VALUES ('episode-1', 1, '第一集', '', 'planned', 1, 1)",
            [],
        )
        .unwrap();
        drop(conn);

        let merged = db.merge_agent_database(&first, &mirror, &baseline).unwrap();
        assert_eq!(merged.changed_rows, 1);
        assert!(db
            .with_conn(|conn| {
                let project: String = conn.query_row(
                    "SELECT project_id FROM episode WHERE id = 'episode-1'",
                    [],
                    |row| row.get(0),
                )?;
                Ok(project)
            })
            .is_ok());
        assert!(
            db.with_conn(|conn| {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM episode WHERE id = 'episode-1' AND project_id = ?1",
                    params![first.to_string()],
                    |row| row.get(0),
                )?;
                Ok(count)
            })
            .unwrap()
                == 1
        );
        assert!(
            db.with_conn(|conn| {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM episode WHERE id = 'episode-1' AND project_id = ?1",
                    params![second.to_string()],
                    |row| row.get(0),
                )?;
                Ok(count)
            })
            .unwrap()
                == 0
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn merge_rejects_readonly_tables_and_ddl_without_partial_writes() {
        let (db, first, _second, root) = fixture();
        let mirror = root.join("mirror-bad.sqlite");
        let baseline = root.join("baseline-bad.sqlite");
        db.export_agent_database(&first, &baseline).unwrap();
        db.export_agent_database(&first, &mirror).unwrap();
        let conn = Connection::open(&mirror).unwrap();
        conn.execute("UPDATE asset SET rel_path = 'changed.png'", [])
            .unwrap();
        drop(conn);
        let error = db
            .merge_agent_database(&first, &mirror, &baseline)
            .unwrap_err();
        assert!(error.contains("asset"));
        assert!(error.contains("只读"));

        db.export_agent_database(&first, &baseline).unwrap();
        db.export_agent_database(&first, &mirror).unwrap();
        let conn = Connection::open(&mirror).unwrap();
        conn.execute("CREATE TABLE leaked (id TEXT)", []).unwrap();
        conn.execute(
            "INSERT INTO episode \
             (id, number, title, summary, status, created_at, updated_at) \
             VALUES ('episode-bad', 1, '第一集', '', 'planned', 1, 1)",
            [],
        )
        .unwrap();
        drop(conn);
        let error = db
            .merge_agent_database(&first, &mirror, &baseline)
            .unwrap_err();
        assert!(error.contains("泄露") || error.contains("leaked"));
        assert!(
            db.with_conn(|conn| {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM episode WHERE id = 'episode-bad'",
                    [],
                    |row| row.get(0),
                )?;
                Ok(count)
            })
            .unwrap()
                == 0,
            "校验失败必须整批回滚"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn merge_rejects_cross_scope_asset_references() {
        let (db, first, second, root) = fixture();
        let branch: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT id FROM branch WHERE project_id = ?1 LIMIT 1",
                    params![first.to_string()],
                    |row| row.get(0),
                )?)
            })
            .unwrap();
        let local = AssetId::new();
        let foreign = AssetId::new();
        db.with_conn(|conn| {
            for (id, project) in [(local, first), (foreign, second)] {
                conn.execute(
                    "INSERT INTO asset \
                     (id, project_id, kind, hash, rel_path, size_bytes, media_state, review_state, \
                      quality, created_at, updated_at) \
                     VALUES (?1, ?2, 'image', ?1, 'x.png', 1, 'ready', 'pending', \
                             'unchecked', 1, 1)",
                    params![id.to_string(), project.to_string()],
                )?;
            }
            Ok(())
        })
        .unwrap();

        let mirror = root.join("mirror-cross-scope.sqlite");
        let baseline = root.join("baseline-cross-scope.sqlite");
        db.export_agent_database(&first, &baseline).unwrap();
        db.export_agent_database(&first, &mirror).unwrap();
        let doc = json!({
            "fps": 30,
            "width": 1920,
            "height": 1080,
            "tracks": [{
                "id": "v1",
                "kind": "video",
                "clips": [{
                    "id": "clip-foreign",
                    "asset_id": foreign.to_string(),
                    "start_ms": 0,
                    "duration_ms": 1000
                }]
            }]
        })
        .to_string();
        let conn = Connection::open(&mirror).unwrap();
        conn.execute(
            "INSERT INTO timeline \
             (branch_id, doc_json, revision, created_at, updated_at) \
             VALUES (?1, ?2, 1, 1, 1)",
            params![branch, doc],
        )
        .unwrap();
        drop(conn);

        let error = db
            .merge_agent_database(&first, &mirror, &baseline)
            .unwrap_err();
        assert!(error.contains("timeline.asset_id"), "{error}");
        assert!(error.contains("当前作用域不存在"), "{error}");
        let count = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM timeline WHERE project_id = ?1",
                    params![first.to_string()],
                    |row| row.get::<_, i64>(0),
                )?)
            })
            .unwrap();
        assert_eq!(count, 0, "跨作用域素材引用必须整批拒绝");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn model_config_merge_preserves_existing_secret_and_updates_project_override() {
        let (db, first, _second, root) = fixture();
        let defaults = BTreeMap::new();
        seed_model_config_defaults(&db, &defaults).unwrap();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO config_item \
                 (row_id, kind, name, scope, project_id, value_json, revision, created_at, updated_at) \
                 VALUES ('cfg-model', 'models', 'text', 'project', ?1, \
                         '{\"provider\":\"ark\",\"model\":\"old\",\"api_key\":\"must-stay\"}', 1, 1, 1)",
                params![first.to_string()],
            )?;
            conn.execute(
                "INSERT INTO model_config \
                 (row_id, role, scope, project_id, provider, base_url, model, key_env, enabled, \
                  timeout_secs, options_json, updated_at) \
                 VALUES (?1, 'text', 'project', ?2, 'ark', '', 'old', NULL, 1, \
                         60, '{}', 1)",
                params![
                    format!("project:{}:text", first),
                    first.to_string()
                ],
            )?;
            Ok(())
        })
        .unwrap();
        let mirror = root.join("mirror-model.sqlite");
        let baseline = root.join("baseline-model.sqlite");
        db.export_agent_database(&first, &baseline).unwrap();
        db.export_agent_database(&first, &mirror).unwrap();
        let conn = Connection::open(&mirror).unwrap();
        let mirrored_model_config_items: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM config_item WHERE kind = 'models'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            mirrored_model_config_items, 0,
            "镜像不能暴露模型配置 value_json 中的密钥"
        );
        conn.execute(
            "UPDATE model_config SET model = 'new-model', enabled = 1",
            [],
        )
        .unwrap();
        drop(conn);
        db.merge_agent_database(&first, &mirror, &baseline).unwrap();
        let value: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT value_json FROM config_item \
                     WHERE kind = 'models' AND name = 'text' AND scope = 'project' AND project_id = ?1",
                    params![first.to_string()],
                    |row| row.get(0),
                )?)
            })
            .unwrap();
        let parsed: Value = serde_json::from_str(&value).unwrap();
        assert_eq!(parsed["model"], "new-model");
        assert_eq!(parsed["api_key"], "must-stay");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn protected_policy_configs_cannot_be_changed_by_the_mirror() {
        let (db, first, _second, root) = fixture();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO config_item \
                 (row_id, kind, name, scope, project_id, value_json, revision, created_at, updated_at) \
                 VALUES ('cfg-cost-confirm', 'cost', 'confirmation', 'project', ?1, \
                         '{\"enabled\":true}', 1, 1, 1)",
                params![first.to_string()],
            )?;
            Ok(())
        })
        .unwrap();
        let mirror = root.join("mirror-config-guard.sqlite");
        let baseline = root.join("baseline-config-guard.sqlite");
        db.export_agent_database(&first, &baseline).unwrap();
        db.export_agent_database(&first, &mirror).unwrap();
        let conn = Connection::open(&mirror).unwrap();
        conn.execute(
            "UPDATE config_item SET value_json = '{\"enabled\":false}' \
             WHERE kind = 'cost' AND name = 'confirmation'",
            [],
        )
        .unwrap();
        drop(conn);

        let error = db
            .merge_agent_database(&first, &mirror, &baseline)
            .unwrap_err();
        assert!(error.contains("花费确认"), "{error}");
        let enabled: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT value_json FROM config_item \
                     WHERE kind = 'cost' AND name = 'confirmation' AND project_id = ?1",
                    params![first.to_string()],
                    |row| row.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(enabled, "{\"enabled\":true}");

        db.export_agent_database(&first, &baseline).unwrap();
        db.export_agent_database(&first, &mirror).unwrap();
        let conn = Connection::open(&mirror).unwrap();
        conn.execute(
            "INSERT INTO config_item \
             (kind, name, value_json, revision, created_at, updated_at) \
             VALUES ('models', 'text', '{\"api_key\":\"must-not-enter\"}', 1, 1, 1)",
            [],
        )
        .unwrap();
        drop(conn);
        let error = db
            .merge_agent_database(&first, &mirror, &baseline)
            .unwrap_err();
        assert!(error.contains("model_config"), "{error}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn review_auto_check_config_is_protected_from_agent_mirrors() {
        let error = reject_protected_config_write("review", "auto_check").unwrap_err();
        assert!(error.to_string().contains("自动检查"));
        assert!(reject_protected_config_write("review", "manual_import").is_err());
        assert!(reject_protected_config_write("review", "display").is_ok());
    }
}
