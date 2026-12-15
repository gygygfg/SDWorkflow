use serde::{Deserialize, Serialize};

use sdw_domain::cost::{CostConfidence, CostDecision, CostEstimate, CostItem};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CostItemResponse {
    pub label: String,
    pub quantity: f64,
    pub unit: String,
    pub unit_price: f64,
    pub subtotal: f64,
}

impl From<&CostItem> for CostItemResponse {
    fn from(item: &CostItem) -> Self {
        Self {
            label: item.label.clone(),
            quantity: item.quantity,
            unit: item.unit.clone(),
            unit_price: item.unit_price,
            subtotal: item.subtotal,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CostAskResponse {
    pub id: String,
    pub summary: String,
    pub total: f64,
    pub currency: String,
    pub confidence: CostConfidence,
    pub source: String,
    pub note: Option<String>,
    pub items: Vec<CostItemResponse>,
    pub local_available: bool,
    pub local_reason: String,
    pub created_at: i64,
}

impl CostAskResponse {
    pub fn new(
        id: impl Into<String>,
        summary: impl Into<String>,
        estimate: &CostEstimate,
        local_available: bool,
        local_reason: impl Into<String>,
        created_at: i64,
    ) -> Self {
        Self {
            id: id.into(),
            summary: summary.into(),
            total: estimate.total,
            currency: estimate.currency.clone(),
            confidence: estimate.confidence,
            source: estimate.source.clone(),
            note: estimate.note.clone(),
            items: estimate.items.iter().map(CostItemResponse::from).collect(),
            local_available,
            local_reason: local_reason.into(),
            created_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CostDecisionRequest {
    pub decision: CostDecision,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CostDecisionResponse {
    pub accepted: bool,
}

/// 用量/对账查询参数。`days` 默认 30，限制在 1..=366。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct UsageQuery {
    #[serde(default)]
    pub days: Option<u32>,
}

impl UsageQuery {
    pub fn days(&self) -> u32 {
        self.days.unwrap_or(30).clamp(1, 366)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct UsageRowResponse {
    pub provider: String,
    pub model: String,
    pub kind: String,
    pub calls: u64,
    pub estimated_total: f64,
    pub actual_total: f64,
    pub unsettled_calls: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub media_seconds: f64,
    pub characters: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct UsageSummaryResponse {
    pub since: i64,
    pub days: u32,
    pub currency: String,
    pub calls: u64,
    pub estimated_total: f64,
    pub actual_total: f64,
    pub unsettled_calls: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub media_seconds: f64,
    pub characters: u64,
    pub rows: Vec<UsageRowResponse>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CreateBillRequest {
    pub provider: String,
    #[serde(default)]
    pub model: Option<String>,
    pub currency: String,
    pub period_start: i64,
    pub period_end: i64,
    pub total: f64,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CostBillResponse {
    pub id: sdw_domain::ids::CostBillId,
    pub provider: String,
    pub model: Option<String>,
    pub currency: String,
    pub period_start: i64,
    pub period_end: i64,
    pub total: f64,
    pub note: Option<String>,
    pub created_at: i64,
}

impl From<sdw_domain::bill::CostBill> for CostBillResponse {
    fn from(bill: sdw_domain::bill::CostBill) -> Self {
        Self {
            id: bill.id,
            provider: bill.provider,
            model: bill.model,
            currency: bill.currency,
            period_start: bill.period_start,
            period_end: bill.period_end,
            total: bill.total,
            note: bill.note,
            created_at: bill.created_at,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BillsQuery {
    #[serde(default)]
    pub days: Option<u32>,
    #[serde(default)]
    pub currency: Option<String>,
}

impl BillsQuery {
    pub fn days(&self) -> u32 {
        self.days.unwrap_or(30).clamp(1, 366)
    }

    pub fn currency(&self) -> String {
        self.currency
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("CNY")
            .to_ascii_uppercase()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BillReconcileRowResponse {
    pub bill: CostBillResponse,
    pub usage_actual: f64,
    pub usage_estimated: f64,
    pub calls: u64,
    pub diff: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BillReconcileResponse {
    pub currency: String,
    pub since: i64,
    pub until: i64,
    pub bills_total: f64,
    pub usage_actual: f64,
    pub usage_estimated: f64,
    pub diff: f64,
    pub bills: Vec<BillReconcileRowResponse>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BudgetStatusResponse {
    pub currency: String,
    pub monthly_cap: f64,
    pub spent: f64,
    pub remaining: Option<f64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdw_domain::cost::CostConfidence;

    #[test]
    fn ask_response_flattens_estimate() {
        let estimate = CostEstimate::from_items(
            "CNY",
            CostConfidence::Official,
            "test",
            Some("note".into()),
            vec![CostItem::new("model", 1.0, "次", 2.0, 2.0)],
        );
        let response = CostAskResponse::new("cost_1", "测试", &estimate, false, "无本地", 1);
        let json = serde_json::to_value(response).unwrap();
        assert_eq!(json["total"], 2.0);
        assert_eq!(json["confidence"], "official");
        assert_eq!(json["items"][0]["unit"], "次");
        assert_eq!(json["local_available"], false);
    }

    #[test]
    fn decision_wire_names_are_stable() {
        let request: CostDecisionRequest =
            serde_json::from_value(serde_json::json!({"decision": "use_local"})).unwrap();
        assert_eq!(request.decision, CostDecision::UseLocal);
        assert!(serde_json::from_value::<CostDecisionRequest>(
            serde_json::json!({"decision": "confirm"})
        )
        .is_err());
    }
}
