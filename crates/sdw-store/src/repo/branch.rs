use rusqlite::{params, Row};

use sdw_app::ports::{BranchRepo, RepoError, RepoResult};
use sdw_domain::branch::Branch;
use sdw_domain::ids::{BranchId, ProjectId};

use crate::db::Db;
use crate::repo::parse_id;

fn branch_from_row(row: &Row<'_>) -> rusqlite::Result<Branch> {
    let parent: Option<String> = row.get(4)?;
    Ok(Branch {
        id: parse_id::<BranchId>(row.get(0)?)?,
        project_id: parse_id::<ProjectId>(row.get(1)?)?,
        name: row.get(2)?,
        is_current: row.get::<_, i64>(3)? != 0,
        parent_branch_id: parent.map(parse_id::<BranchId>).transpose()?,
        color: row.get(5)?,
        revision: row.get(6)?,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

const COLUMNS: &str =
    "id, project_id, name, is_current, parent_branch_id, color, revision, created_at, updated_at";

impl BranchRepo for Db {
    fn list(&self, project_id: &ProjectId) -> RepoResult<Vec<Branch>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {COLUMNS} FROM branch WHERE project_id = ?1 \
                 ORDER BY is_current DESC, created_at ASC, id ASC"
            ))?;
            let rows = stmt.query_map(params![project_id.to_string()], branch_from_row)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
        .map_err(Into::into)
    }

    fn get(&self, project_id: &ProjectId, id: &BranchId) -> RepoResult<Option<Branch>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {COLUMNS} FROM branch WHERE project_id = ?1 AND id = ?2"
            ))?;
            let mut rows = stmt
                .query_map(params![project_id.to_string(), id.to_string()], |row| {
                    branch_from_row(row)
                })?;
            Ok(rows.next().transpose()?)
        })
        .map_err(Into::into)
    }

    fn current(&self, project_id: &ProjectId) -> RepoResult<Option<Branch>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {COLUMNS} FROM branch WHERE project_id = ?1 AND is_current = 1"
            ))?;
            let mut rows = stmt.query_map(params![project_id.to_string()], branch_from_row)?;
            Ok(rows.next().transpose()?)
        })
        .map_err(Into::into)
    }

    fn insert(&self, branch: &Branch) -> RepoResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO branch (id, project_id, name, is_current, parent_branch_id, color, \
                 revision, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    branch.id.to_string(),
                    branch.project_id.to_string(),
                    branch.name,
                    branch.is_current as i64,
                    branch.parent_branch_id.map(|id| id.to_string()),
                    branch.color,
                    branch.revision,
                    branch.created_at,
                    branch.updated_at
                ],
            )?;
            Ok(())
        })
        .map_err(Into::into)
    }

    fn set_current(
        &self,
        project_id: &ProjectId,
        branch_id: &BranchId,
        updated_at: i64,
    ) -> RepoResult<()> {
        self.with_tx(|tx| {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM branch WHERE project_id = ?1 AND id = ?2)",
                params![project_id.to_string(), branch_id.to_string()],
                |row| row.get::<_, i64>(0).map(|value| value != 0),
            )?;
            if !exists {
                return Err(crate::db::StoreError::NotFound(format!("分支 {branch_id}")));
            }
            tx.execute(
                "UPDATE branch SET is_current = 0 \
                 WHERE project_id = ?1 AND is_current = 1 AND id <> ?2",
                params![project_id.to_string(), branch_id.to_string()],
            )?;
            tx.execute(
                "UPDATE branch SET is_current = 1, updated_at = ?3 \
                 WHERE project_id = ?1 AND id = ?2",
                params![project_id.to_string(), branch_id.to_string(), updated_at],
            )?;
            Ok(())
        })
        .map_err(|error| match error {
            crate::db::StoreError::NotFound(message) => RepoError::NotFound(message),
            other => other.into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::make_project;
    use sdw_domain::branch::Branch;

    #[test]
    fn insert_list_and_current_roundtrip() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let main = Branch::main(p.id).unwrap();
        BranchRepo::insert(&db, &main).unwrap();
        let alt = Branch::new(p.id, "alt", false, Some(main.id), Some("#112233".into())).unwrap();
        BranchRepo::insert(&db, &alt).unwrap();

        let list = BranchRepo::list(&db, &p.id).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "main");
        assert!(list[0].is_current);
        assert_eq!(
            BranchRepo::current(&db, &p.id).unwrap().unwrap().id,
            main.id
        );
        assert_eq!(
            BranchRepo::get(&db, &p.id, &alt.id).unwrap().unwrap().color,
            Some("#112233".into())
        );
    }

    #[test]
    fn duplicate_names_conflict_and_set_current_is_atomic() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let main = Branch::main(p.id).unwrap();
        BranchRepo::insert(&db, &main).unwrap();
        let alt = Branch::new(p.id, "alt", false, Some(main.id), None).unwrap();
        BranchRepo::insert(&db, &alt).unwrap();

        let dup = Branch::new(p.id, "main", false, None, None).unwrap();
        assert!(matches!(
            BranchRepo::insert(&db, &dup),
            Err(RepoError::Conflict(_))
        ));

        BranchRepo::set_current(&db, &p.id, &alt.id, 123).unwrap();
        let current = BranchRepo::current(&db, &p.id).unwrap().unwrap();
        assert_eq!(current.id, alt.id);
        assert_eq!(current.updated_at, 123);
        assert!(
            !BranchRepo::get(&db, &p.id, &main.id)
                .unwrap()
                .unwrap()
                .is_current
        );
    }

    #[test]
    fn set_current_rejects_foreign_or_missing_branch() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let other = make_project(&db, "other");
        let main = Branch::main(p.id).unwrap();
        BranchRepo::insert(&db, &main).unwrap();
        let foreign = Branch::main(other.id).unwrap();
        BranchRepo::insert(&db, &foreign).unwrap();

        assert!(matches!(
            BranchRepo::set_current(&db, &p.id, &foreign.id, 1),
            Err(RepoError::NotFound(_))
        ));
        assert!(matches!(
            BranchRepo::set_current(&db, &p.id, &BranchId::new(), 1),
            Err(RepoError::NotFound(_))
        ));
    }

    #[test]
    fn deleting_project_cascades_branches() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        BranchRepo::insert(&db, &Branch::main(p.id).unwrap()).unwrap();
        sdw_app::ports::ProjectRepo::delete(&db, &p.id).unwrap();
        assert!(BranchRepo::list(&db, &p.id).unwrap().is_empty());
    }
}
