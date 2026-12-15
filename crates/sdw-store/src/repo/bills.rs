use rusqlite::params;

use sdw_app::ports::{BillRepo, RepoResult};
use sdw_domain::bill::CostBill;
use sdw_domain::ids::CostBillId;

use crate::db::Db;
use crate::repo::parse_id;

impl BillRepo for Db {
    fn insert(&self, bill: &CostBill) -> RepoResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO cost_bill \
                 (id, provider, model, currency, period_start, period_end, total, note, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    bill.id.to_string(),
                    bill.provider,
                    bill.model,
                    bill.currency,
                    bill.period_start,
                    bill.period_end,
                    bill.total,
                    bill.note,
                    bill.created_at
                ],
            )?;
            Ok(())
        })
        .map_err(Into::into)
    }

    fn list(&self, limit: usize, after: Option<&str>) -> RepoResult<Vec<CostBill>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, provider, model, currency, period_start, period_end, total, note, created_at \
                 FROM cost_bill WHERE (?1 IS NULL OR id < ?1) \
                 ORDER BY id DESC LIMIT ?2",
            )?;
            let rows = stmt.query_map(
                params![after.map(str::to_string), limit as i64],
                bill_from_row,
            )?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .map_err(Into::into)
    }

    fn list_between(
        &self,
        currency: &str,
        since_ms: i64,
        until_ms: i64,
        limit: usize,
    ) -> RepoResult<Vec<CostBill>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, provider, model, currency, period_start, period_end, total, note, created_at \
                 FROM cost_bill \
                 WHERE currency = ?1 AND period_end >= ?2 AND period_start <= ?3 \
                 ORDER BY period_start ASC, id ASC LIMIT ?4",
            )?;
            let rows = stmt.query_map(
                params![currency, since_ms, until_ms, limit as i64],
                bill_from_row,
            )?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .map_err(Into::into)
    }

    fn delete(&self, id: &CostBillId) -> RepoResult<bool> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "DELETE FROM cost_bill WHERE id = ?1",
                params![id.to_string()],
            )?;
            Ok(changed > 0)
        })
        .map_err(Into::into)
    }
}

fn bill_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<CostBill> {
    Ok(CostBill {
        id: parse_id(row.get(0)?)?,
        provider: row.get(1)?,
        model: row.get(2)?,
        currency: row.get(3)?,
        period_start: row.get(4)?,
        period_end: row.get(5)?,
        total: row.get(6)?,
        note: row.get(7)?,
        created_at: row.get(8)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bill(provider: &str, currency: &str, start: i64, end: i64) -> CostBill {
        CostBill::new(
            CostBillId::new(),
            provider,
            None,
            currency,
            start,
            end,
            12.5,
            Some("test".into()),
        )
        .unwrap()
    }

    #[test]
    fn crud_and_overlap_query() {
        let db = Db::open_in_memory().unwrap();
        let a = bill("deepseek", "CNY", 1000, 2000);
        let b = bill("ark", "CNY", 1500, 2500);
        let usd = bill("deepseek", "USD", 1000, 2000);
        for item in [&a, &b, &usd] {
            BillRepo::insert(&db, item).unwrap();
        }

        assert_eq!(BillRepo::list(&db, 10, None).unwrap().len(), 3);
        let hits = BillRepo::list_between(&db, "CNY", 1800, 2200, 10).unwrap();
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().any(|bill| bill.provider == "deepseek"));
        assert!(hits.iter().any(|bill| bill.provider == "ark"));
        assert!(BillRepo::list_between(&db, "CNY", 3000, 4000, 10)
            .unwrap()
            .is_empty());

        assert!(BillRepo::delete(&db, &a.id).unwrap());
        assert!(!BillRepo::delete(&db, &a.id).unwrap());
        assert_eq!(BillRepo::list(&db, 10, None).unwrap().len(), 2);
    }

    #[test]
    fn list_is_newest_first_with_cursor() {
        let db = Db::open_in_memory().unwrap();
        let mut ids = Vec::new();
        for index in 0..3 {
            let item = bill(&format!("p{index}"), "CNY", 1000, 2000);
            ids.push(item.id);
            BillRepo::insert(&db, &item).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let first = BillRepo::list(&db, 2, None).unwrap();
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].id, ids[2]);
        let next = BillRepo::list(&db, 2, Some(&first[1].id.to_string())).unwrap();
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].id, ids[0]);
    }
}
