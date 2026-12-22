//! 风格卡 / 特效模板自定义资源仓储。

use rusqlite::{params, OptionalExtension};

use sdw_app::ports::{RepoError, RepoResult, ResourceCardRecord, ResourceCardRepo};
use sdw_domain::ids::ProjectId;
use sdw_domain::library::{ResourceKind, ResourceScope};

use crate::db::Db;
use crate::repo::parse_id;

const COLUMNS: &str = "id, kind, scope, project_id, doc_json, created_at, updated_at";

fn row_to_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<ResourceCardRecord> {
    let kind_raw: String = row.get(1)?;
    let scope_raw: String = row.get(2)?;
    let doc_raw: String = row.get(4)?;
    let kind = ResourceKind::parse(&kind_raw).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(error))
    })?;
    let scope = ResourceScope::parse(&scope_raw).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, Box::new(error))
    })?;
    let doc = serde_json::from_str(&doc_raw).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(error))
    })?;
    let project_id = row
        .get::<_, Option<String>>(3)?
        .map(|raw| parse_id::<ProjectId>(raw))
        .transpose()?;
    Ok(ResourceCardRecord {
        id: row.get(0)?,
        kind,
        scope,
        project_id,
        doc,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

impl ResourceCardRepo for Db {
    fn list(
        &self,
        kind: ResourceKind,
        project_id: Option<&ProjectId>,
        limit: usize,
        after: Option<&str>,
    ) -> RepoResult<Vec<ResourceCardRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {COLUMNS} FROM resource_card \
                 WHERE kind = ?1 \
                   AND ((?2 IS NULL AND scope = 'global' AND project_id IS NULL) \
                        OR (project_id = ?2 AND scope = 'project')) \
                   AND (?3 IS NULL OR id < ?3) \
                 ORDER BY created_at DESC, id DESC LIMIT ?4"
            ))?;
            let rows = stmt
                .query_map(
                    params![
                        kind.as_str(),
                        project_id.map(|id| id.to_string()),
                        after.map(str::to_string),
                        limit as i64
                    ],
                    row_to_record,
                )?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .map_err(RepoError::from)
    }

    fn get(&self, id: &str) -> RepoResult<Option<ResourceCardRecord>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    &format!("SELECT {COLUMNS} FROM resource_card WHERE id = ?1"),
                    params![id],
                    row_to_record,
                )
                .optional()?)
        })
        .map_err(RepoError::from)
    }

    fn insert(&self, record: &ResourceCardRecord) -> RepoResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO resource_card (id, kind, scope, project_id, doc_json, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    record.id,
                    record.kind.as_str(),
                    record.scope.as_str(),
                    record.project_id.map(|id| id.to_string()),
                    serde_json::to_string(&record.doc)
                        .map_err(|e| crate::db::StoreError::Data(e.to_string()))?,
                    record.created_at,
                    record.updated_at,
                ],
            )?;
            Ok(())
        })
        .map_err(RepoError::from)
    }

    fn update(&self, record: &ResourceCardRecord) -> RepoResult<bool> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE resource_card SET doc_json = ?2, updated_at = ?3 WHERE id = ?1",
                params![
                    record.id,
                    serde_json::to_string(&record.doc)
                        .map_err(|e| crate::db::StoreError::Data(e.to_string()))?,
                    record.updated_at,
                ],
            )?;
            Ok(changed > 0)
        })
        .map_err(RepoError::from)
    }

    fn delete(&self, id: &str) -> RepoResult<bool> {
        self.with_conn(|conn| {
            let changed = conn.execute("DELETE FROM resource_card WHERE id = ?1", params![id])?;
            Ok(changed > 0)
        })
        .map_err(RepoError::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_crud_roundtrip() {
        let db = Db::open_in_memory().unwrap();
        let project = crate::repo::make_project(&db, "cards");
        let global = ResourceCardRecord {
            id: "global-style".into(),
            kind: ResourceKind::Style,
            scope: ResourceScope::Global,
            project_id: None,
            doc: serde_json::json!({"name": "全局"}),
            created_at: 1,
            updated_at: 1,
        };
        let local = ResourceCardRecord {
            id: "project-effect".into(),
            kind: ResourceKind::Effect,
            scope: ResourceScope::Project,
            project_id: Some(project.id),
            doc: serde_json::json!({"name": "工程"}),
            created_at: 2,
            updated_at: 2,
        };
        ResourceCardRepo::insert(&db, &global).unwrap();
        ResourceCardRepo::insert(&db, &local).unwrap();
        assert_eq!(
            ResourceCardRepo::list(&db, ResourceKind::Style, None, 10, None)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            ResourceCardRepo::list(&db, ResourceKind::Effect, Some(&project.id), 10, None).unwrap()
                [0]
            .id,
            "project-effect"
        );
        let mut changed = global.clone();
        changed.doc = serde_json::json!({"name": "改名"});
        assert!(ResourceCardRepo::update(&db, &changed).unwrap());
        assert_eq!(
            ResourceCardRepo::get(&db, "global-style")
                .unwrap()
                .unwrap()
                .doc["name"],
            "改名"
        );
        assert!(ResourceCardRepo::delete(&db, "global-style").unwrap());
        assert!(ResourceCardRepo::get(&db, "global-style")
            .unwrap()
            .is_none());
    }
}
