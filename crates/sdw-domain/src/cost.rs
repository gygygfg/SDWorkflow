//! 花费估价与确认决策。
//!
//! 金额只能由价格表/程序计算后以 `CostEstimate` 进入系统；模型和 Agent 工具
//! 都不能传金额。这里只放值对象和规则，不读文件、不碰数据库。

use serde::{Deserialize, Serialize};

use crate::error::DomainError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum CostConfidence {
    /// 价格表里精确匹配到供应商和模型。
    Official,
    /// 价格表里按模型名匹配，供应商不完全一致。
    Estimated,
    /// 价格表里没有，按保守默认价；必须确认，不能静默放行。
    Fallback,
    /// 本地模型/本地处理，不产生费用。
    Free,
}

impl CostConfidence {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Official => "official",
            Self::Estimated => "estimated",
            Self::Fallback => "fallback",
            Self::Free => "free",
        }
    }

    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s {
            "official" => Ok(Self::Official),
            "estimated" => Ok(Self::Estimated),
            "fallback" => Ok(Self::Fallback),
            "free" => Ok(Self::Free),
            other => Err(DomainError::validation(format!("未知估价可信度: {other}"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CostItem {
    pub label: String,
    pub quantity: f64,
    pub unit: String,
    pub unit_price: f64,
    pub subtotal: f64,
}

impl CostItem {
    pub fn new(
        label: impl Into<String>,
        quantity: f64,
        unit: impl Into<String>,
        unit_price: f64,
        subtotal: f64,
    ) -> Self {
        Self {
            label: label.into(),
            quantity: round4(quantity),
            unit: unit.into(),
            unit_price: round4(unit_price),
            subtotal: round4(subtotal),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct CostEstimate {
    pub currency: String,
    pub total: f64,
    pub confidence: CostConfidence,
    pub source: String,
    pub note: Option<String>,
    pub items: Vec<CostItem>,
}

impl CostEstimate {
    pub fn free(label: impl Into<String>) -> Self {
        Self {
            currency: "CNY".into(),
            total: 0.0,
            confidence: CostConfidence::Free,
            source: "local".into(),
            note: None,
            items: vec![CostItem::new(label, 1.0, "本地", 0.0, 0.0)],
        }
    }

    pub fn fallback(label: impl Into<String>, total: f64, note: impl Into<String>) -> Self {
        Self {
            currency: "CNY".into(),
            total: round4(total),
            confidence: CostConfidence::Fallback,
            source: "conservative".into(),
            note: Some(note.into()),
            items: vec![CostItem::new(label, 1.0, "次", total, total)],
        }
    }

    pub fn from_items(
        currency: impl Into<String>,
        confidence: CostConfidence,
        source: impl Into<String>,
        note: Option<String>,
        items: Vec<CostItem>,
    ) -> Self {
        let total = round4(items.iter().map(|item| item.subtotal).sum());
        Self {
            currency: currency.into(),
            total,
            confidence,
            source: source.into(),
            note,
            items,
        }
    }

    /// 免费直接放行；保守默认价一律确认；其余按阈值。
    pub fn needs_confirmation(&self, threshold_cny: f64) -> bool {
        match self.confidence {
            CostConfidence::Free => false,
            CostConfidence::Fallback => true,
            CostConfidence::Official | CostConfidence::Estimated => self.total > threshold_cny,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum CostDecision {
    /// 用户确认花费，继续调用云端。
    Approve,
    /// 用户改用本地；调用方应停止云端请求并提示切换模型。
    UseLocal,
    /// 用户取消，不产生费用。
    Cancel,
}

impl CostDecision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::UseLocal => "use_local",
            Self::Cancel => "cancel",
        }
    }

    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s {
            "approve" => Ok(Self::Approve),
            "use_local" => Ok(Self::UseLocal),
            "cancel" => Ok(Self::Cancel),
            other => Err(DomainError::validation(format!("未知花费决策: {other}"))),
        }
    }
}

pub fn round4(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confidence_and_decision_roundtrip() {
        for value in [
            CostConfidence::Official,
            CostConfidence::Estimated,
            CostConfidence::Fallback,
            CostConfidence::Free,
        ] {
            assert_eq!(CostConfidence::parse(value.as_str()), Ok(value));
        }
        for value in [
            CostDecision::Approve,
            CostDecision::UseLocal,
            CostDecision::Cancel,
        ] {
            assert_eq!(CostDecision::parse(value.as_str()), Ok(value));
            assert_eq!(
                serde_json::to_string(&value).unwrap(),
                format!("\"{}\"", value.as_str())
            );
        }
        assert!(CostDecision::parse("confirm").is_err());
    }

    #[test]
    fn free_never_confirms_and_fallback_always_confirms() {
        assert!(!CostEstimate::free("local").needs_confirmation(0.0));
        assert!(CostEstimate::fallback("unknown", 0.001, "no price").needs_confirmation(100.0));
    }

    #[test]
    fn official_uses_threshold() {
        let estimate = CostEstimate::from_items(
            "CNY",
            CostConfidence::Official,
            "test",
            None,
            vec![CostItem::new("model", 1.0, "次", 0.5, 0.5)],
        );
        assert_eq!(estimate.total, 0.5);
        assert!(!estimate.needs_confirmation(0.5));
        assert!(estimate.needs_confirmation(0.49));
    }

    #[test]
    fn totals_are_rounded() {
        let estimate = CostEstimate::from_items(
            "CNY",
            CostConfidence::Official,
            "test",
            None,
            vec![
                CostItem::new("a", 1.0, "次", 0.00006, 0.00006),
                CostItem::new("b", 1.0, "次", 0.00006, 0.00006),
            ],
        );
        assert_eq!(estimate.total, 0.0002);
    }
}
