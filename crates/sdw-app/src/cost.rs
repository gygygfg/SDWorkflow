//! 花费网关编排：估价 → 预算/阈值 → 挂起确认 → 记账。
//!
//! 金额只来自注入的 `CostEstimator`（价格表/程序计算）。本层不接受调用方
//! 传入金额，也不提供绕过确认的参数。记账用于月度预算，记录的是程序估价，
//! 属于偏保守的用量上限。

use std::sync::{Arc, Mutex};

use sdw_domain::cost::{CostConfidence, CostDecision, CostEstimate};
use sdw_domain::ids::ProjectId;

use crate::config::ConfigService;
use crate::error::AppError;
use crate::model_executor::is_loopback_url;
use crate::ports::{
    CostAsk, CostEstimator, CostGate, CostLedger, CostSummary, CostUsage, MediaCostInput,
    ModelRoute, UsageStats, UsageUpdate,
};

/// 预算策略。`<= 0` 表示不限制。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BudgetPolicy {
    pub monthly_cap_cny: f64,
    pub per_job_max_cny: f64,
}

impl Default for BudgetPolicy {
    fn default() -> Self {
        Self {
            monthly_cap_cny: 200.0,
            per_job_max_cny: 20.0,
        }
    }
}

impl BudgetPolicy {
    pub fn new(monthly_cap_cny: f64, per_job_max_cny: f64) -> Self {
        Self {
            monthly_cap_cny: if monthly_cap_cny > 0.0 {
                monthly_cap_cny
            } else {
                0.0
            },
            per_job_max_cny: if per_job_max_cny > 0.0 {
                per_job_max_cny
            } else {
                0.0
            },
        }
    }

    pub fn monthly_cap(&self) -> Option<f64> {
        (self.monthly_cap_cny > 0.0).then_some(self.monthly_cap_cny)
    }

    pub fn per_job_cap(&self) -> Option<f64> {
        (self.per_job_max_cny > 0.0).then_some(self.per_job_max_cny)
    }
}

/// 放行凭证：调用完成后用它把真实用量回写到同一条记录。
/// 本地/免费调用没有 `usage_id`，`settle` 是空操作。
#[derive(Debug, Clone, PartialEq)]
pub struct CostTicket {
    route: ModelRoute,
    estimate: CostEstimate,
    usage_id: Option<String>,
    kind: String,
}

impl CostTicket {
    pub fn estimate(&self) -> &CostEstimate {
        &self.estimate
    }

    pub fn usage_id(&self) -> Option<&str> {
        self.usage_id.as_deref()
    }

    pub fn kind(&self) -> &str {
        &self.kind
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BudgetStatus {
    pub currency: String,
    pub monthly_cap: f64,
    pub spent: f64,
    pub remaining: Option<f64>,
}

pub struct CostService {
    estimator: Arc<dyn CostEstimator>,
    gate: Arc<dyn CostGate>,
    ledger: Arc<dyn CostLedger>,
    budget: BudgetPolicy,
    config: Option<Arc<ConfigService>>,
    record_lock: Mutex<()>,
}

impl CostService {
    pub fn new(
        estimator: Arc<dyn CostEstimator>,
        gate: Arc<dyn CostGate>,
        ledger: Arc<dyn CostLedger>,
        budget: BudgetPolicy,
    ) -> Self {
        Self {
            estimator,
            gate,
            ledger,
            budget,
            config: None,
            record_lock: Mutex::new(()),
        }
    }

    /// 让花费确认策略从 `cost/confirmation` 配置实时解析，而不是只在进程启动时固定。
    pub fn with_config(mut self, config: Arc<ConfigService>) -> Self {
        self.config = Some(config);
        self
    }

    fn confirmation_enabled(&self, project_id: Option<ProjectId>) -> bool {
        let Some(config) = &self.config else {
            return true;
        };
        match config.resolve("cost", "confirmation", project_id) {
            Ok(Some(resolved)) => resolved
                .value
                .get("enabled")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true),
            Ok(None) => true,
            Err(error) => {
                eprintln!("读取花费确认配置失败，按默认启用处理: {error}");
                true
            }
        }
    }

    pub fn estimate_text(
        &self,
        route: &ModelRoute,
        prompt_chars: usize,
        max_output_tokens: u64,
    ) -> CostEstimate {
        self.estimator
            .estimate_text(route, prompt_chars, max_output_tokens)
    }

    pub fn estimate_media(&self, route: &ModelRoute, input: MediaCostInput) -> CostEstimate {
        self.estimator.estimate_media(route, input)
    }

    pub fn threshold_cny(&self) -> f64 {
        self.estimator.threshold_cny()
    }

    /// 云端文本调用前的统一门禁。
    pub async fn authorize_text(
        &self,
        route: &ModelRoute,
        summary: impl Into<String>,
        prompt_chars: usize,
        max_output_tokens: u64,
        subject: impl Into<String>,
        project_id: Option<ProjectId>,
    ) -> Result<CostTicket, AppError> {
        let estimate = self.estimate_text(route, prompt_chars, max_output_tokens);
        self.authorize(route, estimate, summary, subject, project_id, "text")
            .await
    }

    /// 云端图片/视频调用前的统一门禁。
    pub async fn authorize_media(
        &self,
        route: &ModelRoute,
        input: MediaCostInput,
        summary: impl Into<String>,
        subject: impl Into<String>,
        project_id: Option<ProjectId>,
    ) -> Result<CostTicket, AppError> {
        let estimate = self.estimate_media(route, input);
        let kind = match input.kind {
            sdw_domain::job::JobKind::Image => "image",
            sdw_domain::job::JobKind::Video => "video",
            sdw_domain::job::JobKind::Audio | sdw_domain::job::JobKind::Asr => "audio",
            _ => "media",
        };
        self.authorize(route, estimate, summary, subject, project_id, kind)
            .await
    }

    /// 媒体批量拆成单次调用时使用：按整单估价和确认，按调用分别预记账。
    ///
    /// 这样既不会因逐次估价绕过单作业上限，也能在部分调用失败时逐笔作废、
    /// 成功调用逐笔回写真实用量。
    pub async fn authorize_media_invocations(
        &self,
        route: &ModelRoute,
        input: MediaCostInput,
        summary: impl Into<String>,
        subject: impl Into<String>,
        project_id: Option<ProjectId>,
    ) -> Result<Vec<CostTicket>, AppError> {
        self.authorize_media_invocations_with_confirmation(
            route, input, summary, subject, project_id, false,
        )
        .await
    }

    /// 卡片缩略图自动重绘即使单价低于普通阈值，也必须先由用户确认。
    pub async fn authorize_media_invocations_with_confirmation(
        &self,
        route: &ModelRoute,
        input: MediaCostInput,
        summary: impl Into<String>,
        subject: impl Into<String>,
        project_id: Option<ProjectId>,
        require_confirmation: bool,
    ) -> Result<Vec<CostTicket>, AppError> {
        let invocations = input.count.max(1);
        let kind = match input.kind {
            sdw_domain::job::JobKind::Image => "image",
            sdw_domain::job::JobKind::Video => "video",
            sdw_domain::job::JobKind::Audio | sdw_domain::job::JobKind::Asr => "audio",
            _ => "media",
        };
        let per_call = self.estimate_media(route, MediaCostInput { count: 1, ..input });
        let aggregate = if invocations == 1 {
            per_call.clone()
        } else {
            self.estimate_media(
                route,
                MediaCostInput {
                    count: invocations,
                    ..input
                },
            )
        };

        if is_loopback_url(&route.base_url) || aggregate.confidence == CostConfidence::Free {
            return Ok((0..invocations)
                .map(|_| CostTicket {
                    route: route.clone(),
                    estimate: per_call.clone(),
                    usage_id: None,
                    kind: kind.to_string(),
                })
                .collect());
        }

        self.check_budget(&aggregate)?;
        // 自动重绘等显式要求确认的调用不能被全局开关绕过；普通阈值确认遵循配置。
        if require_confirmation
            || (self.confirmation_enabled(project_id)
                && aggregate.needs_confirmation(self.threshold_cny()))
        {
            let decision = self
                .gate
                .ask(
                    summary.into(),
                    aggregate.clone(),
                    false,
                    "需要先在配置页把对应模型指向本机 loopback 运行时".to_string(),
                )
                .await;
            match decision {
                CostDecision::Approve => {}
                CostDecision::UseLocal => {
                    return Err(AppError::unavailable(
                        "已改用本地模型：请先在配置页把对应模型指向本机 loopback 运行时后重试",
                    ))
                }
                CostDecision::Cancel => {
                    return Err(AppError::unavailable("已取消云端模型调用，未产生费用"))
                }
            }
        }

        let subject = subject.into();
        let _guard = self.record_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.check_budget(&aggregate)?;
        let mut tickets = Vec::new();
        for _ in 0..invocations {
            let usage_id = match self.record(route, &per_call, &subject, project_id, kind) {
                Ok(usage_id) => usage_id,
                Err(error) => {
                    for ticket in &tickets {
                        self.release(ticket);
                    }
                    return Err(error);
                }
            };
            tickets.push(CostTicket {
                route: route.clone(),
                estimate: per_call.clone(),
                usage_id,
                kind: kind.to_string(),
            });
        }
        Ok(tickets)
    }

    pub async fn authorize(
        &self,
        route: &ModelRoute,
        estimate: CostEstimate,
        summary: impl Into<String>,
        subject: impl Into<String>,
        project_id: Option<ProjectId>,
        kind: &str,
    ) -> Result<CostTicket, AppError> {
        let mut ticket = CostTicket {
            route: route.clone(),
            estimate: estimate.clone(),
            usage_id: None,
            kind: kind.to_string(),
        };
        if is_loopback_url(&route.base_url) || estimate.confidence == CostConfidence::Free {
            return Ok(ticket);
        }

        // 先快速失败，避免为一个注定被预算拒绝的调用弹确认框。
        self.check_budget(&estimate)?;

        if self.confirmation_enabled(project_id)
            && estimate.needs_confirmation(self.threshold_cny())
        {
            let decision = self
                .gate
                .ask(
                    summary.into(),
                    estimate.clone(),
                    false,
                    "需要先在配置页把对应模型指向本机 loopback 运行时".to_string(),
                )
                .await;
            match decision {
                CostDecision::Approve => {}
                CostDecision::UseLocal => {
                    return Err(AppError::unavailable(
                        "已改用本地模型：请先在配置页把对应模型指向本机 loopback 运行时后重试",
                    ))
                }
                CostDecision::Cancel => {
                    return Err(AppError::unavailable("已取消云端模型调用，未产生费用"))
                }
            }
        }

        // 确认后再检查一次并记账；锁保证并发调用不会一起越过月度上限。
        let _guard = self.record_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.check_budget(&estimate)?;
        ticket.usage_id = self.record(route, &estimate, subject, project_id, kind)?;
        Ok(ticket)
    }

    /// 调用失败时作废预先记账的估算，避免把没发生的调用算成花费。
    pub fn release(&self, ticket: &CostTicket) {
        let Some(id) = ticket.usage_id.as_deref() else {
            return;
        };
        if let Err(error) = self.ledger.void_usage(id) {
            eprintln!("作废花费记录 {id} 失败: {error}");
        }
    }

    /// 调用结束后回写真实用量。金额由价格表按 token/秒数重算，不接受调用方传金额。
    pub fn settle(&self, ticket: &CostTicket, usage: UsageStats) -> Result<(), AppError> {
        let Some(id) = ticket.usage_id.as_deref() else {
            return Ok(());
        };
        // token 能精确重算；图片/视频/音频按次/秒计费，估价即成交价（已用同一组参数）。
        let actual_total = if usage.prompt_tokens > 0 || usage.completion_tokens > 0 {
            self.estimator.actual_text_cost(
                &ticket.route,
                usage.prompt_tokens,
                usage.completion_tokens,
            )
        } else if ticket.estimate.confidence == CostConfidence::Free {
            Some(0.0)
        } else if ticket.kind == "text" {
            None
        } else {
            Some(ticket.estimate.total)
        };
        let update = UsageUpdate {
            prompt_tokens: usage.prompt_tokens,
            completion_tokens: usage.completion_tokens,
            media_seconds: usage.media_seconds,
            characters: usage.characters,
            actual_total,
        };
        self.ledger
            .update_usage(id, &update)
            .map_err(|e| AppError::internal(format!("回写真实用量失败: {e}")))?;
        Ok(())
    }

    pub fn usage_summary(&self, since_ms: i64) -> Result<Vec<CostSummary>, AppError> {
        self.ledger
            .summary(since_ms)
            .map_err(|e| AppError::internal(e.to_string()))
    }

    pub fn budget_status(&self, currency: &str) -> Result<BudgetStatus, AppError> {
        let spent = self
            .ledger
            .month_total(currency)
            .map_err(|e| AppError::internal(e.to_string()))?;
        let monthly_cap = self.budget.monthly_cap().unwrap_or(0.0);
        Ok(BudgetStatus {
            currency: currency.to_string(),
            monthly_cap,
            spent,
            remaining: self.budget.monthly_cap().map(|cap| (cap - spent).max(0.0)),
        })
    }

    fn check_budget(&self, estimate: &CostEstimate) -> Result<(), AppError> {
        if let Some(cap) = self.budget.per_job_cap() {
            if estimate.total > cap {
                return Err(AppError::conflict(format!(
                    "单次花费 {:.4} {} 超过上限 {:.2}，已拒绝",
                    estimate.total, estimate.currency, cap
                )));
            }
        }
        if let Some(cap) = self.budget.monthly_cap() {
            let spent = self
                .ledger
                .month_total(&estimate.currency)
                .map_err(|e| AppError::internal(e.to_string()))?;
            if spent + estimate.total > cap {
                return Err(AppError::conflict(format!(
                    "本月预算不足：已用 {:.2} / 上限 {:.2} {}，本次估价 {:.4}",
                    spent, cap, estimate.currency, estimate.total
                )));
            }
        }
        Ok(())
    }

    fn record(
        &self,
        route: &ModelRoute,
        estimate: &CostEstimate,
        subject: impl Into<String>,
        project_id: Option<ProjectId>,
        kind: &str,
    ) -> Result<Option<String>, AppError> {
        if estimate.total <= 0.0 {
            return Ok(None);
        }
        let usage = CostUsage {
            id: uuid::Uuid::now_v7().to_string(),
            project_id,
            subject: subject.into(),
            kind: kind.to_string(),
            provider: route.provider.clone(),
            model: route.model.clone(),
            total: estimate.total,
            actual_total: None,
            prompt_tokens: 0,
            completion_tokens: 0,
            media_seconds: 0.0,
            characters: 0,
            currency: estimate.currency.clone(),
            created_at: sdw_domain::time::now_ms(),
        };
        self.ledger
            .record(&usage)
            .map_err(|e| AppError::internal(format!("花费记账失败: {e}")))?;
        Ok(Some(usage.id))
    }

    pub async fn pending(&self) -> Option<CostAsk> {
        self.gate.pending().await
    }

    pub async fn answer(&self, id: &str, decision: CostDecision) -> bool {
        self.gate.answer(id, decision).await
    }
}

/// 提供给作业执行器/后续能力的快捷估价（只接受业务参数里的文字）。
pub fn text_estimate_chars(messages: &[sdw_domain::agent::AgentMessage]) -> usize {
    messages.iter().map(|m| m.content.chars().count()).sum()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use async_trait::async_trait;
    use serde_json::json;

    use super::*;
    use crate::config::ConfigService;
    use crate::ports::{ConfigRepo, CostAsk, EventSink, ProjectRepo, RepoError, RepoResult};
    use sdw_domain::config::{ConfigItem, ConfigKey, ConfigScope, ConfigVersion};
    use sdw_domain::cost::{CostConfidence, CostItem};
    use sdw_domain::events::EventTopic;
    use sdw_domain::job::JobKind;
    use sdw_domain::project::Project;

    struct Estimator {
        total: f64,
        media_total: f64,
        threshold: f64,
    }

    impl CostEstimator for Estimator {
        fn estimate_text(
            &self,
            route: &ModelRoute,
            _prompt_chars: usize,
            _max_output_tokens: u64,
        ) -> CostEstimate {
            estimate(route, self.total)
        }

        fn estimate_media(&self, route: &ModelRoute, input: MediaCostInput) -> CostEstimate {
            let total = self.media_total * input.count as f64;
            estimate(route, total)
        }

        fn threshold_cny(&self) -> f64 {
            self.threshold
        }
    }

    fn estimate(route: &ModelRoute, total: f64) -> CostEstimate {
        CostEstimate::from_items(
            "CNY",
            CostConfidence::Official,
            "test",
            None,
            vec![CostItem::new(route.model.clone(), 1.0, "次", total, total)],
        )
    }

    struct Gate {
        asks: Mutex<Vec<CostAsk>>,
        decision: Mutex<CostDecision>,
    }

    #[async_trait]
    impl CostGate for Gate {
        async fn ask(
            &self,
            summary: String,
            estimate: CostEstimate,
            local_available: bool,
            local_reason: String,
        ) -> CostDecision {
            self.asks.lock().unwrap().push(CostAsk {
                id: "cost_1".into(),
                summary,
                estimate,
                local_available,
                local_reason,
                created_at: 0,
            });
            *self.decision.lock().unwrap()
        }

        async fn pending(&self) -> Option<CostAsk> {
            self.asks.lock().unwrap().last().cloned()
        }

        async fn answer(&self, _id: &str, decision: CostDecision) -> bool {
            *self.decision.lock().unwrap() = decision;
            true
        }
    }

    struct Ledger {
        usages: Mutex<Vec<CostUsage>>,
        spent: f64,
    }

    impl CostLedger for Ledger {
        fn record(&self, usage: &CostUsage) -> RepoResult<()> {
            self.usages.lock().unwrap().push(usage.clone());
            Ok(())
        }

        fn month_total(&self, _currency: &str) -> RepoResult<f64> {
            Ok(self.spent)
        }

        fn void_usage(&self, id: &str) -> RepoResult<bool> {
            let mut usages = self.usages.lock().unwrap();
            let before = usages.len();
            usages.retain(|usage| usage.id != id);
            Ok(usages.len() != before)
        }
    }

    fn route(base_url: &str) -> ModelRoute {
        ModelRoute {
            provider: "openai_compatible".into(),
            base_url: base_url.into(),
            model: "cloud-model".into(),
            api_key_env: None,
            timeout_secs: 30,
            options: json!({}),
        }
    }

    fn service(
        total: f64,
        threshold: f64,
        decision: CostDecision,
        spent: f64,
        budget: BudgetPolicy,
    ) -> (CostService, Arc<Gate>, Arc<Ledger>) {
        let gate = Arc::new(Gate {
            asks: Mutex::new(Vec::new()),
            decision: Mutex::new(decision),
        });
        let ledger = Arc::new(Ledger {
            usages: Mutex::new(Vec::new()),
            spent,
        });
        let svc = CostService::new(
            Arc::new(Estimator {
                total,
                media_total: 0.5,
                threshold,
            }),
            gate.clone(),
            ledger.clone(),
            budget,
        );
        (svc, gate, ledger)
    }

    #[derive(Default)]
    struct ConfirmationConfigs {
        item: Mutex<Option<ConfigItem>>,
    }

    impl ConfigRepo for ConfirmationConfigs {
        fn list(
            &self,
            _kind: &str,
            _scope: ConfigScope,
            _project_id: Option<&ProjectId>,
        ) -> RepoResult<Vec<ConfigItem>> {
            Ok(self.item.lock().unwrap().iter().cloned().collect())
        }

        fn get(&self, key: &ConfigKey) -> RepoResult<Option<ConfigItem>> {
            Ok(self
                .item
                .lock()
                .unwrap()
                .as_ref()
                .filter(|item| &item.key == key)
                .cloned())
        }

        fn upsert(&self, item: &ConfigItem) -> RepoResult<()> {
            *self.item.lock().unwrap() = Some(item.clone());
            Ok(())
        }

        fn delete(&self, key: &ConfigKey) -> RepoResult<()> {
            Err(RepoError::NotFound(format!("{}/{}", key.kind, key.name)))
        }

        fn versions(&self, _key: &ConfigKey) -> RepoResult<Vec<ConfigVersion>> {
            Ok(Vec::new())
        }
    }

    struct NoProjects;

    impl ProjectRepo for NoProjects {
        fn insert(&self, _project: &Project) -> RepoResult<()> {
            Err(RepoError::Other("unused".into()))
        }

        fn list(&self, _limit: usize, _after: Option<&str>) -> RepoResult<Vec<Project>> {
            Ok(Vec::new())
        }

        fn get(&self, _id: &ProjectId) -> RepoResult<Option<Project>> {
            Ok(None)
        }

        fn update(&self, _project: &Project) -> RepoResult<()> {
            Err(RepoError::Other("unused".into()))
        }

        fn delete(&self, _id: &ProjectId) -> RepoResult<()> {
            Err(RepoError::Other("unused".into()))
        }
    }

    struct NoEvents;

    impl EventSink for NoEvents {
        fn publish(&self, _topic: EventTopic, _project_id: Option<String>) {}
    }

    fn service_with_confirmation(
        enabled: bool,
        total: f64,
        threshold: f64,
        spent: f64,
        budget: BudgetPolicy,
    ) -> (CostService, Arc<Gate>, Arc<Ledger>) {
        let config = ConfigService::new(
            Arc::new(ConfirmationConfigs::default()),
            Arc::new(NoProjects),
            Arc::new(NoEvents),
            Arc::new(BTreeMap::new()),
        );
        config
            .set(
                "cost",
                "confirmation",
                ConfigScope::Global,
                None,
                json!({ "enabled": enabled }),
            )
            .unwrap();
        let gate = Arc::new(Gate {
            asks: Mutex::new(Vec::new()),
            decision: Mutex::new(CostDecision::Approve),
        });
        let ledger = Arc::new(Ledger {
            usages: Mutex::new(Vec::new()),
            spent,
        });
        let svc = CostService::new(
            Arc::new(Estimator {
                total,
                media_total: 0.5,
                threshold,
            }),
            gate.clone(),
            ledger.clone(),
            budget,
        )
        .with_config(Arc::new(config));
        (svc, gate, ledger)
    }

    fn budget() -> BudgetPolicy {
        BudgetPolicy::new(200.0, 50.0)
    }

    #[tokio::test]
    async fn local_route_skips_gate_and_ledger() {
        let (svc, gate, ledger) = service(100.0, 0.0, CostDecision::Cancel, 0.0, budget());
        svc.authorize_text(
            &route("http://127.0.0.1:8080/v1"),
            "本地调用",
            100,
            100,
            "agent:test",
            None,
        )
        .await
        .unwrap();
        assert!(gate.asks.lock().unwrap().is_empty());
        assert!(ledger.usages.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn below_threshold_records_without_asking() {
        let (svc, gate, ledger) = service(0.5, 1.0, CostDecision::Approve, 0.0, budget());
        svc.authorize_text(
            &route("https://api.example.com/v1"),
            "小调用",
            100,
            100,
            "agent:test",
            None,
        )
        .await
        .unwrap();
        assert!(gate.asks.lock().unwrap().is_empty());
        let usages = ledger.usages.lock().unwrap();
        assert_eq!(usages.len(), 1);
        assert_eq!(usages[0].total, 0.5);
        assert_eq!(usages[0].subject, "agent:test");
        assert_eq!(usages[0].kind, "text");
    }

    #[tokio::test]
    async fn above_threshold_asks_then_records_on_approve() {
        let (svc, gate, ledger) = service(2.0, 1.0, CostDecision::Approve, 0.0, budget());
        svc.authorize_text(
            &route("https://api.example.com/v1"),
            "大调用",
            100,
            100,
            "agent:test",
            None,
        )
        .await
        .unwrap();
        assert_eq!(gate.asks.lock().unwrap()[0].estimate.total, 2.0);
        assert_eq!(ledger.usages.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn config_toggle_skips_ordinary_confirmation_but_keeps_forced_and_budget_checks() {
        let (svc, gate, ledger) = service_with_confirmation(false, 2.0, 1.0, 0.0, budget());
        svc.authorize_text(
            &route("https://api.example.com/v1"),
            "关闭确认后的云端调用",
            100,
            100,
            "agent:test",
            None,
        )
        .await
        .unwrap();
        assert!(gate.asks.lock().unwrap().is_empty());
        assert_eq!(ledger.usages.lock().unwrap().len(), 1);

        let media = MediaCostInput {
            kind: JobKind::Image,
            count: 1,
            duration_s: 0.0,
            width: 1024,
            height: 1024,
            fps: 24,
        };
        svc.authorize_media_invocations_with_confirmation(
            &route("https://api.example.com/v1"),
            media,
            "卡片缩略图强制重绘",
            "style:demo",
            None,
            true,
        )
        .await
        .unwrap();
        assert_eq!(gate.asks.lock().unwrap().len(), 1);

        let (svc, gate, ledger) =
            service_with_confirmation(false, 2.0, 1.0, 0.0, BudgetPolicy::new(200.0, 1.0));
        assert!(matches!(
            svc.authorize_text(
                &route("https://api.example.com/v1"),
                "超过单次预算",
                100,
                100,
                "agent:test",
                None,
            )
            .await
            .unwrap_err(),
            AppError::Conflict(_)
        ));
        assert!(gate.asks.lock().unwrap().is_empty());
        assert!(ledger.usages.lock().unwrap().is_empty());
    }

    /// 云端调用失败时预记账必须作废：生产机实测 401 也记了 3 元。
    #[tokio::test]
    async fn release_voids_pending_usage() {
        let (svc, _gate, ledger) = service(2.0, 1.0, CostDecision::Approve, 0.0, budget());
        let ticket = svc
            .authorize_text(
                &route("https://api.example.com/v1"),
                "x",
                1,
                1,
                "job:test",
                None,
            )
            .await
            .unwrap();
        assert_eq!(ledger.usages.lock().unwrap().len(), 1);
        assert!(ticket.usage_id().is_some());
        svc.release(&ticket);
        assert!(ledger.usages.lock().unwrap().is_empty());
        // 重复释放是幂等的。
        svc.release(&ticket);
        assert!(ledger.usages.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn cancel_and_use_local_do_not_record() {
        for decision in [CostDecision::Cancel, CostDecision::UseLocal] {
            let (svc, _gate, ledger) = service(2.0, 1.0, decision, 0.0, budget());
            let error = svc
                .authorize_text(
                    &route("https://api.example.com/v1"),
                    "x",
                    1,
                    1,
                    "agent:test",
                    None,
                )
                .await
                .unwrap_err();
            assert!(matches!(error, AppError::Unavailable(_)));
            assert!(ledger.usages.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn per_job_and_monthly_caps_are_enforced() {
        let (svc, gate, ledger) = service(60.0, 1.0, CostDecision::Approve, 0.0, budget());
        assert!(matches!(
            svc.authorize_text(
                &route("https://api.example.com/v1"),
                "x",
                1,
                1,
                "agent:test",
                None,
            )
            .await
            .unwrap_err(),
            AppError::Conflict(_)
        ));
        assert!(gate.asks.lock().unwrap().is_empty());
        assert!(ledger.usages.lock().unwrap().is_empty());

        let (svc, gate, _) = service(2.0, 1.0, CostDecision::Approve, 199.0, budget());
        assert!(matches!(
            svc.authorize_text(
                &route("https://api.example.com/v1"),
                "x",
                1,
                1,
                "agent:test",
                None,
            )
            .await
            .unwrap_err(),
            AppError::Conflict(_)
        ));
        assert!(gate.asks.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn media_authorization_uses_media_estimate_and_kind() {
        let (svc, _gate, ledger) = service(0.0, 1.0, CostDecision::Approve, 0.0, budget());
        let input = MediaCostInput {
            kind: JobKind::Image,
            count: 2,
            duration_s: 0.0,
            width: 1024,
            height: 1024,
            fps: 24,
        };
        svc.authorize_media(
            &route("https://api.example.com/v1"),
            input,
            "图片作业",
            "job:test",
            None,
        )
        .await
        .unwrap();
        let usages = ledger.usages.lock().unwrap();
        assert_eq!(usages[0].kind, "image");
        assert_eq!(usages[0].total, 1.0);
        assert_eq!(usages[0].subject, "job:test");
    }

    #[tokio::test]
    async fn media_invocations_confirm_aggregate_once_and_record_each_call() {
        let (svc, gate, ledger) = service(0.0, 1.0, CostDecision::Approve, 0.0, budget());
        let input = MediaCostInput {
            kind: JobKind::Image,
            count: 3,
            duration_s: 0.0,
            width: 1024,
            height: 1024,
            fps: 24,
        };
        let tickets = svc
            .authorize_media_invocations(
                &route("https://api.example.com/v1"),
                input,
                "图片作业（3 次调用）",
                "job:test",
                None,
            )
            .await
            .unwrap();

        assert_eq!(tickets.len(), 3);
        assert!(tickets.iter().all(|ticket| ticket.usage_id().is_some()));
        let asks = gate.asks.lock().unwrap();
        assert_eq!(asks.len(), 1);
        assert_eq!(asks[0].estimate.total, 1.5);
        drop(asks);
        let usages = ledger.usages.lock().unwrap();
        assert_eq!(usages.len(), 3);
        assert!(usages
            .iter()
            .all(|usage| usage.total == 0.5 && usage.kind == "image"));
    }

    #[tokio::test]
    async fn forced_media_confirmation_does_not_skip_below_threshold() {
        let (svc, gate, ledger) = service(0.0, 100.0, CostDecision::Approve, 0.0, budget());
        let input = MediaCostInput {
            kind: JobKind::Image,
            count: 1,
            duration_s: 0.0,
            width: 1024,
            height: 1024,
            fps: 24,
        };
        let tickets = svc
            .authorize_media_invocations_with_confirmation(
                &route("https://api.example.com/v1"),
                input,
                "卡片缩略图重绘",
                "style-demo",
                None,
                true,
            )
            .await
            .unwrap();

        assert_eq!(tickets.len(), 1);
        assert_eq!(gate.asks.lock().unwrap().len(), 1);
        assert_eq!(ledger.usages.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn media_invocations_enforce_aggregate_per_job_cap() {
        let (svc, gate, ledger) = service(
            0.0,
            1.0,
            CostDecision::Approve,
            0.0,
            BudgetPolicy::new(200.0, 1.0),
        );
        let input = MediaCostInput {
            kind: JobKind::Image,
            count: 3,
            duration_s: 0.0,
            width: 1024,
            height: 1024,
            fps: 24,
        };
        let error = svc
            .authorize_media_invocations(
                &route("https://api.example.com/v1"),
                input,
                "图片作业",
                "job:test",
                None,
            )
            .await
            .unwrap_err();

        assert!(matches!(error, AppError::Conflict(_)));
        assert!(gate.asks.lock().unwrap().is_empty());
        assert!(ledger.usages.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn local_media_invocations_return_tickets_without_gate_or_ledger() {
        let (svc, gate, ledger) = service(0.0, 1.0, CostDecision::Cancel, 0.0, budget());
        let input = MediaCostInput {
            kind: JobKind::Image,
            count: 3,
            duration_s: 0.0,
            width: 1024,
            height: 1024,
            fps: 24,
        };
        let tickets = svc
            .authorize_media_invocations(
                &route("http://127.0.0.1:8188"),
                input,
                "本地图片作业",
                "job:test",
                None,
            )
            .await
            .unwrap();

        assert_eq!(tickets.len(), 3);
        assert!(tickets.iter().all(|ticket| ticket.usage_id().is_none()));
        assert!(gate.asks.lock().unwrap().is_empty());
        assert!(ledger.usages.lock().unwrap().is_empty());
    }

    #[test]
    fn budget_status_reports_remaining_and_caps() {
        let (svc, _, _) = service(0.0, 1.0, CostDecision::Approve, 12.5, budget());
        let status = svc.budget_status("CNY").unwrap();
        assert_eq!(status.spent, 12.5);
        assert_eq!(status.monthly_cap, 200.0);
        assert_eq!(status.remaining, Some(187.5));

        let (svc, _, _) = service(
            0.0,
            1.0,
            CostDecision::Approve,
            0.0,
            BudgetPolicy::new(0.0, 0.0),
        );
        let status = svc.budget_status("CNY").unwrap();
        assert_eq!(status.monthly_cap, 0.0);
        assert!(status.remaining.is_none());
    }

    #[test]
    fn text_estimate_chars_counts_unicode_chars() {
        let id = sdw_domain::ids::AgentSessionId::new();
        let messages = vec![
            sdw_domain::agent::AgentMessage::user(id, "你好").unwrap(),
            sdw_domain::agent::AgentMessage::assistant(id, "hello", vec![]).unwrap(),
        ];
        assert_eq!(text_estimate_chars(&messages), 7);
    }
}
