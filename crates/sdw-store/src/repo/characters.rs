//! 角色卡仓储。

use rusqlite::{params, OptionalExtension};
use sdw_app::ports::{CharacterRepo, RepoError, RepoResult};
use sdw_domain::character::CharacterCard;
use sdw_domain::ids::{AssetId, CharacterId, ProjectId};

use crate::db::Db;
use crate::repo::{parse_id, parse_json};

const COLUMNS: &str = "id, scope, project_id, name, appearance, wardrobe, consistency, negative, ref_asset_ids, turnaround_asset_ids, thumbnail_asset_id, created_at, updated_at";

fn row_to_card(row: &rusqlite::Row<'_>) -> rusqlite::Result<CharacterCard> {
    let scope_raw: String = row.get(1)?;
    let scope = sdw_domain::library::ResourceScope::parse(&scope_raw).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(error))
    })?;
    let project_id = row
        .get::<_, Option<String>>(2)?
        .map(|raw| parse_id::<ProjectId>(raw))
        .transpose()?;
    let refs: String = row.get(8)?;
    let turnarounds: String = row.get(9)?;
    let thumbnail = row
        .get::<_, Option<String>>(10)?
        .map(|raw| parse_id::<AssetId>(raw))
        .transpose()?;
    Ok(CharacterCard {
        id: parse_id::<CharacterId>(row.get(0)?)?,
        scope,
        project_id,
        name: row.get(3)?,
        appearance: row.get(4)?,
        wardrobe: row.get(5)?,
        consistency: row.get(6)?,
        negative: row.get(7)?,
        ref_asset_ids: parse_json::<Vec<AssetId>>(refs)?,
        turnaround_asset_ids: parse_json::<Vec<AssetId>>(turnarounds)?,
        thumbnail_asset_id: thumbnail,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
    })
}

impl CharacterRepo for Db {
    fn list(&self, project_id: Option<&ProjectId>) -> RepoResult<Vec<CharacterCard>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {COLUMNS} FROM character_card \
                 WHERE ((?1 IS NULL AND scope = 'global' AND project_id IS NULL) \
                        OR (project_id = ?1 AND scope = 'project')) \
                 ORDER BY created_at, id"
            ))?;
            let rows = stmt
                .query_map(params![project_id.map(|id| id.to_string())], row_to_card)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .map_err(RepoError::from)
    }

    fn get(&self, id: &CharacterId) -> RepoResult<Option<CharacterCard>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    &format!("SELECT {COLUMNS} FROM character_card WHERE id = ?1"),
                    params![id.to_string()],
                    row_to_card,
                )
                .optional()?)
        })
        .map_err(RepoError::from)
    }

    fn insert(&self, card: &CharacterCard) -> RepoResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO character_card (id, scope, project_id, name, appearance, wardrobe, consistency, negative, ref_asset_ids, turnaround_asset_ids, thumbnail_asset_id, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    card.id.to_string(),
                    card.scope.as_str(),
                    card.project_id.map(|id| id.to_string()),
                    card.name,
                    card.appearance,
                    card.wardrobe,
                    card.consistency,
                    card.negative,
                    serde_json::to_string(&card.ref_asset_ids).unwrap_or_else(|_| "[]".into()),
                    serde_json::to_string(&card.turnaround_asset_ids)
                        .unwrap_or_else(|_| "[]".into()),
                    card.thumbnail_asset_id.map(|id| id.to_string()),
                    card.created_at,
                    card.updated_at,
                ],
            )?;
            Ok(())
        })
        .map_err(RepoError::from)
    }

    fn update(&self, card: &CharacterCard) -> RepoResult<()> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE character_card SET name = ?2, appearance = ?3, wardrobe = ?4, consistency = ?5, negative = ?6, ref_asset_ids = ?7, turnaround_asset_ids = ?8, thumbnail_asset_id = ?9, updated_at = ?10 WHERE id = ?1",
                params![
                    card.id.to_string(),
                    card.name,
                    card.appearance,
                    card.wardrobe,
                    card.consistency,
                    card.negative,
                    serde_json::to_string(&card.ref_asset_ids).unwrap_or_else(|_| "[]".into()),
                    serde_json::to_string(&card.turnaround_asset_ids)
                        .unwrap_or_else(|_| "[]".into()),
                    card.thumbnail_asset_id.map(|id| id.to_string()),
                    card.updated_at,
                ],
            )?;
            if changed == 0 {
                return Err(crate::db::StoreError::NotFound(format!("角色 {}", card.id)));
            }
            Ok(())
        })
        .map_err(RepoError::from)
    }

    fn delete(&self, id: &CharacterId) -> RepoResult<()> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "DELETE FROM character_card WHERE id = ?1",
                params![id.to_string()],
            )?;
            if changed == 0 {
                return Err(crate::db::StoreError::NotFound(format!("角色 {id}")));
            }
            Ok(())
        })
        .map_err(RepoError::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdw_domain::character::CharacterInput;

    #[test]
    fn create_list_update_delete() {
        let db = Db::open_in_memory().unwrap();
        let project = crate::repo::make_project(&db, "characters");
        let mut card = CharacterCard::new(
            CharacterId::new(),
            project.id,
            CharacterInput {
                name: "林昭".into(),
                appearance: "黑色风衣".into(),
                ref_asset_ids: vec![AssetId::new()],
                ..Default::default()
            },
            100,
        )
        .unwrap();
        CharacterRepo::insert(&db, &card).unwrap();
        let list = CharacterRepo::list(&db, Some(&project.id)).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "林昭");
        assert_eq!(list[0].ref_asset_ids.len(), 1);

        card.apply(
            CharacterInput {
                name: "林昭（老年）".into(),
                ..Default::default()
            },
            200,
        )
        .unwrap();
        CharacterRepo::update(&db, &card).unwrap();
        let loaded = CharacterRepo::get(&db, &card.id).unwrap().unwrap();
        assert_eq!(loaded.name, "林昭（老年）");
        assert_eq!(loaded.updated_at, 200);

        CharacterRepo::delete(&db, &card.id).unwrap();
        assert!(CharacterRepo::get(&db, &card.id).unwrap().is_none());
        assert!(matches!(
            CharacterRepo::delete(&db, &card.id).unwrap_err(),
            RepoError::NotFound(_)
        ));
    }

    #[test]
    fn duplicate_name_in_project_conflicts() {
        let db = Db::open_in_memory().unwrap();
        let project = crate::repo::make_project(&db, "characters-dup");
        let make = |name: &str| {
            CharacterCard::new(
                CharacterId::new(),
                project.id,
                CharacterInput {
                    name: name.into(),
                    ..Default::default()
                },
                1,
            )
            .unwrap()
        };
        CharacterRepo::insert(&db, &make("同一个")).unwrap();
        let result = CharacterRepo::insert(&db, &make("同一个"));
        assert!(matches!(result, Err(RepoError::Conflict(_))));
    }
}
