//! Agent 只读 SQL 实现。
//!
//! 安全边界分三层：
//! 1. 只接受单条 SELECT / WITH 查询，并由 SQLite 准备阶段拒绝多语句；
//! 2. `authorizer` 默认拒绝一切非只读动作，表名与函数名使用白名单；
//! 3. 限制执行时间、行数、列数和输出体积，避免拖垮服务。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::types::ValueRef;
use serde_json::{json, Value};

use sdw_app::ports::{ReadOnlySql, SqlQueryResult};
use sdw_domain::ids::ProjectId;

use crate::db::Db;

const QUERY_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_SQL_BYTES: usize = 32 * 1024;
const MAX_COLUMNS: usize = 80;
const MAX_OUTPUT_BYTES: usize = 256 * 1024;
const MAX_TEXT_CHARS: usize = 4_000;

const SCOPED_TABLES: &[&str] = &[
    "branch",
    "asset",
    "asset_label",
    "job",
    "timeline",
    "review_note",
    "workflow",
    "workflow_run",
    "character_card",
    "blockout_scene",
    "cost_usage",
    "project_export",
    "project_pack",
    "resource_card",
    "model_config",
    "episode",
];
const AVAILABLE_SQL_TABLES: &str = "branch、asset、asset_label、job、timeline、review_note、workflow、workflow_run、character_card、resource_card、blockout_scene、model_config、project_export、project_pack、cost_usage、episode";

const ALLOWED_FUNCTIONS: &[&str] = &[
    "abs",
    "avg",
    "ceil",
    "ceiling",
    "char",
    "coalesce",
    "count",
    "cume_dist",
    "date",
    "datetime",
    "dense_rank",
    "first_value",
    "floor",
    "format",
    "group_concat",
    "hex",
    "ifnull",
    "iif",
    "instr",
    "json",
    "json_array",
    "json_array_length",
    "json_each",
    "json_error_position",
    "json_extract",
    "json_group_array",
    "json_group_object",
    "json_insert",
    "json_object",
    "json_patch",
    "json_quote",
    "json_remove",
    "json_replace",
    "json_set",
    "json_tree",
    "json_type",
    "json_valid",
    "julianday",
    "lag",
    "last_value",
    "lead",
    "length",
    "like",
    "lower",
    "ltrim",
    "max",
    "min",
    "nullif",
    "ntile",
    "percent_rank",
    "printf",
    "quote",
    "rank",
    "replace",
    "round",
    "row_number",
    "rtrim",
    "sign",
    "sqrt",
    "strftime",
    "substr",
    "substring",
    "sum",
    "time",
    "total",
    "trim",
    "typeof",
    "unixepoch",
    "unicode",
    "upper",
];

impl ReadOnlySql for Db {
    fn query_for_project(
        &self,
        project_id: &ProjectId,
        sql: &str,
        max_rows: usize,
    ) -> Result<SqlQueryResult, String> {
        let started = Instant::now();
        let sql = sql.trim();
        if sql.is_empty() {
            return Err("SQL 不能为空".into());
        }
        if sql.len() > MAX_SQL_BYTES {
            return Err(format!("SQL 超过 {MAX_SQL_BYTES} 字节上限"));
        }
        if !is_read_only_statement(sql) {
            return Err("只允许单条 SELECT / WITH 只读查询".into());
        }
        if !is_single_statement(sql) {
            return Err("只允许单条 SQL 语句".into());
        }
        if references_engine_schema(sql) {
            return Err(engine_schema_error());
        }
        let max_rows = max_rows.clamp(1, 500);
        let scope_id = project_id.to_string();

        let outcome = self.with_conn(|conn| {
            clear_project_scope(conn);
            install_project_scope(conn, &scope_id)?;

            let interrupted = Arc::new(AtomicBool::new(false));
            let flag = interrupted.clone();
            let deadline = Instant::now() + QUERY_TIMEOUT;
            conn.authorizer(Some(authorize));
            conn.progress_handler(
                1_000,
                Some(move || {
                    if Instant::now() >= deadline {
                        flag.store(true, Ordering::Relaxed);
                        true
                    } else {
                        false
                    }
                }),
            );

            let result = run_query(conn, sql, max_rows, &interrupted, started);

            conn.progress_handler(0, None::<fn() -> bool>);
            conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
            clear_project_scope(conn);
            result
        });
        match outcome {
            Ok(result) => Ok(result),
            Err(crate::StoreError::Data(message)) => Err(friendly_sql_error(message)),
            Err(other) => Err(other.to_string()),
        }
    }
}

fn install_project_scope(
    conn: &rusqlite::Connection,
    project_id: &str,
) -> Result<(), crate::StoreError> {
    let id = sql_literal(project_id);
    let asset_ids = format!("SELECT id FROM main.asset WHERE project_id = {id}");
    let views = [
        format!(
            "CREATE TEMP VIEW branch AS \
             SELECT id, name, is_current, revision, created_at, updated_at, \
                    parent_branch_id, color \
             FROM main.branch WHERE project_id = {id}"
        ),
        format!(
            "CREATE TEMP VIEW asset AS \
             SELECT id, slot_id, kind, hash, rel_path, size_bytes, media_state, \
                    review_state, quality, created_at, updated_at \
             FROM main.asset WHERE project_id = {id}"
        ),
        format!(
            "CREATE TEMP VIEW asset_label AS \
             SELECT id, asset_id, key, value, source, created_at, removed_at \
             FROM main.asset_label WHERE asset_id IN ({asset_ids})"
        ),
        format!(
            "CREATE TEMP VIEW job AS \
             SELECT id, kind, state, input_json, output_json, error, attempt, \
                    created_at, updated_at, started_at, finished_at \
             FROM main.job WHERE project_id = {id}"
        ),
        format!(
            "CREATE TEMP VIEW timeline AS \
             SELECT branch_id, doc_json, revision, created_at, updated_at \
             FROM main.timeline WHERE project_id = {id}"
        ),
        format!(
            "CREATE TEMP VIEW review_note AS \
             SELECT id, asset_id, action, note, parameters_json, created_at \
             FROM main.review_note WHERE asset_id IN ({asset_ids})"
        ),
        format!(
            "CREATE TEMP VIEW workflow AS \
             SELECT id, name, doc_json, revision, created_at, updated_at \
             FROM main.workflow WHERE project_id = {id} AND scope = 'project'"
        ),
        format!(
            "CREATE TEMP VIEW workflow_run AS \
             SELECT id, workflow_id, state, doc_json, input_json, output_json, error, \
                    created_at, started_at, finished_at, cancel_requested \
             FROM main.workflow_run WHERE project_id = {id}"
        ),
        format!(
            "CREATE TEMP VIEW character_card AS \
             SELECT id, name, appearance, wardrobe, consistency, negative, \
                    ref_asset_ids, turnaround_asset_ids, thumbnail_asset_id, \
                    created_at, updated_at \
             FROM main.character_card WHERE project_id = {id} AND scope = 'project'"
        ),
        format!(
            "CREATE TEMP VIEW blockout_scene AS \
             SELECT revision, doc, updated_at \
             FROM main.blockout_scene WHERE project_id = {id}"
        ),
        format!(
            "CREATE TEMP VIEW cost_usage AS \
             SELECT id, subject, kind, provider, model, total, currency, created_at, \
                    actual_total, prompt_tokens, completion_tokens, media_seconds, \
                    characters, settled \
             FROM main.cost_usage WHERE project_id = {id}"
        ),
        format!(
            "CREATE TEMP VIEW project_export AS \
             SELECT id, branch_id, rel_path, size_bytes, sha256, created_at \
             FROM main.project_export WHERE project_id = {id}"
        ),
        format!(
            "CREATE TEMP VIEW project_pack AS \
             SELECT id, rel_path, size_bytes, sha256, created_at \
             FROM main.project_pack WHERE project_id = {id}"
        ),
        format!(
            "CREATE TEMP VIEW resource_card AS \
             SELECT id, kind, \
                    json_remove(doc_json, '$.project_id', '$.scope') AS doc_json, \
                    created_at, updated_at \
             FROM main.resource_card WHERE project_id = {id}"
        ),
        format!(
            "CREATE TEMP VIEW model_config AS \
             SELECT 'project:' || role AS row_id, role, provider, base_url, model, \
                    key_env, enabled, timeout_secs, options_json, updated_at \
             FROM main.model_config WHERE project_id = {id} AND scope = 'project'"
        ),
        format!(
            "CREATE TEMP VIEW episode AS \
             SELECT id, number, title, summary, status, created_at, updated_at \
             FROM main.episode WHERE project_id = {id}"
        ),
    ];
    for view in views {
        conn.execute_batch(&view)?;
    }
    Ok(())
}

fn clear_project_scope(conn: &rusqlite::Connection) {
    for table in SCOPED_TABLES {
        let _ = conn.execute_batch(&format!("DROP VIEW IF EXISTS temp.\"{table}\""));
    }
}

fn sql_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn run_query(
    conn: &rusqlite::Connection,
    sql: &str,
    max_rows: usize,
    interrupted: &AtomicBool,
    started: Instant,
) -> Result<SqlQueryResult, crate::StoreError> {
    let sql_result = (|| -> Result<SqlQueryResult, String> {
        let mut statement = conn
            .prepare(sql)
            .map_err(|error| format_sql_error(error, interrupted))?;
        if !statement.readonly() {
            return Err("只允许只读查询".into());
        }
        let column_count = statement.column_count();
        if column_count > MAX_COLUMNS {
            return Err(format!(
                "查询返回 {column_count} 列，超过 {MAX_COLUMNS} 列上限"
            ));
        }
        let columns = (0..column_count)
            .map(|index| {
                statement
                    .column_name(index)
                    .map(str::to_string)
                    .unwrap_or_else(|_| format!("column_{}", index + 1))
            })
            .collect::<Vec<_>>();

        let mut rows = statement
            .query([])
            .map_err(|error| format_sql_error(error, interrupted))?;
        let mut output = Vec::new();
        let mut truncated = false;
        let mut output_bytes = 0usize;

        loop {
            let next = match rows.next() {
                Ok(value) => value,
                Err(error) => return Err(format_sql_error(error, interrupted)),
            };
            let Some(row) = next else {
                break;
            };
            if output.len() >= max_rows {
                truncated = true;
                break;
            }
            let mut cells = Vec::with_capacity(column_count);
            let mut row_bytes = 2usize;
            for index in 0..column_count {
                let value = row
                    .get_ref(index)
                    .map_err(|error| format_sql_error(error, interrupted))?;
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
            output.push(cells);
        }

        Ok(SqlQueryResult {
            columns,
            rows: output,
            truncated,
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    })();

    match sql_result {
        Ok(result) => Ok(result),
        Err(message) => Err(crate::StoreError::Data(message)),
    }
}

fn format_sql_error(error: rusqlite::Error, interrupted: &AtomicBool) -> String {
    if interrupted.load(Ordering::Relaxed) {
        format!("查询超过 {} 秒已中止", QUERY_TIMEOUT.as_secs())
    } else {
        format!("SQL 执行失败: {error}")
    }
}

fn is_read_only_statement(sql: &str) -> bool {
    let mut rest = sql.trim_start();
    loop {
        if let Some(after) = rest.strip_prefix("--") {
            rest = after
                .split_once('\n')
                .map(|(_, tail)| tail)
                .unwrap_or("")
                .trim_start();
            continue;
        }
        if let Some(after) = rest.strip_prefix("/*") {
            let Some((_, tail)) = after.split_once("*/") else {
                return false;
            };
            rest = tail.trim_start();
            continue;
        }
        if let Some(after) = rest.strip_prefix('(') {
            rest = after.trim_start();
            continue;
        }
        break;
    }
    let first = rest
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    first == "select" || first == "with"
}

fn is_single_statement(sql: &str) -> bool {
    let bytes = sql.as_bytes();
    let mut index = 0usize;
    let mut quote: Option<u8> = None;
    let mut terminated = false;
    while index < bytes.len() {
        let current = bytes[index];
        if let Some(delimiter) = quote {
            if current == delimiter {
                if delimiter != b']' && bytes.get(index + 1) == Some(&delimiter) {
                    index += 2;
                    continue;
                }
                quote = None;
            }
            index += 1;
            continue;
        }
        match current {
            b'\'' | b'"' | b'`' => quote = Some(current),
            b'[' => quote = Some(b']'),
            b'-' if bytes.get(index + 1) == Some(&b'-') => {
                index += 2;
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
                continue;
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index += 2;
                let mut closed = false;
                while index + 1 < bytes.len() {
                    if bytes[index] == b'*' && bytes[index + 1] == b'/' {
                        index += 2;
                        closed = true;
                        break;
                    }
                    index += 1;
                }
                if !closed {
                    return false;
                }
                continue;
            }
            b';' => terminated = true,
            value if value.is_ascii_whitespace() => {}
            _ => {
                if terminated {
                    return false;
                }
            }
        }
        index += 1;
    }
    quote.is_none()
}

fn authorize(context: AuthContext<'_>) -> Authorization {
    match context.action {
        AuthAction::Select | AuthAction::Recursive => Authorization::Allow,
        AuthAction::Read {
            table_name,
            column_name,
        } => {
            if sensitive_column(column_name) {
                return Authorization::Deny;
            }
            let read_scoped_view = context.accessor.is_none()
                && context.database_name == Some("temp")
                && scoped_table(table_name);
            let read_view_storage = context.accessor.is_some() && scoped_table(table_name);
            if read_scoped_view || read_view_storage {
                Authorization::Allow
            } else {
                Authorization::Deny
            }
        }
        AuthAction::Function { function_name } => {
            if ALLOWED_FUNCTIONS
                .iter()
                .any(|name| name.eq_ignore_ascii_case(function_name))
            {
                Authorization::Allow
            } else {
                Authorization::Deny
            }
        }
        _ => Authorization::Deny,
    }
}

fn scoped_table(name: &str) -> bool {
    SCOPED_TABLES
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(name))
}

fn sensitive_column(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [
        "token",
        "secret",
        "password",
        "cookie",
        "credential",
        "authorization",
        "api_key",
        "private_key",
    ]
    .iter()
    .any(|needle| name.contains(needle))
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
            let chars = text.chars().count();
            if chars > MAX_TEXT_CHARS {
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

fn references_engine_schema(sql: &str) -> bool {
    let lower = sql.to_ascii_lowercase();
    ["sqlite_master", "sqlite_schema", "pragma"]
        .iter()
        .any(|needle| lower.contains(needle))
        || lower.contains("main.")
        || lower.contains("temp.")
}

fn engine_schema_error() -> String {
    "只读查询只能访问当前工程资源，不能查询 sqlite_master、PRAGMA 或 main/temp 数据库限定名".into()
}

fn friendly_sql_error(message: String) -> String {
    let lower = message.to_ascii_lowercase();
    if lower.contains("no such table: config")
        || lower.contains("no such table: config_item")
        || lower.contains("no such table: setting")
        || lower.contains("no such table: settings")
    {
        return format!(
            "当前工程内没有全局 config/config_item 表；全局配置请用 config_resolve 读取，模型配置请查当前工程的 model_config。可用表：{AVAILABLE_SQL_TABLES}。"
        );
    }
    if lower.contains("not authorized")
        || (lower.contains("access to ") && lower.contains("prohibited"))
        || lower.contains("no such table: project")
        || lower.contains("no such table: projects")
        || lower.contains("sqlite_master")
        || lower.contains("sqlite_schema")
    {
        return format!(
            "当前工程内没有工程表；工程由用户管理，Agent 只能查询当前工程资源。可用表：{AVAILABLE_SQL_TABLES}。"
        );
    }
    message
}

#[cfg(test)]
mod tests {
    use rusqlite::params;

    use super::*;

    fn seeded_db() -> (Db, ProjectId, ProjectId) {
        let db = Db::open_in_memory().unwrap();
        let first = ProjectId::new();
        let second = ProjectId::new();
        db.with_conn(|conn| {
            for (index, (id, name)) in [(first, "demo"), (second, "other")].iter().enumerate() {
                conn.execute(
                    "INSERT INTO project (id, name, status, root_path, created_at, updated_at) \
                     VALUES (?1, ?2, 'active', ?3, 1, 1)",
                    params![id.to_string(), name, format!("/tmp/{name}")],
                )?;
                conn.execute(
                    "INSERT INTO asset \
                     (id, project_id, kind, hash, rel_path, size_bytes, media_state, \
                      review_state, quality, created_at, updated_at) \
                     VALUES (?1, ?2, 'image', ?3, ?4, 10, 'ready', 'pending', 'unchecked', 1, 1)",
                    params![
                        format!("asset-{}", index + 1),
                        id.to_string(),
                        format!("hash-{}", index + 1),
                        format!("project-{}/image.png", index + 1)
                    ],
                )?;
                conn.execute(
                    "INSERT INTO episode \
                     (id, project_id, number, title, summary, status, created_at, updated_at) \
                     VALUES (?1, ?2, 1, ?3, '', 'planned', 1, 1)",
                    params![
                        format!("episode-{}", index + 1),
                        id.to_string(),
                        format!("第 {} 集", index + 1)
                    ],
                )?;
                conn.execute(
                    "INSERT INTO model_config \
                     (row_id, role, scope, project_id, provider, base_url, model, key_env, \
                      enabled, timeout_secs, options_json, updated_at) \
                     VALUES (?1, 'image', 'project', ?2, 'ark', 'https://ark.example/v1', \
                             ?3, 'ARK_API_KEY', 1, 60, '{}', 1)",
                    params![
                        format!("project:{}:image", id),
                        id.to_string(),
                        format!("seedream-{}", index + 1)
                    ],
                )?;
                conn.execute(
                    "INSERT INTO resource_card \
                     (id, kind, scope, project_id, doc_json, created_at, updated_at) \
                     VALUES (?1, 'style', 'project', ?2, ?3, 1, 1)",
                    params![
                        format!("style-{}", index + 1),
                        id.to_string(),
                        serde_json::json!({
                            "name": format!("风格 {}", index + 1),
                            "scope": "project",
                            "project_id": id.to_string()
                        })
                        .to_string()
                    ],
                )?;
            }
            conn.execute(
                "INSERT INTO model_config \
                 (row_id, role, scope, project_id, provider, base_url, model, key_env, \
                  enabled, timeout_secs, options_json, updated_at) \
                 VALUES ('default:image', 'image', 'default', NULL, 'comfyui', '', 'm', NULL, \
                         1, 60, '{}', 1)",
                [],
            )?;
            conn.execute(
                "INSERT INTO device (id, name, platform, created_at, token_hash, token_prefix) \
                 VALUES ('d1', 'secret-device', 'linux', 1, 'hash', 'sdwdev_')",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        (db, first, second)
    }

    #[test]
    fn scopes_selects_to_the_current_project_and_limits_rows() {
        let (db, first, _second) = seeded_db();
        let result = db
            .query_for_project(&first, "SELECT id, rel_path FROM asset ORDER BY id", 10)
            .unwrap();
        assert_eq!(result.columns, vec!["id", "rel_path"]);
        assert_eq!(result.rows.len(), 1);
        assert_eq!(result.rows[0][0], json!("asset-1"));
        assert_eq!(result.rows[0][1], json!("project-1/image.png"));
        assert!(!result.truncated);

        let limited = db
            .query_for_project(&first, "SELECT id FROM asset", 0)
            .unwrap();
        assert_eq!(limited.rows.len(), 1);

        let episodes = db
            .query_for_project(&first, "SELECT title FROM episode", 10)
            .unwrap();
        assert_eq!(episodes.rows, vec![vec![json!("第 1 集")]]);
    }

    #[test]
    fn allows_cte_and_json_helpers_but_denies_writes_and_engine_schema() {
        let (db, first, _second) = seeded_db();
        let cte = db
            .query_for_project(
                &first,
                "WITH p AS (SELECT id FROM asset) SELECT count(*) FROM p",
                10,
            )
            .unwrap();
        assert_eq!(cte.rows[0][0], json!(1));

        let doc = db
            .query_for_project(
                &first,
                "SELECT json_extract(doc_json, '$.project_id'), json_extract(doc_json, '$.name') \
                 FROM resource_card",
                10,
            )
            .unwrap();
        assert_eq!(doc.rows[0][0], Value::Null);
        assert_eq!(doc.rows[0][1], json!("风格 1"));

        let write = db.query_for_project(&first, "UPDATE asset SET rel_path = 'changed'", 10);
        assert!(write.is_err());
        assert!(db
            .query_for_project(&first, "SELECT * FROM sqlite_master", 10)
            .unwrap_err()
            .contains("sqlite_master"));
        assert!(db
            .query_for_project(&first, "SELECT * FROM main.asset", 10)
            .unwrap_err()
            .contains("数据库限定名"));
    }

    #[test]
    fn hides_project_cross_project_and_sensitive_tables() {
        let (db, first, second) = seeded_db();
        let project = db
            .query_for_project(&first, "SELECT * FROM project", 10)
            .unwrap_err();
        assert!(project.contains("工程表"), "unexpected error: {project}");
        let config = db
            .query_for_project(&first, "SELECT * FROM config", 10)
            .unwrap_err();
        assert!(config.contains("全局配置"), "unexpected error: {config}");
        assert!(
            config.contains("config_resolve"),
            "unexpected error: {config}"
        );
        assert!(config.contains("config_item"), "unexpected error: {config}");
        assert!(db
            .query_for_project(&first, "SELECT * FROM device", 10)
            .is_err());
        assert!(db
            .query_for_project(&first, "SELECT * FROM config_item", 10)
            .is_err());
        assert!(db
            .query_for_project(&first, "SELECT load_extension('x')", 10)
            .is_err());
        assert!(db
            .query_for_project(&first, "SELECT randomblob(1000000)", 10)
            .is_err());
        assert!(db
            .query_for_project(&first, "SELECT * FROM asset; SELECT * FROM branch", 10)
            .is_err());
        assert!(db
            .query_for_project(&first, "SELECT project_id FROM asset", 10)
            .unwrap_err()
            .contains("project_id"));

        let other = db
            .query_for_project(&second, "SELECT id FROM asset", 10)
            .unwrap();
        assert_eq!(other.rows, vec![vec![json!("asset-2")]]);
    }

    #[test]
    fn exposes_only_the_current_project_model_config_without_project_identity() {
        let (db, first, _second) = seeded_db();
        let result = db
            .query_for_project(
                &first,
                "SELECT row_id, role, provider, model, key_env, enabled FROM model_config",
                10,
            )
            .unwrap();
        assert_eq!(result.rows.len(), 1);
        assert_eq!(result.rows[0][0], json!("project:image"));
        assert_eq!(result.rows[0][1], json!("image"));
        assert_eq!(result.rows[0][3], json!("seedream-1"));
        assert_eq!(result.rows[0][4], json!("ARK_API_KEY"));
    }

    #[test]
    fn truncates_long_text_and_large_output() {
        let (db, first, _second) = seeded_db();
        let long = "x".repeat(MAX_TEXT_CHARS + 50);
        let result = db
            .query_for_project(&first, &format!("SELECT '{long}' AS text"), 10)
            .unwrap();
        assert!(result.truncated);
        assert_eq!(
            result.rows[0][0].as_str().unwrap().chars().count(),
            MAX_TEXT_CHARS
        );
    }
}
