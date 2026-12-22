use rusqlite::{params, OptionalExtension};

use sdw_app::ports::{EpisodeRepo, RepoResult};
use sdw_domain::episode::{Episode, EpisodeStatus};
use sdw_domain::ids::{EpisodeId, ProjectId};

use crate::db::Db;
use crate::repo::{parse_enum, parse_id};

const COLUMNS: &str = "id, project_id, number, title, summary, status, created_at, updated_at";

fn row_to_episode(row: &rusqlite::Row<'_>) -> rusqlite::Result<Episode> {
    Ok(Episode {
        id: parse_id::<EpisodeId>(row.get(0)?)?,
        project_id: parse_id::<ProjectId>(row.get(1)?)?,
        number: row.get::<_, i64>(2)? as u32,
        title: row.get(3)?,
        summary: row.get(4)?,
        status: parse_enum(row.get::<_, String>(5)?, EpisodeStatus::parse)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

impl EpisodeRepo for Db {
    fn list(&self, project_id: &ProjectId) -> RepoResult<Vec<Episode>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {COLUMNS} FROM episode WHERE project_id = ?1 ORDER BY number, id"
            ))?;
            let rows = stmt
                .query_map(params![project_id.to_string()], row_to_episode)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .map_err(Into::into)
    }

    fn get(&self, id: &EpisodeId) -> RepoResult<Option<Episode>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    &format!("SELECT {COLUMNS} FROM episode WHERE id = ?1"),
                    params![id.to_string()],
                    row_to_episode,
                )
                .optional()?)
        })
        .map_err(Into::into)
    }

    fn next_number(&self, project_id: &ProjectId) -> RepoResult<u32> {
        self.with_conn(|conn| {
            let next: i64 = conn.query_row(
                "SELECT COALESCE(MAX(number), 0) + 1 FROM episode WHERE project_id = ?1",
                params![project_id.to_string()],
                |row| row.get(0),
            )?;
            Ok(next.clamp(1, i64::from(u32::MAX)) as u32)
        })
        .map_err(Into::into)
    }

    fn insert(&self, episode: &Episode) -> RepoResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO episode \
                 (id, project_id, number, title, summary, status, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    episode.id.to_string(),
                    episode.project_id.to_string(),
                    episode.number as i64,
                    episode.title,
                    episode.summary,
                    episode.status.as_str(),
                    episode.created_at,
                    episode.updated_at,
                ],
            )?;
            Ok(())
        })
        .map_err(Into::into)
    }

    fn update(&self, episode: &Episode) -> RepoResult<()> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE episode SET number = ?2, title = ?3, summary = ?4, status = ?5, \
                 updated_at = ?6 WHERE id = ?1",
                params![
                    episode.id.to_string(),
                    episode.number as i64,
                    episode.title,
                    episode.summary,
                    episode.status.as_str(),
                    episode.updated_at,
                ],
            )?;
            if changed == 0 {
                return Err(crate::db::StoreError::NotFound(format!(
                    "集数 {}",
                    episode.id
                )));
            }
            Ok(())
        })
        .map_err(Into::into)
    }

    fn delete(&self, id: &EpisodeId) -> RepoResult<bool> {
        self.with_conn(|conn| {
            let changed =
                conn.execute("DELETE FROM episode WHERE id = ?1", params![id.to_string()])?;
            Ok(changed > 0)
        })
        .map_err(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::make_project;

    #[test]
    fn episodes_are_project_scoped_and_have_unique_numbers() {
        let db = Db::open_in_memory().unwrap();
        let first = make_project(&db, "episodes-a");
        let second = make_project(&db, "episodes-b");
        assert_eq!(EpisodeRepo::next_number(&db, &first.id).unwrap(), 1);
        let episode = Episode::new(
            EpisodeId::new(),
            first.id,
            1,
            "第一集",
            "开场",
            EpisodeStatus::Planned,
        )
        .unwrap();
        EpisodeRepo::insert(&db, &episode).unwrap();
        assert_eq!(EpisodeRepo::next_number(&db, &first.id).unwrap(), 2);
        assert_eq!(EpisodeRepo::list(&db, &first.id).unwrap().len(), 1);
        assert!(EpisodeRepo::list(&db, &second.id).unwrap().is_empty());

        let duplicate = Episode::new(
            EpisodeId::new(),
            first.id,
            1,
            "重复",
            "",
            EpisodeStatus::Planned,
        )
        .unwrap();
        assert!(matches!(
            EpisodeRepo::insert(&db, &duplicate),
            Err(sdw_app::ports::RepoError::Conflict(_))
        ));

        let mut updated = episode;
        updated
            .apply(
                Some(2),
                Some("第二集".into()),
                None,
                Some(EpisodeStatus::Done),
            )
            .unwrap();
        EpisodeRepo::update(&db, &updated).unwrap();
        let loaded = EpisodeRepo::get(&db, &updated.id).unwrap().unwrap();
        assert_eq!(loaded.number, 2);
        assert_eq!(loaded.status, EpisodeStatus::Done);
        assert!(EpisodeRepo::delete(&db, &updated.id).unwrap());
        assert!(!EpisodeRepo::delete(&db, &updated.id).unwrap());
    }
}
