//! 平台账号 / 发布记录 / 作品快照仓储。

use rusqlite::{params, OptionalExtension};
use sdw_app::ports::{PlatformRepo, PlatformSyncFinish, RepoError, RepoResult};
use sdw_domain::ids::{
    AssetId, PlatformAccountId, PlatformSyncRunId, PlatformWorkId, PublishRecordId,
};
use sdw_domain::platform::{
    AccountStatus, PlatformAccount, PlatformSyncRun, PlatformWork, PublishRecord, PublishStatus,
    WorkMetrics,
};

use crate::db::Db;
use crate::repo::{parse_enum, parse_id, parse_json};

const ACCOUNT_COLUMNS: &str =
    "id, platform, display_name, profile_dir, cookie_count, last_login_at, status, created_at, updated_at";
const PUBLISH_COLUMNS: &str = "id, platform, asset_id, title, desc, tags_json, status, remote_id, url, error, job_id, created_at, updated_at";
const WORK_COLUMNS: &str =
    "id, platform, platform_work_id, title, cover_url, url, published_at, metrics_json, synced_at";

fn row_to_account(row: &rusqlite::Row<'_>) -> rusqlite::Result<PlatformAccount> {
    Ok(PlatformAccount {
        id: parse_id::<PlatformAccountId>(row.get(0)?)?,
        platform: row.get(1)?,
        display_name: row.get(2)?,
        profile_dir: row.get(3)?,
        cookie_count: row.get(4)?,
        last_login_at: row.get(5)?,
        status: parse_enum(row.get(6)?, AccountStatus::parse)?,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

fn row_to_publish(row: &rusqlite::Row<'_>) -> rusqlite::Result<PublishRecord> {
    let tags: String = row.get(5)?;
    Ok(PublishRecord {
        id: parse_id::<PublishRecordId>(row.get(0)?)?,
        platform: row.get(1)?,
        asset_id: parse_id::<AssetId>(row.get(2)?)?,
        title: row.get(3)?,
        desc: row.get(4)?,
        tags: parse_json::<Vec<String>>(tags)?,
        status: parse_enum(row.get(6)?, PublishStatus::parse)?,
        remote_id: row.get(7)?,
        url: row.get(8)?,
        error: row.get(9)?,
        job_id: row.get(10)?,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
    })
}

fn row_to_work(row: &rusqlite::Row<'_>) -> rusqlite::Result<PlatformWork> {
    let metrics: String = row.get(7)?;
    Ok(PlatformWork {
        id: parse_id::<PlatformWorkId>(row.get(0)?)?,
        platform: row.get(1)?,
        platform_work_id: row.get(2)?,
        title: row.get(3)?,
        cover_url: row.get(4)?,
        url: row.get(5)?,
        published_at: row.get(6)?,
        metrics: parse_json::<WorkMetrics>(metrics)?,
        synced_at: row.get(8)?,
    })
}

impl PlatformRepo for Db {
    fn list_accounts(&self) -> RepoResult<Vec<PlatformAccount>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {ACCOUNT_COLUMNS} FROM platform_account ORDER BY platform"
            ))?;
            let rows = stmt
                .query_map([], row_to_account)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .map_err(RepoError::from)
    }

    fn get_account(&self, platform: &str) -> RepoResult<Option<PlatformAccount>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    &format!("SELECT {ACCOUNT_COLUMNS} FROM platform_account WHERE platform = ?1"),
                    params![platform],
                    row_to_account,
                )
                .optional()?)
        })
        .map_err(RepoError::from)
    }

    fn upsert_account(&self, account: &PlatformAccount) -> RepoResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO platform_account \
                 (id, platform, display_name, profile_dir, cookie_count, last_login_at, status, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) \
                 ON CONFLICT(platform) DO UPDATE SET \
                   display_name = excluded.display_name, \
                   profile_dir = excluded.profile_dir, \
                   cookie_count = excluded.cookie_count, \
                   last_login_at = excluded.last_login_at, \
                   status = excluded.status, \
                   updated_at = excluded.updated_at",
                params![
                    account.id.to_string(),
                    account.platform,
                    account.display_name,
                    account.profile_dir,
                    account.cookie_count,
                    account.last_login_at,
                    account.status.as_str(),
                    account.created_at,
                    account.updated_at,
                ],
            )?;
            Ok(())
        })
        .map_err(RepoError::from)
    }

    fn insert_publish(&self, record: &PublishRecord) -> RepoResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO publish_record \
                 (id, platform, asset_id, title, desc, tags_json, status, remote_id, url, error, job_id, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    record.id.to_string(),
                    record.platform,
                    record.asset_id.to_string(),
                    record.title,
                    record.desc,
                    serde_json::to_string(&record.tags).unwrap_or_else(|_| "[]".into()),
                    record.status.as_str(),
                    record.remote_id,
                    record.url,
                    record.error,
                    record.job_id,
                    record.created_at,
                    record.updated_at,
                ],
            )?;
            Ok(())
        })
        .map_err(RepoError::from)
    }

    fn update_publish(&self, record: &PublishRecord) -> RepoResult<bool> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE publish_record SET status = ?2, remote_id = ?3, url = ?4, error = ?5, job_id = ?6, updated_at = ?7 WHERE id = ?1",
                params![
                    record.id.to_string(),
                    record.status.as_str(),
                    record.remote_id,
                    record.url,
                    record.error,
                    record.job_id,
                    record.updated_at,
                ],
            )?;
            Ok(changed > 0)
        })
        .map_err(RepoError::from)
    }

    fn get_publish(&self, id: &PublishRecordId) -> RepoResult<Option<PublishRecord>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    &format!("SELECT {PUBLISH_COLUMNS} FROM publish_record WHERE id = ?1"),
                    params![id.to_string()],
                    row_to_publish,
                )
                .optional()?)
        })
        .map_err(RepoError::from)
    }

    fn list_publishes(&self, platform: &str, limit: usize) -> RepoResult<Vec<PublishRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {PUBLISH_COLUMNS} FROM publish_record WHERE platform = ?1 \
                 ORDER BY created_at DESC, id DESC LIMIT ?2"
            ))?;
            let rows = stmt
                .query_map(params![platform, limit as i64], row_to_publish)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .map_err(RepoError::from)
    }

    fn upsert_works(&self, platform: &str, works: &[PlatformWork]) -> RepoResult<usize> {
        self.with_tx(|tx| {
            for work in works {
                tx.execute(
                    "INSERT INTO platform_work \
                     (id, platform, platform_work_id, title, cover_url, url, published_at, metrics_json, synced_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) \
                     ON CONFLICT(platform, platform_work_id) DO UPDATE SET \
                       title = excluded.title, \
                       cover_url = excluded.cover_url, \
                       url = excluded.url, \
                       published_at = excluded.published_at, \
                       metrics_json = excluded.metrics_json, \
                       synced_at = excluded.synced_at",
                    params![
                        work.id.to_string(),
                        platform,
                        work.platform_work_id,
                        work.title,
                        work.cover_url,
                        work.url,
                        work.published_at,
                        serde_json::to_string(&work.metrics).unwrap_or_else(|_| "{}".into()),
                        work.synced_at,
                    ],
                )?;
            }
            Ok(works.len())
        })
        .map_err(RepoError::from)
    }

    fn list_works(&self, platform: &str, limit: usize) -> RepoResult<Vec<PlatformWork>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {WORK_COLUMNS} FROM platform_work WHERE platform = ?1 \
                 ORDER BY published_at IS NULL, published_at DESC, synced_at DESC, id DESC LIMIT ?2"
            ))?;
            let rows = stmt
                .query_map(params![platform, limit as i64], row_to_work)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .map_err(RepoError::from)
    }

    fn insert_sync_run(&self, run: &PlatformSyncRun) -> RepoResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO platform_sync_run \
                 (id, platform, status, source, items, note, error, started_at, finished_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    run.id.to_string(),
                    run.platform,
                    run.status.as_str(),
                    run.source,
                    run.items,
                    run.note,
                    run.error,
                    run.started_at,
                    run.finished_at,
                ],
            )?;
            Ok(())
        })
        .map_err(RepoError::from)
    }

    fn finish_sync_run(
        &self,
        id: &PlatformSyncRunId,
        finish: PlatformSyncFinish<'_>,
    ) -> RepoResult<()> {
        let PlatformSyncFinish {
            status,
            source,
            items,
            note,
            error,
            finished_at,
        } = finish;
        self.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE platform_sync_run SET status = ?2, source = ?3, items = ?4, note = ?5, error = ?6, finished_at = ?7 WHERE id = ?1",
                params![id.to_string(), status, source, items, note, error, finished_at],
            )?;
            if changed == 0 {
                return Err(crate::db::StoreError::NotFound(format!("同步记录 {id}")));
            }
            Ok(())
        })
        .map_err(RepoError::from)
    }

    fn last_synced_at(&self, platform: &str) -> RepoResult<Option<i64>> {
        self.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT MAX(finished_at) FROM platform_sync_run WHERE platform = ?1 AND status = 'ok'",
                params![platform],
                |row| row.get::<_, Option<i64>>(0),
            )?)
        })
        .map_err(RepoError::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdw_domain::platform::{ParsedWork, PlatformWork, SyncStatus};
    use uuid::Uuid;

    fn db() -> Db {
        Db::open_in_memory().unwrap()
    }

    fn account(platform: &str) -> PlatformAccount {
        PlatformAccount::new(
            PlatformAccountId::from_uuid(Uuid::nil()),
            platform,
            "测试账号",
            "/tmp/profile",
        )
        .unwrap()
    }

    #[test]
    fn account_upsert_keeps_one_row_per_platform() {
        let db = db();
        let mut acc = account("douyin");
        db.upsert_account(&acc).unwrap();
        acc.mark_logged_in(4, Some("新名字"));
        db.upsert_account(&acc).unwrap();
        let rows = db.list_accounts().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].status, AccountStatus::LoggedIn);
        assert_eq!(rows[0].cookie_count, 4);
        assert_eq!(rows[0].display_name, "新名字");
    }

    #[test]
    fn publish_insert_and_update_status() {
        let db = db();
        let mut record = PublishRecord::new(
            PublishRecordId::new(),
            "douyin",
            AssetId::new(),
            "标题",
            "简介",
            vec!["标签".into()],
        );
        db.insert_publish(&record).unwrap();
        record.mark_uploading().unwrap();
        assert!(db.update_publish(&record).unwrap());
        record
            .mark_published(Some("123".into()), Some("https://x/123".into()))
            .unwrap();
        assert!(db.update_publish(&record).unwrap());
        let rows = db.list_publishes("douyin", 10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].status, PublishStatus::Published);
        assert_eq!(rows[0].remote_id.as_deref(), Some("123"));
        assert_eq!(rows[0].tags, vec!["标签"]);
    }

    fn work(platform: &str, remote: &str, views: i64) -> PlatformWork {
        let parsed = ParsedWork {
            platform_work_id: remote.into(),
            title: format!("作品 {remote}"),
            cover_url: String::new(),
            url: String::new(),
            published_at: None,
            metrics: WorkMetrics {
                views: Some(views),
                ..Default::default()
            },
        };
        PlatformWork::from_parsed(platform, parsed, 1_000)
    }

    #[test]
    fn works_upsert_updates_metrics_and_keeps_unseen_rows() {
        let db = db();
        db.upsert_works(
            "douyin",
            &[work("douyin", "1", 10), work("douyin", "2", 20)],
        )
        .unwrap();
        assert_eq!(db.list_works("douyin", 10).unwrap().len(), 2);
        db.upsert_works("douyin", &[work("douyin", "2", 99)])
            .unwrap();
        // 平台只返回第一页时，没出现的旧作品不能被误删，只更新这次看到的。
        let rows = db.list_works("douyin", 10).unwrap();
        assert_eq!(rows.len(), 2);
        let updated = rows.iter().find(|row| row.platform_work_id == "2").unwrap();
        assert_eq!(updated.metrics.views, Some(99));
    }

    #[test]
    fn last_synced_at_only_counts_successful_runs() {
        let db = db();
        assert_eq!(db.last_synced_at("douyin").unwrap(), None);
        let run = PlatformSyncRun {
            id: PlatformSyncRunId::new(),
            platform: "douyin".into(),
            status: SyncStatus::Running,
            source: String::new(),
            items: 0,
            note: String::new(),
            error: None,
            started_at: 1,
            finished_at: None,
        };
        db.insert_sync_run(&run).unwrap();
        db.finish_sync_run(
            &run.id,
            PlatformSyncFinish {
                status: "failed",
                source: "",
                items: 0,
                note: "",
                error: Some("boom"),
                finished_at: 2,
            },
        )
        .unwrap();
        assert_eq!(db.last_synced_at("douyin").unwrap(), None);
        db.finish_sync_run(
            &run.id,
            PlatformSyncFinish {
                status: "ok",
                source: "api",
                items: 3,
                note: "",
                error: None,
                finished_at: 5,
            },
        )
        .unwrap();
        assert_eq!(db.last_synced_at("douyin").unwrap(), Some(5));
    }
}
