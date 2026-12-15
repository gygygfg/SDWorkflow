use rusqlite::{params, Row};

use sdw_app::ports::{RepoResult, TimelineRecord, TimelineRepo};
use sdw_domain::ids::{BranchId, ProjectId};
use sdw_domain::timeline::TimelineDoc;

use crate::db::{Db, StoreError};
use crate::repo::parse_id;

fn timeline_from_row(project_id: ProjectId, row: &Row<'_>) -> rusqlite::Result<TimelineRecord> {
    let raw: String = row.get(1)?;
    let doc: TimelineDoc = serde_json::from_str(&raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(TimelineRecord {
        project_id,
        branch_id: parse_id::<BranchId>(row.get(0)?)?,
        doc,
        revision: row.get::<_, i64>(2)? as u64,
        updated_at: row.get(3)?,
    })
}

impl TimelineRepo for Db {
    fn get(
        &self,
        project_id: &ProjectId,
        branch_id: &BranchId,
    ) -> RepoResult<Option<TimelineRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT branch_id, doc_json, revision, updated_at FROM timeline \
                 WHERE project_id = ?1 AND branch_id = ?2",
            )?;
            let mut rows = stmt.query_map(
                params![project_id.to_string(), branch_id.to_string()],
                |row| timeline_from_row(*project_id, row),
            )?;
            Ok(rows.next().transpose()?)
        })
        .map_err(Into::into)
    }

    fn upsert(&self, record: &TimelineRecord) -> RepoResult<()> {
        self.with_conn(|conn| {
            let doc =
                serde_json::to_string(&record.doc).map_err(|e| StoreError::Data(e.to_string()))?;
            conn.execute(
                "INSERT INTO timeline (project_id, branch_id, doc_json, revision, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?5) \
                 ON CONFLICT(project_id, branch_id) DO UPDATE SET \
                   doc_json = excluded.doc_json, \
                   revision = excluded.revision, \
                   updated_at = excluded.updated_at",
                params![
                    record.project_id.to_string(),
                    record.branch_id.to_string(),
                    doc,
                    record.revision as i64,
                    record.updated_at
                ],
            )?;
            Ok(())
        })
        .map_err(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::make_project;
    use sdw_app::ports::BranchRepo;
    use sdw_domain::branch::Branch;
    use sdw_domain::ids::AssetId;

    fn seed_branch(db: &Db, project_id: ProjectId) -> BranchId {
        let branch = Branch::main(project_id).unwrap();
        BranchRepo::insert(db, &branch).unwrap();
        branch.id
    }

    #[test]
    fn get_missing_is_none() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let branch_id = BranchId::new();
        assert!(TimelineRepo::get(&db, &p.id, &branch_id).unwrap().is_none());
    }

    #[test]
    fn upsert_and_read_roundtrip() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let branch_id = seed_branch(&db, p.id);
        let mut doc = TimelineDoc::empty();
        let clip = doc.append_asset(AssetId::new(), "a", 1000).unwrap();
        let record = TimelineRecord {
            project_id: p.id,
            branch_id,
            doc,
            revision: 1,
            updated_at: 123,
        };
        TimelineRepo::upsert(&db, &record).unwrap();
        let loaded = TimelineRepo::get(&db, &p.id, &branch_id).unwrap().unwrap();
        assert_eq!(loaded.revision, 1);
        assert_eq!(loaded.branch_id, branch_id);
        assert_eq!(loaded.doc.tracks[0].clips[0].id, clip);
        assert_eq!(loaded.updated_at, 123);
    }

    #[test]
    fn upsert_updates_existing_row_and_isolates_branches() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let main = seed_branch(&db, p.id);
        let alt = Branch::new(p.id, "alt", false, Some(main), None).unwrap();
        BranchRepo::insert(&db, &alt).unwrap();

        let mut record = TimelineRecord {
            project_id: p.id,
            branch_id: main,
            doc: TimelineDoc::empty(),
            revision: 1,
            updated_at: 1,
        };
        TimelineRepo::upsert(&db, &record).unwrap();
        record.revision = 2;
        record.updated_at = 2;
        record.doc.fps = 60;
        TimelineRepo::upsert(&db, &record).unwrap();

        let other = TimelineRecord {
            project_id: p.id,
            branch_id: alt.id,
            doc: TimelineDoc::empty(),
            revision: 1,
            updated_at: 5,
        };
        TimelineRepo::upsert(&db, &other).unwrap();

        let main_loaded = TimelineRepo::get(&db, &p.id, &main).unwrap().unwrap();
        assert_eq!(main_loaded.revision, 2);
        assert_eq!(main_loaded.doc.fps, 60);
        let alt_loaded = TimelineRepo::get(&db, &p.id, &alt.id).unwrap().unwrap();
        assert_eq!(alt_loaded.revision, 1);
        assert_eq!(alt_loaded.doc.fps, 30);
    }

    #[test]
    fn deleting_project_cascades_timeline() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let branch_id = seed_branch(&db, p.id);
        TimelineRepo::upsert(
            &db,
            &TimelineRecord {
                project_id: p.id,
                branch_id,
                doc: TimelineDoc::empty(),
                revision: 1,
                updated_at: 1,
            },
        )
        .unwrap();
        sdw_app::ports::ProjectRepo::delete(&db, &p.id).unwrap();
        assert!(TimelineRepo::get(&db, &p.id, &branch_id).unwrap().is_none());
    }

    #[test]
    fn deleting_branch_cascades_its_timeline() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let branch_id = seed_branch(&db, p.id);
        TimelineRepo::upsert(
            &db,
            &TimelineRecord {
                project_id: p.id,
                branch_id,
                doc: TimelineDoc::empty(),
                revision: 1,
                updated_at: 1,
            },
        )
        .unwrap();
        db.with_conn(|conn| {
            conn.execute(
                "DELETE FROM branch WHERE id = ?1",
                params![branch_id.to_string()],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(TimelineRepo::get(&db, &p.id, &branch_id).unwrap().is_none());
    }

    #[test]
    fn schema_version_matches_constant() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(db.schema_version().unwrap(), crate::db::SCHEMA_VERSION);
    }
}
