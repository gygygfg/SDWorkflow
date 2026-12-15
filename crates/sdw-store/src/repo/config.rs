use rusqlite::{params, OptionalExtension, Row};
use uuid::Uuid;

use sdw_app::ports::{ConfigRepo, RepoResult};
use sdw_domain::config::{ConfigItem, ConfigKey, ConfigScope, ConfigVersion};
use sdw_domain::ids::ProjectId;

use crate::db::{Db, StoreError};
use crate::repo::{parse_enum, parse_id};

const COLUMNS: &str = "kind, name, scope, project_id, value_json, revision, created_at, updated_at";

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
    fn schema_version_matches_constant() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(db.schema_version().unwrap(), crate::db::SCHEMA_VERSION);
    }
}
