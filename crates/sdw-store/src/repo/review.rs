use rusqlite::params;

use sdw_app::ports::{RepoResult, ReviewRepo};
use sdw_domain::ids::AssetId;
use sdw_domain::review::{ReviewAction, ReviewNote};

use crate::db::Db;
use crate::repo::{parse_enum, parse_id, parse_json};

impl ReviewRepo for Db {
    fn add_note(&self, note: &ReviewNote) -> RepoResult<()> {
        let parameters_json = note
            .parameters
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|error| sdw_app::ports::RepoError::Other(error.to_string()))?;
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO review_note \
                 (asset_id, action, note, parameters_json, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    note.asset_id.to_string(),
                    note.action.as_str(),
                    note.note,
                    parameters_json,
                    note.created_at
                ],
            )?;
            Ok(())
        })
        .map_err(Into::into)
    }

    fn notes(&self, asset_id: &AssetId) -> RepoResult<Vec<ReviewNote>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT asset_id, action, note, parameters_json, created_at FROM review_note \
                 WHERE asset_id = ?1 ORDER BY id ASC",
            )?;
            let rows = stmt.query_map(params![asset_id.to_string()], |row| {
                let parameters: Option<String> = row.get(3)?;
                Ok(ReviewNote {
                    asset_id: parse_id::<AssetId>(row.get(0)?)?,
                    action: parse_enum(row.get::<_, String>(1)?, ReviewAction::parse)?,
                    note: row.get(2)?,
                    parameters: parameters.map(parse_json).transpose()?,
                    created_at: row.get(4)?,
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
    use sdw_app::ports::{AssetRepo, ProjectRepo};
    use sdw_domain::asset::{Asset, AssetKind};

    fn asset(db: &Db) -> Asset {
        let p = make_project(db, "p");
        let a = Asset::new(
            AssetId::new(),
            p.id,
            None,
            AssetKind::Image,
            "h",
            "a.png",
            1,
        )
        .unwrap();
        AssetRepo::insert(db, &a).unwrap();
        a
    }

    #[test]
    fn notes_are_append_only_and_ordered() {
        let db = Db::open_in_memory().unwrap();
        let a = asset(&db);
        let first = ReviewNote::new(a.id, ReviewAction::Approve, "").unwrap();
        let second = ReviewNote::with_parameters(
            a.id,
            ReviewAction::Rework,
            "重画",
            Some(serde_json::json!({"width": 1280, "fps": 24})),
        )
        .unwrap();
        ReviewRepo::add_note(&db, &first).unwrap();
        ReviewRepo::add_note(&db, &second).unwrap();
        let notes = ReviewRepo::notes(&db, &a.id).unwrap();
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].action, ReviewAction::Approve);
        assert!(notes[0].parameters.is_none());
        assert_eq!(notes[1].note, "重画");
        assert_eq!(notes[1].parameters.as_ref().unwrap()["width"], 1280);
    }

    #[test]
    fn deleting_asset_cascades_notes() {
        let db = Db::open_in_memory().unwrap();
        let a = asset(&db);
        ReviewRepo::add_note(
            &db,
            &ReviewNote::new(a.id, ReviewAction::Approve, "").unwrap(),
        )
        .unwrap();
        ProjectRepo::delete(&db, &a.project_id).unwrap();
        assert!(ReviewRepo::notes(&db, &a.id).unwrap().is_empty());
    }

    #[test]
    fn schema_version_matches_constant() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(db.schema_version().unwrap(), crate::db::SCHEMA_VERSION);
    }
}
