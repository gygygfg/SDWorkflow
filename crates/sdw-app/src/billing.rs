//! 供应商账单与程序用量对账。
//!
//! 账单只由用户导入，金额不参与花费确认/预算；对账结果只读展示。

use std::sync::Arc;

use sdw_domain::bill::CostBill;
use sdw_domain::ids::CostBillId;

use crate::error::AppError;
use crate::page::{clamp_limit, finish, Page};
use crate::ports::{BillRepo, CostLedger};

pub struct NewBill {
    pub provider: String,
    pub model: Option<String>,
    pub currency: String,
    pub period_start: i64,
    pub period_end: i64,
    pub total: f64,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BillReconcileRow {
    pub bill: CostBill,
    pub usage_actual: f64,
    pub usage_estimated: f64,
    pub calls: u64,
    /// 账单金额 - 程序记录的实际用量；正数表示账单更高。
    pub diff: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BillReconcile {
    pub currency: String,
    pub since: i64,
    pub until: i64,
    pub bills_total: f64,
    pub usage_actual: f64,
    pub usage_estimated: f64,
    pub diff: f64,
    pub bills: Vec<BillReconcileRow>,
}

pub struct BillingService {
    bills: Arc<dyn BillRepo>,
    ledger: Arc<dyn CostLedger>,
}

impl BillingService {
    pub fn new(bills: Arc<dyn BillRepo>, ledger: Arc<dyn CostLedger>) -> Self {
        Self { bills, ledger }
    }

    pub fn create(&self, input: NewBill) -> Result<CostBill, AppError> {
        let bill = CostBill::new(
            CostBillId::new(),
            input.provider,
            input.model,
            input.currency,
            input.period_start,
            input.period_end,
            input.total,
            input.note,
        )?;
        self.bills.insert(&bill)?;
        Ok(bill)
    }

    pub fn list(&self, limit: usize, cursor: Option<&str>) -> Result<Page<CostBill>, AppError> {
        let limit = clamp_limit(limit);
        let items = self.bills.list(limit + 1, cursor)?;
        Ok(finish(items, limit, |bill| bill.id.to_string()))
    }

    pub fn delete(&self, id: CostBillId) -> Result<bool, AppError> {
        Ok(self.bills.delete(&id)?)
    }

    /// 对比窗口内导入的账单与 `cost_usage` 实际金额。
    pub fn reconcile(
        &self,
        currency: &str,
        days: u32,
        now_ms: i64,
    ) -> Result<BillReconcile, AppError> {
        let currency = currency.trim().to_ascii_uppercase();
        let days = days.clamp(1, 366);
        let since = now_ms - days as i64 * 86_400_000;
        let bills = self.bills.list_between(&currency, since, now_ms, 200)?;
        let mut rows = Vec::with_capacity(bills.len());
        let mut bills_total = 0.0;
        let mut usage_actual = 0.0;
        let mut usage_estimated = 0.0;
        for bill in bills {
            let summaries =
                self.ledger
                    .summary_between(&currency, bill.period_start, bill.period_end)?;
            let mut actual = 0.0;
            let mut estimated = 0.0;
            let mut calls = 0u64;
            for summary in summaries {
                if !summary.provider.eq_ignore_ascii_case(&bill.provider) {
                    continue;
                }
                if bill
                    .model
                    .as_ref()
                    .is_some_and(|model| !summary.model.eq_ignore_ascii_case(model))
                {
                    continue;
                }
                actual += summary.actual_total;
                estimated += summary.estimated_total;
                calls += summary.calls;
            }
            bills_total += bill.total;
            usage_actual += actual;
            usage_estimated += estimated;
            rows.push(BillReconcileRow {
                diff: sdw_domain::cost::round4(bill.total - actual),
                bill,
                usage_actual: sdw_domain::cost::round4(actual),
                usage_estimated: sdw_domain::cost::round4(estimated),
                calls,
            });
        }
        Ok(BillReconcile {
            currency,
            since,
            until: now_ms,
            bills_total: sdw_domain::cost::round4(bills_total),
            usage_actual: sdw_domain::cost::round4(usage_actual),
            usage_estimated: sdw_domain::cost::round4(usage_estimated),
            diff: sdw_domain::cost::round4(bills_total - usage_actual),
            bills: rows,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::ports::{CostSummary, RepoResult};

    #[derive(Default)]
    struct Bills {
        rows: Mutex<Vec<CostBill>>,
    }

    impl BillRepo for Bills {
        fn insert(&self, bill: &CostBill) -> RepoResult<()> {
            self.rows.lock().unwrap().push(bill.clone());
            Ok(())
        }
        fn list(&self, limit: usize, _after: Option<&str>) -> RepoResult<Vec<CostBill>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .take(limit)
                .cloned()
                .collect())
        }
        fn list_between(
            &self,
            currency: &str,
            since_ms: i64,
            until_ms: i64,
            limit: usize,
        ) -> RepoResult<Vec<CostBill>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .filter(|bill| {
                    bill.currency == currency
                        && bill.period_end >= since_ms
                        && bill.period_start <= until_ms
                })
                .take(limit)
                .cloned()
                .collect())
        }
        fn delete(&self, id: &CostBillId) -> RepoResult<bool> {
            let mut rows = self.rows.lock().unwrap();
            let before = rows.len();
            rows.retain(|bill| bill.id != *id);
            Ok(rows.len() != before)
        }
    }

    struct Ledger {
        rows: Vec<(&'static str, &'static str, f64, f64, u64)>,
    }

    impl CostLedger for Ledger {
        fn record(&self, _usage: &crate::ports::CostUsage) -> RepoResult<()> {
            Ok(())
        }
        fn month_total(&self, _currency: &str) -> RepoResult<f64> {
            Ok(0.0)
        }
        fn summary_between(
            &self,
            _currency: &str,
            _since_ms: i64,
            _until_ms: i64,
        ) -> RepoResult<Vec<CostSummary>> {
            Ok(self
                .rows
                .iter()
                .map(|(provider, model, estimated, actual, calls)| CostSummary {
                    provider: provider.to_string(),
                    model: model.to_string(),
                    kind: "text".into(),
                    calls: *calls,
                    estimated_total: *estimated,
                    actual_total: *actual,
                    unsettled_calls: 0,
                    prompt_tokens: 0,
                    completion_tokens: 0,
                    media_seconds: 0.0,
                    characters: 0,
                })
                .collect())
        }
    }

    fn service() -> (BillingService, Arc<Bills>) {
        let bills = Arc::new(Bills::default());
        let ledger = Arc::new(Ledger {
            rows: vec![("deepseek", "deepseek-chat", 5.0, 4.0, 3)],
        });
        (BillingService::new(bills.clone(), ledger), bills)
    }

    fn new_bill(total: f64) -> NewBill {
        NewBill {
            provider: "deepseek".into(),
            model: Some("deepseek-chat".into()),
            currency: "cny".into(),
            period_start: 1_000,
            period_end: 2_000,
            total,
            note: None,
        }
    }

    #[test]
    fn create_list_delete_are_roundtripped() {
        let (service, _bills) = service();
        let bill = service.create(new_bill(10.0)).unwrap();
        assert_eq!(bill.currency, "CNY");
        let page = service.list(10, None).unwrap();
        assert_eq!(page.items.len(), 1);
        assert!(service.delete(bill.id).unwrap());
        assert!(!service.delete(bill.id).unwrap());
    }

    #[test]
    fn reconcile_matches_provider_and_model() {
        let (service, _bills) = service();
        service.create(new_bill(10.0)).unwrap();
        let result = service.reconcile("CNY", 30, 2_000).unwrap();
        assert_eq!(result.bills.len(), 1);
        let row = &result.bills[0];
        assert_eq!(row.usage_actual, 4.0);
        assert_eq!(row.usage_estimated, 5.0);
        assert_eq!(row.calls, 3);
        assert_eq!(row.diff, 6.0);
        assert_eq!(result.diff, 6.0);
    }

    #[test]
    fn reconcile_ignores_other_models_and_missing_bills() {
        let (service, _bills) = service();
        let mut bill = new_bill(10.0);
        bill.model = Some("other-model".into());
        service.create(bill).unwrap();
        let result = service.reconcile("CNY", 30, 2_000).unwrap();
        assert_eq!(result.bills[0].usage_actual, 0.0);
        assert_eq!(result.bills[0].calls, 0);

        let empty = service.reconcile("USD", 30, 2_000).unwrap();
        assert!(empty.bills.is_empty());
        assert_eq!(empty.diff, 0.0);
    }
}
