use std::collections::BTreeMap;

use rusqlite::Connection;
use rusqlite::{params, OptionalExtension, Row};
use serde_json::Value;
use uuid::Uuid;

use sdw_app::ports::{ConfigRepo, RepoResult};
use sdw_domain::config::{ConfigItem, ConfigKey, ConfigScope, ConfigVersion};
use sdw_domain::ids::ProjectId;

use crate::db::{Db, StoreError};
use crate::repo::{parse_enum, parse_id};

const COLUMNS: &str = "kind, name, scope, project_id, value_json, revision, created_at, updated_at";
const MODEL_ROLES: [&str; 7] = [
    "text",
    "image",
    "image_edit",
    "video",
    "vision",
    "asr",
    "audio",
];

fn json_error(e: serde_json::Error) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
}

fn parse_value(raw: String) -> rusqlite::Result<serde_json::Value> {
    serde_json::from_str(&raw).map_err(json_error)
}

fn row_to_item(row: &Row<'_>) -> rusqlite::Result<ConfigItem> {
    let project: Option<String> = row.get(3)?;
    Ok(ConfigItem {
        key: ConfigKey {
            kind: row.get(0)?,
            name: row.get(1)?,
            scope: parse_enum(row.get::<_, String>(2)?, ConfigScope::parse)?,
            project_id: project.map(parse_id::<ProjectId>).transpose()?,
        },
        value: parse_value(row.get(4)?)?,
        revision: row.get::<_, i64>(5)? as u64,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

fn project_binding(project_id: Option<&ProjectId>) -> Option<String> {
    project_id.map(|p| p.to_string())
}

fn model_row_id(role: &str, scope: &str, project_id: Option<&ProjectId>) -> String {
    match (scope, project_id) {
        ("project", Some(project_id)) => format!("project:{project_id}:{role}"),
        (_, _) => format!("{scope}:{role}"),
    }
}

fn optional_string(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn sensitive_model_option_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    if matches!(lower.as_str(), "api_key_env" | "key_env") {
        return false;
    }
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
    .any(|needle| lower.contains(needle))
}

fn sanitize_model_options(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(key, _)| !sensitive_model_option_key(key))
                .map(|(key, value)| (key.clone(), sanitize_model_options(value)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(sanitize_model_options).collect()),
        other => other.clone(),
    }
}

fn sync_model_config(
    conn: &Connection,
    key: &ConfigKey,
    value: &Value,
    updated_at: i64,
) -> Result<(), StoreError> {
    if key.kind != "models" || !MODEL_ROLES.contains(&key.name.as_str()) {
        return Ok(());
    }
    sync_model_config_row(
        conn,
        &key.name,
        key.scope.as_str(),
        project_binding(key.project_id.as_ref()),
        value,
        updated_at,
    )
}

fn remove_model_config(conn: &Connection, key: &ConfigKey) -> Result<(), StoreError> {
    if key.kind != "models" || !MODEL_ROLES.contains(&key.name.as_str()) {
        return Ok(());
    }
    let row_id = model_row_id(&key.name, key.scope.as_str(), key.project_id.as_ref());
    conn.execute(
        "DELETE FROM model_config WHERE row_id = ?1",
        params![row_id],
    )?;
    Ok(())
}

/// 把 `config/defaults.yaml` 中的模型默认值同步到 SQL 镜像表。
/// 默认值不属于用户覆盖，因此使用独立的 `default` 作用域。
pub fn seed_model_config_defaults(
    db: &Db,
    defaults: &BTreeMap<String, Value>,
) -> Result<(), StoreError> {
    let updated_at = sdw_domain::time::now_ms();
    db.with_tx(|tx| {
        for (name, value) in defaults {
            let Some(role) = name.strip_prefix("models/") else {
                continue;
            };
            if !MODEL_ROLES.contains(&role) {
                continue;
            }
            sync_model_config_row(tx, role, "default", None, value, updated_at)?;
        }
        Ok(())
    })
}

/// 把升级前已存在的 `config_item(models/*)` 覆盖同步到 SQL 镜像表。
/// 该操作幂等，启动时可安全执行，确保 Agent 查询不会遗漏历史全局/工程配置。
pub fn backfill_model_config(db: &Db) -> Result<(), StoreError> {
    db.with_tx(|tx| {
        let rows = {
            let mut stmt = tx.prepare(
                "SELECT name, scope, project_id, value_json, updated_at \
                 FROM config_item WHERE kind = 'models'",
            )?;
            let mapped = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })?;
            let mut rows = Vec::new();
            for row in mapped {
                rows.push(row?);
            }
            rows
        };

        for (role, scope, project_id, raw, updated_at) in rows {
            if !MODEL_ROLES.contains(&role.as_str()) {
                continue;
            }
            let value: Value = serde_json::from_str(&raw).map_err(json_error)?;
            sync_model_config_row(tx, &role, &scope, project_id, &value, updated_at)?;
        }
        Ok(())
    })
}

pub(crate) fn sync_model_config_row(
    conn: &Connection,
    role: &str,
    scope: &str,
    project_id: Option<String>,
    value: &Value,
    updated_at: i64,
) -> Result<(), StoreError> {
    let row_id = match (&project_id, scope) {
        (Some(project_id), "project") => format!("project:{project_id}:{role}"),
        _ => format!("{scope}:{role}"),
    };
    let provider = optional_string(value, "provider");
    let base_url = optional_string(value, "base_url");
    let model = optional_string(value, "model");
    let key_env =
        optional_string(value, "api_key_env").or_else(|| optional_string(value, "key_env"));
    let enabled = value
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let timeout_secs = value
        .get("timeout_secs")
        .and_then(Value::as_u64)
        .map(|seconds| seconds.min(3600) as i64);
    let options_json = serde_json::to_string(&sanitize_model_options(value))
        .map_err(|error| StoreError::Data(error.to_string()))?;
    conn.execute(
        "INSERT INTO model_config \
         (row_id, role, scope, project_id, provider, base_url, model, key_env, enabled, timeout_secs, options_json, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
         ON CONFLICT(row_id) DO UPDATE SET \
           provider = excluded.provider, \
           base_url = excluded.base_url, \
           model = excluded.model, \
           key_env = excluded.key_env, \
           enabled = excluded.enabled, \
           timeout_secs = excluded.timeout_secs, \
           options_json = excluded.options_json, \
           updated_at = excluded.updated_at",
        params![
            row_id,
            role,
            scope,
            project_id,
            provider,
            base_url,
            model,
            key_env,
            i64::from(enabled),
            timeout_secs,
            options_json,
            updated_at,
        ],
    )?;
    Ok(())
}

impl ConfigRepo for Db {
    fn list(
        &self,
        kind: &str,
        scope: ConfigScope,
        project_id: Option<&ProjectId>,
    ) -> RepoResult<Vec<ConfigItem>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {COLUMNS} FROM config_item \
                 WHERE kind = ?1 AND scope = ?2 AND IFNULL(project_id, '') = IFNULL(?3, '') \
                 ORDER BY name ASC"
            ))?;
            let rows = stmt.query_map(
                params![kind, scope.as_str(), project_binding(project_id)],
                row_to_item,
            )?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
        .map_err(Into::into)
    }

    fn get(&self, key: &ConfigKey) -> RepoResult<Option<ConfigItem>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    &format!(
                        "SELECT {COLUMNS} FROM config_item \
                         WHERE kind = ?1 AND name = ?2 AND scope = ?3 AND IFNULL(project_id, '') = IFNULL(?4, '')"
                    ),
                    params![
                        key.kind,
                        key.name,
                        key.scope.as_str(),
                        project_binding(key.project_id.as_ref())
                    ],
                    row_to_item,
                )
                .optional()?)
        })
        .map_err(Into::into)
    }

    fn upsert(&self, item: &ConfigItem) -> RepoResult<()> {
        self.with_tx(|tx| {
            let value = serde_json::to_string(&item.value)
                .map_err(|e| StoreError::Data(e.to_string()))?;
            let project = project_binding(item.key.project_id.as_ref());

            let existing: Option<String> = tx
                .query_row(
                    "SELECT row_id FROM config_item \
                     WHERE kind = ?1 AND name = ?2 AND scope = ?3 AND IFNULL(project_id, '') = IFNULL(?4, '')",
                    params![
                        item.key.kind,
                        item.key.name,
                        item.key.scope.as_str(),
                        project
                    ],
                    |r| r.get(0),
                )
                .optional()?;

            match existing {
                Some(row_id) => {
                    tx.execute(
                        "UPDATE config_item SET value_json = ?2, revision = ?3, updated_at = ?4 WHERE row_id = ?1",
                        params![row_id, value, item.revision as i64, item.updated_at],
                    )?;
                }
                None => {
                    tx.execute(
                        "INSERT INTO config_item (row_id, kind, name, scope, project_id, value_json, revision, created_at, updated_at) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                        params![
                            Uuid::now_v7().to_string(),
                            item.key.kind,
                            item.key.name,
                            item.key.scope.as_str(),
                            project,
                            value,
                            item.revision as i64,
                            item.created_at,
                            item.updated_at,
                        ],
                    )?;
                }
            }

            tx.execute(
                "INSERT INTO config_version (kind, name, scope, project_id, revision, value_json, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    item.key.kind,
                    item.key.name,
                    item.key.scope.as_str(),
                    project,
                    item.revision as i64,
                    value,
                    item.updated_at,
                ],
            )?;
            sync_model_config(tx, &item.key, &item.value, item.updated_at)?;
            Ok(())
        })
        .map_err(Into::into)
    }

    fn delete(&self, key: &ConfigKey) -> RepoResult<()> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "DELETE FROM config_item \
                 WHERE kind = ?1 AND name = ?2 AND scope = ?3 AND IFNULL(project_id, '') = IFNULL(?4, '')",
                params![
                    key.kind,
                    key.name,
                    key.scope.as_str(),
                    project_binding(key.project_id.as_ref())
                ],
            )?;
            if changed == 0 {
                return Err(StoreError::NotFound(format!("{}/{}", key.kind, key.name)));
            }
            remove_model_config(conn, key)?;
            Ok(())
        })
        .map_err(Into::into)
    }

    fn versions(&self, key: &ConfigKey) -> RepoResult<Vec<ConfigVersion>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT kind, name, scope, project_id, revision, value_json, created_at \
                 FROM config_version \
                 WHERE kind = ?1 AND name = ?2 AND scope = ?3 AND IFNULL(project_id, '') = IFNULL(?4, '') \
                 ORDER BY revision ASC, id ASC",
            )?;
            let rows = stmt.query_map(
                params![
                    key.kind,
                    key.name,
                    key.scope.as_str(),
                    project_binding(key.project_id.as_ref())
                ],
                |row| {
                    let project: Option<String> = row.get(3)?;
                    Ok(ConfigVersion {
                        key: ConfigKey {
                            kind: row.get(0)?,
                            name: row.get(1)?,
                            scope: parse_enum(row.get::<_, String>(2)?, ConfigScope::parse)?,
                            project_id: project.map(parse_id::<ProjectId>).transpose()?,
                        },
                        revision: row.get::<_, i64>(4)? as u64,
                        value: parse_value(row.get(5)?)?,
                        created_at: row.get(6)?,
                    })
                },
            )?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
        .map_err(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::make_project;
    use sdw_app::ports::RepoError;
    use serde_json::json;

    fn key(kind: &str, name: &str) -> ConfigKey {
        ConfigKey::global(kind, name).unwrap()
    }

    fn project_key(kind: &str, name: &str, project_id: ProjectId) -> ConfigKey {
        ConfigKey::project(kind, name, project_id).unwrap()
    }

    #[test]
    fn global_config_roundtrip_and_revision_history() {
        let db = Db::open_in_memory().unwrap();
        let k = key("models", "default");
        let mut item = ConfigItem::new(k.clone(), json!({"id": "a"})).unwrap();
        ConfigRepo::upsert(&db, &item).unwrap();
        assert_eq!(ConfigRepo::get(&db, &k).unwrap().unwrap().revision, 1);

        item.update(json!({"id": "b"})).unwrap();
        ConfigRepo::upsert(&db, &item).unwrap();
        let loaded = ConfigRepo::get(&db, &k).unwrap().unwrap();
        assert_eq!(loaded.revision, 2);
        assert_eq!(loaded.value["id"], "b");

        let versions = ConfigRepo::versions(&db, &k).unwrap();
        assert_eq!(versions.len(), 2);
        assert_eq!(versions[0].value["id"], "a");
        assert_eq!(versions[1].value["id"], "b");
    }

    #[test]
    fn global_and_project_scope_are_separate() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let g = key("routing", "x");
        let pk = project_key("routing", "x", p.id);

        ConfigRepo::upsert(&db, &ConfigItem::new(g.clone(), json!({"v": 1})).unwrap()).unwrap();
        ConfigRepo::upsert(&db, &ConfigItem::new(pk.clone(), json!({"v": 2})).unwrap()).unwrap();

        assert_eq!(ConfigRepo::get(&db, &g).unwrap().unwrap().value["v"], 1);
        assert_eq!(ConfigRepo::get(&db, &pk).unwrap().unwrap().value["v"], 2);
        assert_eq!(
            ConfigRepo::list(&db, "routing", ConfigScope::Global, None)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            ConfigRepo::list(&db, "routing", ConfigScope::Project, Some(&p.id))
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn same_key_updates_instead_of_duplicating() {
        let db = Db::open_in_memory().unwrap();
        let k = key("x", "y");
        ConfigRepo::upsert(&db, &ConfigItem::new(k.clone(), json!({})).unwrap()).unwrap();
        let mut item = ConfigItem::new(k.clone(), json!({"a": 1})).unwrap();
        item.update(json!({"a": 2})).unwrap();
        ConfigRepo::upsert(&db, &item).unwrap();
        let all = ConfigRepo::list(&db, "x", ConfigScope::Global, None).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].value["a"], 2);
    }

    #[test]
    fn delete_is_not_found_when_missing() {
        let db = Db::open_in_memory().unwrap();
        let k = key("x", "y");
        assert!(matches!(
            ConfigRepo::delete(&db, &k).unwrap_err(),
            RepoError::NotFound(_)
        ));
    }

    #[test]
    fn deleting_project_cascades_project_config() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let k = project_key("x", "y", p.id);
        ConfigRepo::upsert(&db, &ConfigItem::new(k.clone(), json!({})).unwrap()).unwrap();
        sdw_app::ports::ProjectRepo::delete(&db, &p.id).unwrap();
        assert!(ConfigRepo::get(&db, &k).unwrap().is_none());
    }

    #[test]
    fn model_config_mirror_tracks_overrides_and_scrubs_secrets() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "model-mirror");
        let global = key("models", "text");
        let project = project_key("models", "text", p.id);
        ConfigRepo::upsert(
            &db,
            &ConfigItem::new(
                global,
                json!({
                    "provider": "ark",
                    "base_url": "https://ark.example/v1",
                    "model": "doubao",
                    "api_key_env": "ARK_API_KEY",
                    "enabled": true,
                    "timeout_secs": 90
                }),
            )
            .unwrap(),
        )
        .unwrap();
        ConfigRepo::upsert(
            &db,
            &ConfigItem::new(
                project.clone(),
                json!({
                    "model": "doubao-pro",
                    "enabled": false,
                    "api_key": "must-not-be-mirrored"
                }),
            )
            .unwrap(),
        )
        .unwrap();

        db.with_conn(|conn| {
            let (model, key_env, enabled, options): (String, Option<String>, i64, String) = conn
                .query_row(
                    "SELECT model, key_env, enabled, options_json FROM model_config \
                     WHERE row_id = 'global:text'",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )?;
            assert_eq!(model, "doubao");
            assert_eq!(key_env.as_deref(), Some("ARK_API_KEY"));
            assert_eq!(enabled, 1);
            let parsed: Value = serde_json::from_str(&options).unwrap();
            assert_eq!(parsed["api_key_env"], "ARK_API_KEY");

            let (project_model, project_enabled, project_options): (String, i64, String) = conn
                .query_row(
                    "SELECT model, enabled, options_json FROM model_config \
                     WHERE row_id = ?1",
                    [format!("project:{}:text", p.id)],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )?;
            assert_eq!(project_model, "doubao-pro");
            assert_eq!(project_enabled, 0);
            assert!(!project_options.contains("must-not-be-mirrored"));
            assert!(!project_options.contains("\"api_key\""));
            Ok(())
        })
        .unwrap();

        ConfigRepo::delete(&db, &project).unwrap();
        let remaining = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT count(*) FROM model_config WHERE scope = 'project'",
                    [],
                    |row| row.get::<_, i64>(0),
                )?)
            })
            .unwrap();
        assert_eq!(remaining, 0);
    }

    #[test]
    fn backfill_model_config_recovers_existing_overrides() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "model-backfill");
        let global = json!({
            "provider": "ark",
            "model": "doubao",
            "api_key_env": "ARK_API_KEY",
            "enabled": true,
            "timeout_secs": 120,
            "api_key": "must-not-leak"
        })
        .to_string();
        let project = json!({
            "model": "doubao-pro",
            "enabled": false
        })
        .to_string();

        db.with_tx(|tx| {
            tx.execute(
                "INSERT INTO config_item \
                 (row_id, kind, name, scope, project_id, value_json, revision, created_at, updated_at) \
                 VALUES ('legacy-global-text', 'models', 'text', 'global', NULL, ?1, 1, 10, 20)",
                [global],
            )?;
            tx.execute(
                "INSERT INTO config_item \
                 (row_id, kind, name, scope, project_id, value_json, revision, created_at, updated_at) \
                 VALUES ('legacy-project-text', 'models', 'text', 'project', ?1, ?2, 1, 10, 30)",
                params![p.id.to_string(), project],
            )?;
            Ok(())
        })
        .unwrap();

        backfill_model_config(&db).unwrap();

        db.with_conn(|conn| {
            let (model, key_env, enabled, options): (String, Option<String>, i64, String) = conn
                .query_row(
                    "SELECT model, key_env, enabled, options_json FROM model_config \
                     WHERE row_id = 'global:text'",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )?;
            assert_eq!(model, "doubao");
            assert_eq!(key_env.as_deref(), Some("ARK_API_KEY"));
            assert_eq!(enabled, 1);
            assert!(!options.contains("must-not-leak"));
            let parsed: Value = serde_json::from_str(&options).unwrap();
            assert_eq!(parsed["api_key_env"], "ARK_API_KEY");

            let (project_model, project_enabled): (String, i64) = conn.query_row(
                "SELECT model, enabled FROM model_config WHERE row_id = ?1",
                [format!("project:{}:text", p.id)],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            assert_eq!(project_model, "doubao-pro");
            assert_eq!(project_enabled, 0);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn schema_version_matches_constant() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(db.schema_version().unwrap(), crate::db::SCHEMA_VERSION);
    }
}
