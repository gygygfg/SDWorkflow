use rusqlite::params;

use sdw_app::ports::{PackRecord, PackRepo, RepoResult};
use sdw_domain::ids::ProjectId;

use crate::db::Db;
use crate::repo::parse_id;

impl PackRepo for Db {
    fn insert(&self, pack: &PackRecord) -> RepoResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO project_pack (id, project_id, rel_path, size_bytes, sha256, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    pack.id,
                    pack.project_id.to_string(),
                    pack.rel_path,
                    pack.size_bytes as i64,
                    pack.sha256,
                    pack.created_at
                ],
            )?;
            Ok(())
        })
        .map_err(Into::into)
    }

    fn get(&self, id: &str) -> RepoResult<Option<PackRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, project_id, rel_path, size_bytes, sha256, created_at \
                 FROM project_pack WHERE id = ?1",
            )?;
            let mut rows = stmt.query_map(params![id], |row| {
                Ok(PackRecord {
                    id: row.get(0)?,
                    project_id: parse_id::<ProjectId>(row.get(1)?)?,
                    rel_path: row.get(2)?,
                    size_bytes: row.get::<_, i64>(3)? as u64,
                    sha256: row.get(4)?,
                    created_at: row.get(5)?,
                })
            })?;
            Ok(rows.next().transpose()?)
        })
        .map_err(Into::into)
    }

    fn list(&self, project_id: &ProjectId) -> RepoResult<Vec<PackRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, project_id, rel_path, size_bytes, sha256, created_at \
                 FROM project_pack WHERE project_id = ?1 ORDER BY created_at DESC, id DESC",
            )?;
            let rows = stmt.query_map(params![project_id.to_string()], |row| {
                Ok(PackRecord {
                    id: row.get(0)?,
                    project_id: parse_id::<ProjectId>(row.get(1)?)?,
                    rel_path: row.get(2)?,
                    size_bytes: row.get::<_, i64>(3)? as u64,
                    sha256: row.get(4)?,
                    created_at: row.get(5)?,
                })
            })?;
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

    fn pack(project_id: ProjectId, id: &str) -> PackRecord {
        PackRecord {
            id: id.into(),
            project_id,
            rel_path: format!("packs/{id}.zip"),
            size_bytes: 10,
            sha256: "abc".into(),
            created_at: 1,
        }
    }

    #[test]
    fn pack_roundtrip_and_list_order() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        PackRepo::insert(&db, &pack(p.id, "a")).unwrap();
        let mut b = pack(p.id, "b");
        b.created_at = 2;
        PackRepo::insert(&db, &b).unwrap();
        assert_eq!(PackRepo::get(&db, "a").unwrap().unwrap().size_bytes, 10);
        let list = PackRepo::list(&db, &p.id).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, "b");
    }

    #[test]
    fn deleting_project_cascades_packs() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        PackRepo::insert(&db, &pack(p.id, "a")).unwrap();
        sdw_app::ports::ProjectRepo::delete(&db, &p.id).unwrap();
        assert!(PackRepo::get(&db, "a").unwrap().is_none());
    }

    #[test]
    fn schema_version_matches_constant() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(db.schema_version().unwrap(), crate::db::SCHEMA_VERSION);
    }
}
