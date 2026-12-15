//! 白模场景仓储：每工程一行，revision 乐观并发。

use rusqlite::{params, OptionalExtension};
use sdw_app::ports::{BlockoutRecord, BlockoutRepo, RepoError, RepoResult};
use sdw_domain::ids::ProjectId;

use crate::db::{Db, StoreError};

impl BlockoutRepo for Db {
    fn get(&self, project_id: &ProjectId) -> RepoResult<Option<BlockoutRecord>> {
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT revision, doc, updated_at FROM blockout_scene WHERE project_id = ?1",
                    params![project_id.to_string()],
                    |row| {
                        Ok(BlockoutRecord {
                            revision: row.get(0)?,
                            doc: row.get(1)?,
                            updated_at: row.get(2)?,
                        })
                    },
                )
                .optional()?;
            Ok(row)
        })
        .map_err(RepoError::from)
    }

    fn put(
        &self,
        project_id: &ProjectId,
        expected_revision: i64,
        doc: &str,
        updated_at: i64,
    ) -> RepoResult<BlockoutRecord> {
        let id = project_id.to_string();
        let doc = doc.to_string();
        self.with_tx(|tx| {
            let current: Option<i64> = tx
                .query_row(
                    "SELECT revision FROM blockout_scene WHERE project_id = ?1",
                    params![id],
                    |row| row.get(0),
                )
                .optional()?;
            let revision = match current {
                None => {
                    if expected_revision != 0 {
                        return Err(StoreError::Conflict(format!(
                            "白模不存在，expected_revision 应为 0（收到 {expected_revision}）"
                        )));
                    }
                    tx.execute(
                        "INSERT INTO blockout_scene (project_id, revision, doc, updated_at)
                         VALUES (?1, 1, ?2, ?3)",
                        params![id, doc, updated_at],
                    )?;
                    1
                }
                Some(rev) => {
                    if rev != expected_revision {
                        return Err(StoreError::Conflict(format!(
                            "白模版本冲突：当前 {rev}，请求 {expected_revision}"
                        )));
                    }
                    let next = rev + 1;
                    tx.execute(
                        "UPDATE blockout_scene
                         SET revision = ?2, doc = ?3, updated_at = ?4
                         WHERE project_id = ?1 AND revision = ?5",
                        params![id, next, doc, updated_at, rev],
                    )?;
                    next
                }
            };
            Ok(BlockoutRecord {
                revision,
                doc,
                updated_at,
            })
        })
        .map_err(RepoError::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    #[test]
    fn create_read_and_conflict() {
        let db = Db::open_in_memory().unwrap();
        let project = crate::repo::make_project(&db, "blockout");
        assert!(BlockoutRepo::get(&db, &project.id).unwrap().is_none());

        let created = BlockoutRepo::put(&db, &project.id, 0, r#"{"version":1}"#, 100).unwrap();
        assert_eq!(created.revision, 1);
        let loaded = BlockoutRepo::get(&db, &project.id).unwrap().unwrap();
        assert_eq!(loaded.doc, r#"{"version":1}"#);

        let updated =
            BlockoutRepo::put(&db, &project.id, 1, r#"{"version":1,"objects":[]}"#, 200).unwrap();
        assert_eq!(updated.revision, 2);
        let conflict = BlockoutRepo::put(&db, &project.id, 1, "{}", 300).unwrap_err();
        assert!(matches!(conflict, RepoError::Conflict(_)));

        let bad_create =
            BlockoutRepo::put(&db, &sdw_domain::ids::ProjectId::new(), 3, "{}", 1).unwrap_err();
        assert!(matches!(bad_create, RepoError::Conflict(_)));
    }
}
