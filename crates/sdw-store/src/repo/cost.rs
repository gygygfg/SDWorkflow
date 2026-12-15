use rusqlite::params;

use sdw_app::ports::{CostLedger, CostSummary, CostUsage, RepoResult, UsageUpdate};

use crate::db::Db;

impl CostLedger for Db {
    fn record(&self, usage: &CostUsage) -> RepoResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO cost_usage \
                 (id, project_id, subject, kind, provider, model, total, currency, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    usage.id,
                    usage.project_id.map(|p| p.to_string()),
                    usage.subject,
                    usage.kind,
                    usage.provider,
                    usage.model,
                    usage.total,
                    usage.currency,
                    usage.created_at
                ],
            )?;
            Ok(())
        })
        .map_err(Into::into)
    }

    fn update_usage(&self, id: &str, update: &UsageUpdate) -> RepoResult<bool> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE cost_usage \
                 SET prompt_tokens = ?2, completion_tokens = ?3, media_seconds = ?4, \
                     characters = ?5, actual_total = ?6, settled = 1 \
                 WHERE id = ?1 AND settled = 0",
                params![
                    id,
                    update.prompt_tokens as i64,
                    update.completion_tokens as i64,
                    update.media_seconds,
                    update.characters as i64,
                    update.actual_total
                ],
            )?;
            Ok(changed > 0)
        })
        .map_err(Into::into)
    }

    fn void_usage(&self, id: &str) -> RepoResult<bool> {
        self.with_conn(|conn| {
            // 只删“预记账但没回写真实用量”的行；已 settle 的不能撤销。
            let changed = conn.execute(
                "DELETE FROM cost_usage WHERE id = ?1 AND settled = 0",
                params![id],
            )?;
            Ok(changed > 0)
        })
        .map_err(Into::into)
    }

    fn month_total(&self, currency: &str) -> RepoResult<f64> {
        self.with_conn(|conn| {
            let total: f64 = conn.query_row(
                "SELECT COALESCE(SUM(total), 0.0) FROM cost_usage \
                 WHERE currency = ?1 \
                   AND created_at >= CAST(strftime('%s', 'now', 'start of month') AS INTEGER) * 1000",
                params![currency],
                |row| row.get(0),
            )?;
            Ok(total)
        })
        .map_err(Into::into)
    }

    fn summary(&self, since_ms: i64) -> RepoResult<Vec<CostSummary>> {
        self.summary_inner(None, since_ms, i64::MAX)
    }

    fn summary_between(
        &self,
        currency: &str,
        since_ms: i64,
        until_ms: i64,
    ) -> RepoResult<Vec<CostSummary>> {
        self.summary_inner(Some(currency), since_ms, until_ms)
    }
}

impl Db {
    fn summary_inner(
        &self,
        currency: Option<&str>,
        since_ms: i64,
        until_ms: i64,
    ) -> RepoResult<Vec<CostSummary>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT provider, model, kind, COUNT(*), \
                        COALESCE(SUM(total), 0.0), \
                        COALESCE(SUM(COALESCE(actual_total, total)), 0.0), \
                        SUM(CASE WHEN settled = 0 THEN 1 ELSE 0 END), \
                        COALESCE(SUM(prompt_tokens), 0), \
                        COALESCE(SUM(completion_tokens), 0), \
                        COALESCE(SUM(media_seconds), 0.0), \
                        COALESCE(SUM(characters), 0) \
                 FROM cost_usage \
                 WHERE created_at >= ?1 AND created_at <= ?3 \
                   AND (?2 IS NULL OR currency = ?2) \
                 GROUP BY provider, model, kind \
                 ORDER BY COALESCE(SUM(total), 0.0) DESC, provider, model, kind",
            )?;
            let rows = stmt.query_map(params![since_ms, currency, until_ms], |row| {
                Ok(CostSummary {
                    provider: row.get(0)?,
                    model: row.get(1)?,
                    kind: row.get(2)?,
                    calls: row.get::<_, i64>(3)? as u64,
                    estimated_total: row.get(4)?,
                    actual_total: row.get(5)?,
                    unsettled_calls: row.get::<_, i64>(6)? as u64,
                    prompt_tokens: row.get::<_, i64>(7)? as u64,
                    completion_tokens: row.get::<_, i64>(8)? as u64,
                    media_seconds: row.get(9)?,
                    characters: row.get::<_, i64>(10)? as u64,
                })
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .map_err(Into::into)
    }
}

#[cfg(test)]
#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::make_project;
    use sdw_domain::ids::ProjectId;
    use sdw_domain::time::now_ms;

    fn usage(project_id: Option<ProjectId>, id: &str, total: f64, created_at: i64) -> CostUsage {
        CostUsage {
            id: id.into(),
            project_id,
            subject: format!("job:{id}"),
            kind: "text".into(),
            provider: "openai_compatible".into(),
            model: "cloud".into(),
            total,
            actual_total: None,
            prompt_tokens: 0,
            completion_tokens: 0,
            media_seconds: 0.0,
            characters: 0,
            currency: "CNY".into(),
            created_at,
        }
    }

    #[test]
    fn void_usage_removes_only_unsettled_rows() {
        let db = Db::open_in_memory().unwrap();
        let now = now_ms();
        CostLedger::record(&db, &usage(None, "pending", 3.0, now)).unwrap();
        CostLedger::record(&db, &usage(None, "done", 2.0, now)).unwrap();
        CostLedger::update_usage(
            &db,
            "done",
            &UsageUpdate {
                prompt_tokens: 10,
                completion_tokens: 5,
                media_seconds: 0.0,
                characters: 0,
                actual_total: Some(2.0),
            },
        )
        .unwrap();

        assert!(CostLedger::void_usage(&db, "pending").unwrap());
        // 已 settle 的行不能撤销，重复撤销返回 false。
        assert!(!CostLedger::void_usage(&db, "done").unwrap());
        assert!(!CostLedger::void_usage(&db, "pending").unwrap());

        let total = CostLedger::month_total(&db, "CNY").unwrap();
        assert_eq!(total, 2.0);
    }

    #[test]
    fn records_and_sums_current_month_only() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let now = now_ms();
        CostLedger::record(&db, &usage(Some(p.id), "a", 1.5, now)).unwrap();
        CostLedger::record(&db, &usage(None, "b", 2.5, now)).unwrap();
        CostLedger::record(&db, &usage(None, "old", 99.0, now - 40 * 86_400_000)).unwrap();
        let mut old_currency = usage(None, "usd", 99.0, now);
        old_currency.currency = "USD".into();
        CostLedger::record(&db, &old_currency).unwrap();

        assert_eq!(CostLedger::month_total(&db, "CNY").unwrap(), 4.0);
        assert_eq!(CostLedger::month_total(&db, "USD").unwrap(), 99.0);
        assert_eq!(CostLedger::month_total(&db, "EUR").unwrap(), 0.0);
    }

    #[test]
    fn deleting_project_keeps_usage_but_clears_project_id() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        CostLedger::record(&db, &usage(Some(p.id), "a", 1.0, now_ms())).unwrap();
        sdw_app::ports::ProjectRepo::delete(&db, &p.id).unwrap();
        db.with_conn(|conn| {
            let project_id: Option<String> = conn.query_row(
                "SELECT project_id FROM cost_usage WHERE id = 'a'",
                [],
                |row| row.get(0),
            )?;
            assert!(project_id.is_none());
            Ok(())
        })
        .unwrap();
        assert_eq!(CostLedger::month_total(&db, "CNY").unwrap(), 1.0);
    }

    #[test]
    fn settles_real_usage_once_and_aggregates() {
        let db = Db::open_in_memory().unwrap();
        let now = now_ms();
        CostLedger::record(&db, &usage(None, "a", 1.0, now)).unwrap();
        CostLedger::record(&db, &usage(None, "b", 2.0, now)).unwrap();

        let update = UsageUpdate {
            prompt_tokens: 1200,
            completion_tokens: 300,
            media_seconds: 0.0,
            characters: 0,
            actual_total: Some(0.4),
        };
        assert!(CostLedger::update_usage(&db, "a", &update).unwrap());
        // 幂等：同一条记录只回写一次。
        assert!(!CostLedger::update_usage(&db, "a", &update).unwrap());
        assert!(!CostLedger::update_usage(&db, "missing", &update).unwrap());

        let rows = CostLedger::summary(&db, now - 1000).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].calls, 2);
        assert_eq!(rows[0].unsettled_calls, 1);
        assert_eq!(rows[0].estimated_total, 3.0);
        // 已回写用真实金额，未回写按估价兜底。
        assert_eq!(rows[0].actual_total, 2.4);
        assert_eq!(rows[0].prompt_tokens, 1200);
        assert_eq!(rows[0].completion_tokens, 300);
        // 时间窗口之外不统计。
        assert!(CostLedger::summary(&db, now + 1000).unwrap().is_empty());
    }

    #[test]
    fn schema_version_matches_constant() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(db.schema_version().unwrap(), crate::db::SCHEMA_VERSION);
    }
}
