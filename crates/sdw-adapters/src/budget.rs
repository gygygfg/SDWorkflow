//! 预算配置：`config/budget.yaml`。
//!
//! 预算是程序侧策略，Agent/模型不能传；这里只解析文件。

use std::path::PathBuf;

use serde::Deserialize;

use sdw_app::cost::BudgetPolicy;

const EMBEDDED_BUDGET: &str = include_str!("../../../config/budget.yaml");

#[derive(Debug, Clone, Deserialize, Default)]
struct BudgetFile {
    #[serde(default)]
    monthly_cap_cny: Option<f64>,
    #[serde(default)]
    per_job_max_cny: Option<f64>,
}

pub fn load_budget() -> BudgetPolicy {
    let path = std::env::var("SDW_BUDGET")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("config/budget.yaml"));
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(policy) = parse_budget(&text) {
            return policy;
        }
    }
    parse_budget(EMBEDDED_BUDGET).unwrap_or_default()
}

pub fn parse_budget(text: &str) -> Result<BudgetPolicy, String> {
    let file: BudgetFile =
        serde_yaml::from_str(text).map_err(|e| format!("预算配置解析失败: {e}"))?;
    Ok(BudgetPolicy::new(
        file.monthly_cap_cny.unwrap_or(200.0),
        file.per_job_max_cny.unwrap_or(20.0),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_budget_is_sane() {
        let policy = load_budget();
        assert_eq!(policy.monthly_cap_cny, 200.0);
        assert_eq!(policy.per_job_max_cny, 20.0);
    }

    #[test]
    fn custom_budget_and_unlimited_values() {
        let policy = parse_budget("monthly_cap_cny: 50\nper_job_max_cny: -1\n").unwrap();
        assert_eq!(policy.monthly_cap_cny, 50.0);
        assert_eq!(policy.per_job_max_cny, 0.0);
        assert!(policy.per_job_cap().is_none());
    }

    #[test]
    fn invalid_budget_is_an_error() {
        assert!(parse_budget("monthly_cap_cny: [").is_err());
    }
}
