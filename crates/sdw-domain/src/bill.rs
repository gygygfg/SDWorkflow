//! 供应商账单：用户导入的刊例/结算金额，用于和程序记录的用量对账。
//!
//! 金额只来自用户导入的账单文件，不参与花费确认/预算；对账结果只读展示。

use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ids::CostBillId;
use crate::time::now_ms;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CostBill {
    pub id: CostBillId,
    pub provider: String,
    /// 可选；为空表示这张账单覆盖该 provider 的全部模型。
    pub model: Option<String>,
    pub currency: String,
    pub period_start: i64,
    pub period_end: i64,
    pub total: f64,
    pub note: Option<String>,
    pub created_at: i64,
}

impl CostBill {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: CostBillId,
        provider: impl Into<String>,
        model: Option<String>,
        currency: impl Into<String>,
        period_start: i64,
        period_end: i64,
        total: f64,
        note: Option<String>,
    ) -> Result<Self, DomainError> {
        let provider = provider.into().trim().to_string();
        if provider.is_empty() || provider.chars().count() > 120 {
            return Err(DomainError::validation(
                "账单 provider 不能为空且不超过 120 字",
            ));
        }
        let currency = currency.into().trim().to_ascii_uppercase();
        if currency.is_empty() || currency.chars().count() > 8 {
            return Err(DomainError::validation("账单币种不能为空且不超过 8 字符"));
        }
        let model = model
            .map(|model| model.trim().to_string())
            .filter(|model| !model.is_empty());
        if model
            .as_ref()
            .is_some_and(|model| model.chars().count() > 120)
        {
            return Err(DomainError::validation("账单 model 不能超过 120 字"));
        }
        if period_start <= 0 || period_end <= 0 {
            return Err(DomainError::validation("账单周期必须是有效的毫秒时间戳"));
        }
        if period_end < period_start {
            return Err(DomainError::validation("账单周期结束不能早于开始"));
        }
        if !total.is_finite() || total < 0.0 {
            return Err(DomainError::validation("账单金额必须是非负数"));
        }
        let note = note
            .map(|note| note.trim().to_string())
            .filter(|note| !note.is_empty());
        if note.as_ref().is_some_and(|note| note.chars().count() > 500) {
            return Err(DomainError::validation("账单备注不能超过 500 字"));
        }
        Ok(Self {
            id,
            provider,
            model,
            currency,
            period_start,
            period_end,
            total: crate::cost::round4(total),
            note,
            created_at: now_ms(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bill() -> Result<CostBill, DomainError> {
        CostBill::new(
            CostBillId::new(),
            "deepseek",
            Some("deepseek-chat".into()),
            "cny",
            1_000,
            2_000,
            12.34567,
            Some("2026-12".into()),
        )
    }

    #[test]
    fn normalizes_provider_currency_and_amount() {
        let bill = bill().unwrap();
        assert_eq!(bill.currency, "CNY");
        assert_eq!(bill.total, 12.3457);
        assert_eq!(bill.model.as_deref(), Some("deepseek-chat"));
    }

    #[test]
    fn rejects_invalid_fields() {
        let id = CostBillId::new();
        assert!(CostBill::new(id, "", None, "CNY", 1, 2, 1.0, None).is_err());
        assert!(CostBill::new(id, "p", None, "CNY", 2, 1, 1.0, None).is_err());
        assert!(CostBill::new(id, "p", None, "CNY", 1, 2, -1.0, None).is_err());
        assert!(CostBill::new(id, "p", None, "CNY", 1, 2, f64::NAN, None).is_err());
        assert!(CostBill::new(id, "p", None, "CNY", 0, 2, 1.0, None).is_err());
    }
}
