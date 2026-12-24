use rusqlite::{params, OptionalExtension, Row};

use sdw_app::ports::{AssetFilter, AssetRepo, RepoResult};
use sdw_domain::asset::{Asset, AssetKind, AssetLabel, MediaState, Quality, ReviewState};
use sdw_domain::ids::{AssetId, ProjectId, SlotId};

use crate::db::Db;
use crate::repo::{parse_enum, parse_id};

const COLUMNS: &str = "id, project_id, slot_id, kind, hash, rel_path, size_bytes, media_state, review_state, quality, created_at, updated_at";

fn row_to_asset(row: &Row<'_>) -> rusqlite::Result<Asset> {
    let slot: Option<String> = row.get(2)?;
    Ok(Asset {
        id: parse_id::<AssetId>(row.get(0)?)?,
        project_id: parse_id::<ProjectId>(row.get(1)?)?,
        slot_id: slot.map(parse_id::<SlotId>).transpose()?,
        kind: parse_enum(row.get::<_, String>(3)?, AssetKind::parse)?,
        hash: row.get(4)?,
        rel_path: row.get(5)?,
        size_bytes: row.get::<_, i64>(6)? as u64,
        media_state: parse_enum(row.get::<_, String>(7)?, MediaState::parse)?,
        review_state: parse_enum(row.get::<_, String>(8)?, ReviewState::parse)?,
        quality: parse_enum(row.get::<_, String>(9)?, Quality::parse)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
    })
}

impl AssetRepo for Db {
    fn insert(&self, asset: &Asset) -> RepoResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO asset (id, project_id, slot_id, kind, hash, rel_path, size_bytes, media_state, review_state, quality, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    asset.id.to_string(),
                    asset.project_id.to_string(),
                    asset.slot_id.map(|s| s.to_string()),
                    asset.kind.as_str(),
                    asset.hash,
                    asset.rel_path,
                    asset.size_bytes as i64,
                    asset.media_state.as_str(),
                    asset.review_state.as_str(),
                    asset.quality.as_str(),
                    asset.created_at,
                    asset.updated_at,
                ],
            )?;
            Ok(())
        })
        .map_err(Into::into)
    }

    fn list_by_project(
        &self,
        project_id: &ProjectId,
        limit: usize,
        after: Option<&str>,
    ) -> RepoResult<Vec<Asset>> {
        self.with_conn(|conn| {
            let mut out = Vec::new();
            match after {
                Some(cursor) => {
                    let mut stmt = conn.prepare(&format!(
                        "SELECT {COLUMNS} FROM asset WHERE project_id = ?1 AND id > ?2 \
                         AND NOT EXISTS (SELECT 1 FROM asset_label l WHERE l.asset_id = asset.id \
                         AND l.key = 'trash' AND l.removed_at IS NULL) \
                         ORDER BY id ASC LIMIT ?3"
                    ))?;
                    let rows = stmt.query_map(
                        params![project_id.to_string(), cursor, limit as i64],
                        row_to_asset,
                    )?;
                    for row in rows {
                        out.push(row?);
                    }
                }
                None => {
                    let mut stmt = conn.prepare(&format!(
                        "SELECT {COLUMNS} FROM asset WHERE project_id = ?1 \
                         AND NOT EXISTS (SELECT 1 FROM asset_label l WHERE l.asset_id = asset.id \
                         AND l.key = 'trash' AND l.removed_at IS NULL) \
                         ORDER BY id ASC LIMIT ?2"
                    ))?;
                    let rows = stmt
                        .query_map(params![project_id.to_string(), limit as i64], row_to_asset)?;
                    for row in rows {
                        out.push(row?);
                    }
                }
            }
            Ok(out)
        })
        .map_err(Into::into)
    }

    fn search(
        &self,
        project_id: &ProjectId,
        filter: &AssetFilter,
        limit: usize,
        after: Option<&str>,
    ) -> RepoResult<Vec<Asset>> {
        self.with_conn(|conn| {
            let mut sql = format!("SELECT {COLUMNS} FROM asset WHERE project_id = ?1");
            let mut values: Vec<Box<dyn rusqlite::types::ToSql>> =
                vec![Box::new(project_id.to_string())];

            if let Some(query) = filter
                .query
                .as_deref()
                .map(str::trim)
                .filter(|query| !query.is_empty())
            {
                let first = values.len() + 1;
                let second = first + 1;
                sql.push_str(&format!(
                    " AND (lower(rel_path) LIKE ?{first} ESCAPE '\\' OR EXISTS (\
                     SELECT 1 FROM asset_label l WHERE l.asset_id = asset.id \
                     AND l.removed_at IS NULL AND lower(l.value) LIKE ?{second} ESCAPE '\\'))"
                ));
                let pattern = format!("%{}%", escape_like(&query.to_lowercase()));
                values.push(Box::new(pattern.clone()));
                values.push(Box::new(pattern));
            }
            if let Some(kind) = filter.kind {
                let index = values.len() + 1;
                sql.push_str(&format!(" AND kind = ?{index}"));
                values.push(Box::new(kind.as_str().to_string()));
            }
            if let Some(state) = filter.review_state {
                let index = values.len() + 1;
                sql.push_str(&format!(" AND review_state = ?{index}"));
                values.push(Box::new(state.as_str().to_string()));
            }
            if let Some(quality) = filter.quality {
                let index = values.len() + 1;
                sql.push_str(&format!(" AND quality = ?{index}"));
                values.push(Box::new(quality.as_str().to_string()));
            }
            if let Some(state) = filter.media_state {
                let index = values.len() + 1;
                sql.push_str(&format!(" AND media_state = ?{index}"));
                values.push(Box::new(state.as_str().to_string()));
            }
            if filter.trashed == Some(true) {
                sql.push_str(
                    " AND EXISTS (SELECT 1 FROM asset_label l WHERE l.asset_id = asset.id \
                     AND l.key = 'trash' AND l.removed_at IS NULL)",
                );
            } else {
                sql.push_str(
                    " AND NOT EXISTS (SELECT 1 FROM asset_label l WHERE l.asset_id = asset.id \
                     AND l.key = 'trash' AND l.removed_at IS NULL)",
                );
            }
            if let Some(cursor) = after {
                let index = values.len() + 1;
                sql.push_str(&format!(" AND id > ?{index}"));
                values.push(Box::new(cursor.to_string()));
            }
            sql.push_str(&format!(" ORDER BY id ASC LIMIT ?{}", values.len() + 1));
            values.push(Box::new(limit as i64));

            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(
                rusqlite::params_from_iter(values.iter().map(|value| value.as_ref())),
                row_to_asset,
            )?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
        .map_err(Into::into)
    }

    fn get(&self, id: &AssetId) -> RepoResult<Option<Asset>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    &format!("SELECT {COLUMNS} FROM asset WHERE id = ?1"),
                    params![id.to_string()],
                    row_to_asset,
                )
                .optional()?)
        })
        .map_err(Into::into)
    }

    fn list_by_slot(&self, project_id: &ProjectId, slot_id: &SlotId) -> RepoResult<Vec<Asset>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {COLUMNS} FROM asset WHERE project_id = ?1 AND slot_id = ?2 \
                 AND NOT EXISTS (SELECT 1 FROM asset_label l WHERE l.asset_id = asset.id \
                 AND l.key = 'trash' AND l.removed_at IS NULL) \
                 ORDER BY created_at ASC, id ASC LIMIT 200"
            ))?;
            let rows = stmt.query_map(
                params![project_id.to_string(), slot_id.to_string()],
                row_to_asset,
            )?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
        .map_err(Into::into)
    }

    fn find_by_hash(&self, project_id: &ProjectId, hash: &str) -> RepoResult<Option<Asset>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    &format!(
                        "SELECT {COLUMNS} FROM asset WHERE project_id = ?1 AND hash = ?2 ORDER BY created_at ASC, id ASC LIMIT 1"
                    ),
                    params![project_id.to_string(), hash],
                    row_to_asset,
                )
                .optional()?)
        })
        .map_err(Into::into)
    }

    fn labels(&self, asset_id: &AssetId) -> RepoResult<Vec<AssetLabel>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT key, value, source, created_at, removed_at \
                 FROM asset_label WHERE asset_id = ?1 ORDER BY id ASC",
            )?;
            let rows = stmt.query_map(params![asset_id.to_string()], |row| {
                Ok(AssetLabel {
                    key: row.get(0)?,
                    value: row.get(1)?,
                    source: row.get(2)?,
                    created_at: row.get(3)?,
                    removed_at: row.get(4)?,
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

    fn add_label(&self, asset_id: &AssetId, label: &AssetLabel) -> RepoResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO asset_label (asset_id, key, value, source, created_at, removed_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    asset_id.to_string(),
                    label.key,
                    label.value,
                    label.source,
                    label.created_at,
                    label.removed_at
                ],
            )?;
            Ok(())
        })
        .map_err(Into::into)
    }

    fn remove_label(
        &self,
        asset_id: &AssetId,
        key: &str,
        value: &str,
        removed_at: i64,
    ) -> RepoResult<()> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE asset_label SET removed_at = ?4 \
                 WHERE asset_id = ?1 AND key = ?2 AND value = ?3 AND removed_at IS NULL",
                params![asset_id.to_string(), key, value, removed_at],
            )?;
            if changed == 0 {
                return Err(crate::db::StoreError::NotFound(format!(
                    "素材标签 {key}={value}"
                )));
            }
            Ok(())
        })
        .map_err(Into::into)
    }

    fn count_visible(&self) -> RepoResult<u64> {
        self.with_conn(|conn| {
            let count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM asset WHERE NOT EXISTS (\
                 SELECT 1 FROM asset_label l WHERE l.asset_id = asset.id \
                 AND l.key = 'trash' AND l.removed_at IS NULL)",
                [],
                |row| row.get(0),
            )?;
            Ok(count as u64)
        })
        .map_err(Into::into)
    }

    fn delete(&self, asset_id: &AssetId) -> RepoResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "DELETE FROM asset WHERE id = ?1",
                params![asset_id.to_string()],
            )?;
            Ok(())
        })
        .map_err(Into::into)
    }

    fn set_review_state(&self, asset_id: &AssetId, state: ReviewState) -> RepoResult<()> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE asset SET review_state = ?2, updated_at = ?3 WHERE id = ?1",
                params![
                    asset_id.to_string(),
                    state.as_str(),
                    sdw_domain::time::now_ms()
                ],
            )?;
            if changed == 0 {
                return Err(crate::db::StoreError::NotFound(asset_id.to_string()));
            }
            Ok(())
        })
        .map_err(Into::into)
    }
}

/// 转义 LIKE 通配符（`\`、`%`、`_`），配合 `ESCAPE '\\'` 使用。
fn escape_like(query: &str) -> String {
    let mut out = String::with_capacity(query.len());
    for ch in query.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::make_project;
    use sdw_app::ports::RepoError;

    fn asset(project_id: ProjectId, name: &str) -> Asset {
        Asset::new(
            AssetId::new(),
            project_id,
            None,
            AssetKind::Image,
            format!("hash-{name}"),
            format!("assets/{name}.png"),
            10,
        )
        .unwrap()
    }

    #[test]
    fn search_filters_by_name_kind_state_quality_and_cursor() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let other = make_project(&db, "other");
        let mut rows = Vec::new();
        for (name, kind) in [
            ("Cat A", AssetKind::Image),
            ("cat B", AssetKind::Image),
            ("dog", AssetKind::Video),
            ("note", AssetKind::Text),
        ] {
            let mut a = asset(p.id, name);
            a.kind = kind;
            AssetRepo::insert(&db, &a).unwrap();
            rows.push(a);
        }
        let mut foreign = asset(other.id, "cat-other");
        foreign.kind = AssetKind::Image;
        AssetRepo::insert(&db, &foreign).unwrap();

        let by_name = AssetRepo::search(
            &db,
            &p.id,
            &AssetFilter {
                query: Some("CAT".into()),
                ..AssetFilter::default()
            },
            10,
            None,
        )
        .unwrap();
        assert_eq!(by_name.len(), 2);
        assert!(by_name.iter().all(|a| a.project_id == p.id));

        let images = AssetRepo::search(
            &db,
            &p.id,
            &AssetFilter {
                kind: Some(AssetKind::Image),
                ..AssetFilter::default()
            },
            10,
            None,
        )
        .unwrap();
        assert_eq!(images.len(), 2);

        // 通配符按字面量处理，不会把 % 当任意匹配。
        let literal = AssetRepo::search(
            &db,
            &p.id,
            &AssetFilter {
                query: Some("%".into()),
                ..AssetFilter::default()
            },
            10,
            None,
        )
        .unwrap();
        assert!(literal.is_empty());

        // 审阅/质量/媒体状态过滤。
        let first = &rows[0];
        AssetRepo::set_review_state(&db, &first.id, ReviewState::Approved).unwrap();
        let approved = AssetRepo::search(
            &db,
            &p.id,
            &AssetFilter {
                review_state: Some(ReviewState::Approved),
                ..AssetFilter::default()
            },
            10,
            None,
        )
        .unwrap();
        assert_eq!(approved.len(), 1);
        assert_eq!(approved[0].id, first.id);

        let unchecked = AssetRepo::search(
            &db,
            &p.id,
            &AssetFilter {
                quality: Some(Quality::Unchecked),
                ..AssetFilter::default()
            },
            10,
            None,
        )
        .unwrap();
        assert_eq!(unchecked.len(), 4);

        // 回收站：普通列表/搜索默认排除，trashed=true 只看回收站。
        AssetRepo::add_label(
            &db,
            &rows[1].id,
            &AssetLabel::new("trash", "deleted", "user").unwrap(),
        )
        .unwrap();
        let listed = AssetRepo::list_by_project(&db, &p.id, 10, None).unwrap();
        assert_eq!(listed.len(), 3);
        assert!(listed.iter().all(|a| a.id != rows[1].id));
        let visible = AssetRepo::search(&db, &p.id, &AssetFilter::default(), 10, None).unwrap();
        assert_eq!(visible.len(), 3);
        let trashed = AssetRepo::search(
            &db,
            &p.id,
            &AssetFilter {
                trashed: Some(true),
                ..AssetFilter::default()
            },
            10,
            None,
        )
        .unwrap();
        assert_eq!(trashed.len(), 1);
        assert_eq!(trashed[0].id, rows[1].id);

        // 游标分页。
        let page = AssetRepo::search(&db, &p.id, &AssetFilter::default(), 2, None).unwrap();
        assert_eq!(page.len(), 2);
        let rest = AssetRepo::search(
            &db,
            &p.id,
            &AssetFilter::default(),
            2,
            Some(&page[1].id.to_string()),
        )
        .unwrap();
        assert_eq!(rest.len(), 1);
    }

    #[test]
    fn asset_roundtrip_and_cursor() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let mut ids = Vec::new();
        for i in 0..3 {
            let a = asset(p.id, &format!("a{i}"));
            ids.push(a.id);
            AssetRepo::insert(&db, &a).unwrap();
        }
        ids.sort();

        let first = AssetRepo::list_by_project(&db, &p.id, 2, None).unwrap();
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].id, ids[0]);
        let second =
            AssetRepo::list_by_project(&db, &p.id, 2, Some(&first[1].id.to_string())).unwrap();
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].id, ids[2]);

        let loaded = AssetRepo::get(&db, &ids[0]).unwrap().unwrap();
        assert_eq!(loaded.kind, AssetKind::Image);
        assert_eq!(loaded.media_state, MediaState::Ready);
    }

    #[test]
    fn duplicate_hash_is_allowed_but_duplicate_id_is_conflict() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let a = asset(p.id, "same");
        AssetRepo::insert(&db, &a).unwrap();
        let mut b = asset(p.id, "other");
        b.hash = a.hash.clone();
        AssetRepo::insert(&db, &b).unwrap();
        let err = AssetRepo::insert(&db, &a).unwrap_err();
        assert!(matches!(err, RepoError::Conflict(_)));
    }

    #[test]
    fn find_by_hash_is_project_scoped() {
        let db = Db::open_in_memory().unwrap();
        let p1 = make_project(&db, "p1");
        let p2 = make_project(&db, "p2");
        let a = asset(p1.id, "same");
        AssetRepo::insert(&db, &a).unwrap();
        let mut b = asset(p2.id, "same");
        b.hash = a.hash.clone();
        AssetRepo::insert(&db, &b).unwrap();

        let found = AssetRepo::find_by_hash(&db, &p1.id, &a.hash)
            .unwrap()
            .unwrap();
        assert_eq!(found.id, a.id);
        assert!(AssetRepo::find_by_hash(&db, &p1.id, "missing")
            .unwrap()
            .is_none());
    }

    #[test]
    fn labels_are_append_only_and_removal_sets_timestamp() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let a = asset(p.id, "a");
        AssetRepo::insert(&db, &a).unwrap();

        let first = AssetLabel::new("quality", "pass", "autocheck").unwrap();
        AssetRepo::add_label(&db, &a.id, &first).unwrap();
        let labels = AssetRepo::labels(&db, &a.id).unwrap();
        assert_eq!(labels.len(), 1);
        assert!(labels[0].is_active());

        AssetRepo::remove_label(&db, &a.id, "quality", "pass", 123).unwrap();
        let labels = AssetRepo::labels(&db, &a.id).unwrap();
        assert_eq!(labels[0].removed_at, Some(123));
        assert!(matches!(
            AssetRepo::remove_label(&db, &a.id, "quality", "pass", 124).unwrap_err(),
            RepoError::NotFound(_)
        ));
    }

    #[test]
    fn deleting_asset_cascades_labels() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let a = asset(p.id, "a");
        AssetRepo::insert(&db, &a).unwrap();
        AssetRepo::add_label(
            &db,
            &a.id,
            &AssetLabel::new("review", "approved", "user").unwrap(),
        )
        .unwrap();
        db.with_conn(|conn| {
            conn.execute("DELETE FROM asset WHERE id = ?1", params![a.id.to_string()])?;
            Ok(())
        })
        .unwrap();
        assert!(AssetRepo::labels(&db, &a.id).unwrap().is_empty());
    }

    #[test]
    fn asset_for_missing_project_is_rejected() {
        let db = Db::open_in_memory().unwrap();
        let a = asset(ProjectId::new(), "orphan");
        let err = AssetRepo::insert(&db, &a).unwrap_err();
        assert!(matches!(err, RepoError::Conflict(_) | RepoError::Other(_)));
    }

    #[test]
    fn list_by_slot_orders_versions_and_filters_trash() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "versions");
        let slot = SlotId::new();
        let mut first = asset(p.id, "v1");
        first.slot_id = Some(slot);
        first.created_at = 10;
        let mut trashed = asset(p.id, "trashed");
        trashed.slot_id = Some(slot);
        trashed.created_at = 20;
        let mut second = asset(p.id, "v2");
        second.slot_id = Some(slot);
        second.created_at = 30;
        for item in [&first, &trashed, &second] {
            AssetRepo::insert(&db, item).unwrap();
        }
        AssetRepo::add_label(
            &db,
            &trashed.id,
            &AssetLabel::new("trash", "deleted", "user").unwrap(),
        )
        .unwrap();

        let versions = AssetRepo::list_by_slot(&db, &p.id, &slot).unwrap();
        assert_eq!(
            versions.iter().map(|item| item.id).collect::<Vec<_>>(),
            vec![first.id, second.id]
        );
    }
}
