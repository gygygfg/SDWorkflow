use rusqlite::{params, OptionalExtension, Row};

use sdw_app::ports::{ProjectRepo, RepoResult};
use sdw_domain::ids::ProjectId;
use sdw_domain::project::{Project, ProjectCreative, ProjectStatus};

use crate::db::Db;
use crate::repo::{parse_enum, parse_id};

const COLUMNS: &str =
    "id, name, status, root_path, creative_json, revision, created_at, updated_at";

fn row_to_project(row: &Row<'_>) -> rusqlite::Result<Project> {
    let creative_json: String = row.get(4)?;
    let creative: ProjectCreative = serde_json::from_str(&creative_json).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(error))
    })?;
    Ok(Project {
        id: parse_id::<ProjectId>(row.get(0)?)?,
        name: row.get(1)?,
        status: parse_enum(row.get::<_, String>(2)?, ProjectStatus::parse)?,
        root_path: row.get(3)?,
        creative,
        revision: row.get::<_, i64>(5)? as u64,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

impl ProjectRepo for Db {
    fn insert(&self, project: &Project) -> RepoResult<()> {
        self.with_conn(|conn| {
            let creative_json = serde_json::to_string(&project.creative)
                .map_err(|error| crate::db::StoreError::Data(error.to_string()))?;
            conn.execute(
                "INSERT INTO project (id, name, status, root_path, creative_json, revision, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    project.id.to_string(),
                    project.name,
                    project.status.as_str(),
                    project.root_path,
                    creative_json,
                    project.revision as i64,
                    project.created_at,
                    project.updated_at,
                ],
            )?;
            Ok(())
        })
        .map_err(Into::into)
    }

    fn list(&self, limit: usize, after: Option<&str>) -> RepoResult<Vec<Project>> {
        self.with_conn(|conn| {
            let mut out = Vec::new();
            match after {
                Some(cursor) => {
                    let mut stmt = conn.prepare(&format!(
                        "SELECT {COLUMNS} FROM project WHERE id > ?1 ORDER BY id ASC LIMIT ?2"
                    ))?;
                    let rows = stmt.query_map(params![cursor, limit as i64], row_to_project)?;
                    for row in rows {
                        out.push(row?);
                    }
                }
                None => {
                    let mut stmt = conn.prepare(&format!(
                        "SELECT {COLUMNS} FROM project ORDER BY id ASC LIMIT ?1"
                    ))?;
                    let rows = stmt.query_map(params![limit as i64], row_to_project)?;
                    for row in rows {
                        out.push(row?);
                    }
                }
            }
            Ok(out)
        })
        .map_err(Into::into)
    }

    fn get(&self, id: &ProjectId) -> RepoResult<Option<Project>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    &format!("SELECT {COLUMNS} FROM project WHERE id = ?1"),
                    params![id.to_string()],
                    row_to_project,
                )
                .optional()?)
        })
        .map_err(Into::into)
    }

    fn update(&self, project: &Project) -> RepoResult<()> {
        self.with_conn(|conn| {
            let creative_json = serde_json::to_string(&project.creative)
                .map_err(|error| crate::db::StoreError::Data(error.to_string()))?;
            let changed = conn.execute(
                "UPDATE project SET name = ?2, status = ?3, root_path = ?4, \
                 creative_json = ?5, revision = ?6, updated_at = ?7 WHERE id = ?1",
                params![
                    project.id.to_string(),
                    project.name,
                    project.status.as_str(),
                    project.root_path,
                    creative_json,
                    project.revision as i64,
                    project.updated_at,
                ],
            )?;
            if changed == 0 {
                return Err(crate::db::StoreError::NotFound(project.id.to_string()));
            }
            Ok(())
        })
        .map_err(Into::into)
    }

    fn delete(&self, id: &ProjectId) -> RepoResult<()> {
        self.with_conn(|conn| {
            let changed =
                conn.execute("DELETE FROM project WHERE id = ?1", params![id.to_string()])?;
            if changed == 0 {
                return Err(crate::db::StoreError::NotFound(id.to_string()));
            }
            Ok(())
        })
        .map_err(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdw_app::ports::RepoError;

    fn project(name: &str) -> Project {
        Project::new(ProjectId::new(), name, "/tmp/project").unwrap()
    }

    #[test]
    fn insert_get_update_delete_roundtrip() {
        let db = Db::open_in_memory().unwrap();
        let mut p = project("甲");
        ProjectRepo::insert(&db, &p).unwrap();

        let loaded = ProjectRepo::get(&db, &p.id).unwrap().unwrap();
        assert_eq!(loaded.name, "甲");
        assert!(loaded.creative.is_empty());

        p.rename("乙").unwrap();
        ProjectRepo::update(&db, &p).unwrap();
        let loaded = ProjectRepo::get(&db, &p.id).unwrap().unwrap();
        assert_eq!(loaded.name, "乙");
        assert_eq!(loaded.revision, 2);

        ProjectRepo::delete(&db, &p.id).unwrap();
        assert!(ProjectRepo::get(&db, &p.id).unwrap().is_none());
    }

    #[test]
    fn duplicate_insert_is_conflict() {
        let db = Db::open_in_memory().unwrap();
        let p = project("甲");
        ProjectRepo::insert(&db, &p).unwrap();
        let err = ProjectRepo::insert(&db, &p).unwrap_err();
        assert!(matches!(err, RepoError::Conflict(_)));
    }

    #[test]
    fn list_is_stable_and_cursor_works() {
        let db = Db::open_in_memory().unwrap();
        let mut ids = Vec::new();
        for i in 0..5 {
            let p = project(&format!("p{i}"));
            ids.push(p.id);
            ProjectRepo::insert(&db, &p).unwrap();
        }
        ids.sort();

        let first = ProjectRepo::list(&db, 2, None).unwrap();
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].id, ids[0]);
        assert_eq!(first[1].id, ids[1]);

        let second = ProjectRepo::list(&db, 2, Some(&first[1].id.to_string())).unwrap();
        assert_eq!(second[0].id, ids[2]);
        assert_eq!(second[1].id, ids[3]);
    }

    #[test]
    fn update_and_delete_missing_are_not_found() {
        let db = Db::open_in_memory().unwrap();
        let p = project("甲");
        assert!(matches!(
            ProjectRepo::update(&db, &p).unwrap_err(),
            RepoError::NotFound(_)
        ));
        assert!(matches!(
            ProjectRepo::delete(&db, &p.id).unwrap_err(),
            RepoError::NotFound(_)
        ));
    }

    #[test]
    fn delete_cascades_to_assets_and_jobs() {
        let db = Db::open_in_memory().unwrap();
        let p = project("甲");
        ProjectRepo::insert(&db, &p).unwrap();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO asset (id, project_id, kind, hash, rel_path, size_bytes, media_state, review_state, quality, created_at, updated_at) \
                 VALUES ('a', ?1, 'image', 'h', 'p', 1, 'ready', 'pending', 'unchecked', 1, 1)",
                params![p.id.to_string()],
            )?;
            conn.execute(
                "INSERT INTO job (id, project_id, kind, state, input_json, attempt, created_at, updated_at) \
                 VALUES ('j', ?1, 'image', 'queued', '{}', 0, 1, 1)",
                params![p.id.to_string()],
            )?;
            Ok(())
        })
        .unwrap();
        ProjectRepo::delete(&db, &p.id).unwrap();
        db.with_conn(|conn| {
            let assets: i64 = conn.query_row("SELECT COUNT(*) FROM asset", [], |r| r.get(0))?;
            let jobs: i64 = conn.query_row("SELECT COUNT(*) FROM job", [], |r| r.get(0))?;
            assert_eq!(assets, 0);
            assert_eq!(jobs, 0);
            Ok(())
        })
        .unwrap();
    }
}
