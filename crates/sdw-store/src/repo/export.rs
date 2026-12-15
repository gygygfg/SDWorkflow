use rusqlite::{params, Row};

use sdw_app::ports::{ExportRecord, ExportRepo, RepoResult};
use sdw_domain::ids::{BranchId, ProjectId};

use crate::db::Db;
use crate::repo::parse_id;

fn export_from_row(row: &Row<'_>) -> rusqlite::Result<ExportRecord> {
    let branch: Option<String> = row.get(6)?;
    Ok(ExportRecord {
        id: row.get(0)?,
        project_id: parse_id::<ProjectId>(row.get(1)?)?,
        branch_id: branch.map(parse_id::<BranchId>).transpose()?,
        rel_path: row.get(2)?,
        size_bytes: row.get::<_, i64>(3)? as u64,
        sha256: row.get(4)?,
        created_at: row.get(5)?,
    })
}

const COLUMNS: &str = "id, project_id, rel_path, size_bytes, sha256, created_at, branch_id";

impl ExportRepo for Db {
    fn insert(&self, export: &ExportRecord) -> RepoResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO project_export (id, project_id, rel_path, size_bytes, sha256, created_at, branch_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    export.id,
                    export.project_id.to_string(),
                    export.rel_path,
                    export.size_bytes as i64,
                    export.sha256,
                    export.created_at,
                    export.branch_id.map(|id| id.to_string())
                ],
            )?;
            Ok(())
        })
        .map_err(Into::into)
    }

    fn get(&self, id: &str) -> RepoResult<Option<ExportRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {COLUMNS} FROM project_export WHERE id = ?1"
            ))?;
            let mut rows = stmt.query_map(params![id], export_from_row)?;
            Ok(rows.next().transpose()?)
        })
        .map_err(Into::into)
    }

    fn list(&self, project_id: &ProjectId) -> RepoResult<Vec<ExportRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {COLUMNS} FROM project_export WHERE project_id = ?1 \
                 ORDER BY created_at DESC, id DESC"
            ))?;
            let rows = stmt.query_map(params![project_id.to_string()], export_from_row)?;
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
    use crate::db::Db;
    use crate::repo::make_project;
    use sdw_app::ports::BranchRepo;
    use sdw_domain::branch::Branch;

    fn export(
        project_id: ProjectId,
        branch_id: Option<BranchId>,
        id: &str,
        created_at: i64,
    ) -> ExportRecord {
        ExportRecord {
            id: id.into(),
            project_id,
            branch_id,
            rel_path: format!("exports/{id}.mp4"),
            size_bytes: 10,
            sha256: "abc".into(),
            created_at,
        }
    }

    #[test]
    fn export_roundtrip_and_order() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let main = Branch::main(p.id).unwrap();
        BranchRepo::insert(&db, &main).unwrap();
        ExportRepo::insert(&db, &export(p.id, Some(main.id), "a", 1)).unwrap();
        ExportRepo::insert(&db, &export(p.id, None, "b", 2)).unwrap();
        let loaded = ExportRepo::get(&db, "a").unwrap().unwrap();
        assert_eq!(loaded.size_bytes, 10);
        assert_eq!(loaded.branch_id, Some(main.id));
        assert_eq!(ExportRepo::get(&db, "b").unwrap().unwrap().branch_id, None);
        let list = ExportRepo::list(&db, &p.id).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, "b");
    }

    #[test]
    fn deleting_project_cascades_exports() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        ExportRepo::insert(&db, &export(p.id, None, "a", 1)).unwrap();
        sdw_app::ports::ProjectRepo::delete(&db, &p.id).unwrap();
        assert!(ExportRepo::get(&db, "a").unwrap().is_none());
    }

    #[test]
    fn deleting_branch_keeps_export_with_null_branch() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let main = Branch::main(p.id).unwrap();
        BranchRepo::insert(&db, &main).unwrap();
        ExportRepo::insert(&db, &export(p.id, Some(main.id), "a", 1)).unwrap();
        db.with_conn(|conn| {
            conn.execute(
                "DELETE FROM branch WHERE id = ?1",
                params![main.id.to_string()],
            )?;
            Ok(())
        })
        .unwrap();
        assert_eq!(ExportRepo::get(&db, "a").unwrap().unwrap().branch_id, None);
    }
}
