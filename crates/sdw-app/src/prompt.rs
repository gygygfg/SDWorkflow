//! 提示词编译与 AI 循环细化用例。纯函数在 domain，这里只提供应用层入口。

use std::sync::Arc;

use sdw_domain::ids::ProjectId;
use sdw_domain::job::JobKind;
use sdw_domain::prompt::{compile, render_project_context, PromptPlan, PromptRequest};

use crate::cost::CostService;
use crate::error::AppError;
use crate::ports::{GatewayError, ModelGateway, ModelRouteResolver, UsageStats};

pub const DEFAULT_PROMPT_REFINE_ROUNDS: u32 = 2;
pub const MAX_PROMPT_REFINE_ROUNDS: u32 = 3;
pub const PROMPT_REFINE_OUTPUT_TOKENS: u64 = 1_600;
pub const MAX_REFINED_PROMPT_CHARS: usize = 6_000;

#[derive(Default)]
pub struct PromptService;

impl PromptService {
    pub fn new() -> Self {
        Self
    }

    pub fn compile(&self, request: &PromptRequest) -> Result<PromptPlan, AppError> {
        Ok(compile(request)?)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptRefineRound {
    pub round: u32,
    pub focus: String,
    pub output: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PromptRefineOutcome {
    pub prompt: String,
    pub rounds: Vec<PromptRefineRound>,
    pub model: String,
    pub usage: UsageStats,
}

pub struct PromptRefiner {
    routes: Arc<dyn ModelRouteResolver>,
    gateway: Arc<dyn ModelGateway>,
    costs: Arc<CostService>,
}

impl PromptRefiner {
    pub fn new(
        routes: Arc<dyn ModelRouteResolver>,
        gateway: Arc<dyn ModelGateway>,
        costs: Arc<CostService>,
    ) -> Self {
        Self {
            routes,
            gateway,
            costs,
        }
    }

    pub async fn refine(
        &self,
        project_id: ProjectId,
        base_prompt: &str,
        context: Option<&str>,
        rounds: u32,
        subject: &str,
    ) -> Result<PromptRefineOutcome, AppError> {
        let base = base_prompt.trim().to_string();
        if base.is_empty() {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "待细化的提示词不能为空",
            )));
        }
        let rounds = rounds.min(MAX_PROMPT_REFINE_ROUNDS);
        if rounds == 0 {
            return Ok(PromptRefineOutcome {
                prompt: base,
                rounds: Vec::new(),
                model: "none".into(),
                usage: UsageStats::default(),
            });
        }
        let route = self
            .routes
            .resolve(project_id, JobKind::Text)
            .map_err(AppError::internal)?
            .ok_or_else(|| AppError::unavailable("未配置 models/text，无法让 AI 循环细化提示词"))?;

        let mut current = base;
        let mut history = Vec::with_capacity(rounds as usize);
        let mut total_usage = UsageStats::default();
        for round in 1..=rounds {
            let focus = refine_focus(round, rounds).to_string();
            let prompt = build_refine_prompt(&current, context, &focus, round, rounds);
            let ticket = self
                .costs
                .authorize_text(
                    &route,
                    format!("提示词细化（第 {round}/{rounds} 轮）"),
                    prompt.chars().count(),
                    PROMPT_REFINE_OUTPUT_TOKENS,
                    subject.to_string(),
                    Some(project_id),
                )
                .await?;
            let (raw, usage) = match self
                .gateway
                .chat_with_usage(&route, &prompt, PROMPT_REFINE_OUTPUT_TOKENS)
                .await
            {
                Ok(value) => value,
                Err(error) => {
                    self.costs.release(&ticket);
                    return Err(gateway_error(error));
                }
            };
            self.costs.settle(&ticket, usage)?;
            total_usage.prompt_tokens += usage.prompt_tokens;
            total_usage.completion_tokens += usage.completion_tokens;
            total_usage.media_seconds += usage.media_seconds;
            total_usage.characters += usage.characters;

            let output = clean_refined_prompt(&raw);
            if !output.is_empty() {
                current = output.clone();
            }
            history.push(PromptRefineRound {
                round,
                focus,
                output: if output.is_empty() {
                    "（模型返回空内容，保留上一轮提示词）".into()
                } else {
                    output
                },
            });
        }
        Ok(PromptRefineOutcome {
            prompt: current,
            rounds: history,
            model: route.model,
            usage: total_usage,
        })
    }
}

fn refine_focus(round: u32, rounds: u32) -> &'static str {
    if rounds == 1 {
        return "补全主体动作、环境层次、道具、服装、光线、色彩、材质、情绪与镜头构图，并严格保持项目设定一致。";
    }
    match round {
        1 => "第一轮：补全主体动作、环境层次、道具、服装、光线、色彩、材质、情绪与镜头构图；把空泛词改写成可绘制的具体视觉细节。",
        2 => "第二轮：审阅上一轮，继续补充微表情、空间纵深、镜头运动、声音暗示、连续性与角色一致性锚点，删除重复、冲突和空泛描述。",
        _ => "第三轮：从导演与美术指导视角最终审校，确认主体、角色、场景、画风、光线和镜头高度一致，输出可直接用于图像或视频模型的最终提示词。",
    }
}

fn build_refine_prompt(
    current: &str,
    context: Option<&str>,
    focus: &str,
    round: u32,
    rounds: u32,
) -> String {
    let context = context.map(str::trim).filter(|text| !text.is_empty());
    let mut prompt = String::new();
    prompt.push_str("你是 SDWorkflow 的视觉导演与提示词编辑。请对当前提示词做迭代细化，使画面信息更具体、更可绘制，但不要改变用户的核心意图。\n");
    prompt.push_str(&format!(
        "这是第 {round}/{rounds} 轮。\n本轮目标：{focus}\n"
    ));
    prompt.push_str(
        "要求：保留人物、场景、画风、时代、镜头与限制条件；优先补充可见细节而不是形容词堆砌；不要出现文字、字幕、水印或画面外解释；只输出最终提示词正文，不要标题、编号、Markdown 或引号。\n",
    );
    if let Some(context) = context {
        prompt.push_str("\n【项目创作设定】\n");
        prompt.push_str(context);
        prompt.push('\n');
    }
    prompt.push_str("\n【当前提示词】\n");
    prompt.push_str(current.trim());
    prompt.push('\n');
    prompt
}

fn clean_refined_prompt(raw: &str) -> String {
    let mut text = raw.trim();
    if let Some(rest) = text.strip_prefix("```") {
        let body = rest.split_once('\n').map(|(_, body)| body).unwrap_or(rest);
        text = body
            .rsplit_once("```")
            .map(|(body, _)| body)
            .unwrap_or(body);
    }
    let text = text
        .trim()
        .trim_start_matches("最终提示词：")
        .trim_start_matches("最终提示词:")
        .trim()
        .trim_matches('"')
        .trim_matches('“')
        .trim_matches('”');
    text.chars().take(MAX_REFINED_PROMPT_CHARS).collect()
}

/// 将工程创作设定渲染为给文本模型看的中文摘要。
pub fn project_context_for_refine(creative: &sdw_domain::project::ProjectCreative) -> String {
    render_project_context(creative)
}

fn gateway_error(error: GatewayError) -> AppError {
    match error {
        GatewayError::Unavailable(message) | GatewayError::Failed(message) => {
            AppError::unavailable(format!("提示词细化模型调用失败: {message}"))
        }
    }
}

#[cfg(test)]
mod refine_tests {
    use super::*;
    use crate::ports::ModelRoute;

    #[test]
    fn cleaned_output_strips_fence_and_label() {
        let raw = "```text\n最终提示词：雨夜天台，冷蓝霓虹，低机位跟拍\n```";
        assert_eq!(clean_refined_prompt(raw), "雨夜天台，冷蓝霓虹，低机位跟拍");
    }

    #[test]
    fn zero_rounds_keeps_prompt_without_model_call() {
        // 构造一个不可用的 route resolver；0 轮必须在使用它之前返回。
        struct NoRoutes;
        impl ModelRouteResolver for NoRoutes {
            fn resolve(
                &self,
                _project_id: ProjectId,
                _kind: JobKind,
            ) -> Result<Option<ModelRoute>, String> {
                Err("不应调用 route resolver".into())
            }
        }
        struct NoGateway;
        #[async_trait::async_trait]
        impl ModelGateway for NoGateway {
            async fn chat(
                &self,
                _route: &ModelRoute,
                _prompt: &str,
                _max_tokens: u64,
            ) -> Result<String, GatewayError> {
                Err(GatewayError::Failed("不应调用模型".into()))
            }
            async fn media(
                &self,
                _route: &ModelRoute,
                _request: &crate::ports::MediaRequest,
            ) -> Result<crate::ports::GeneratedMedia, GatewayError> {
                Err(GatewayError::Failed("不应调用模型".into()))
            }
        }
        struct NoEstimator;
        impl crate::ports::CostEstimator for NoEstimator {
            fn estimate_text(
                &self,
                _route: &ModelRoute,
                _prompt_chars: usize,
                _max_output_tokens: u64,
            ) -> sdw_domain::cost::CostEstimate {
                sdw_domain::cost::CostEstimate::free("test")
            }
            fn estimate_media(
                &self,
                _route: &ModelRoute,
                _input: crate::ports::MediaCostInput,
            ) -> sdw_domain::cost::CostEstimate {
                sdw_domain::cost::CostEstimate::free("test")
            }
            fn threshold_cny(&self) -> f64 {
                1.0
            }
        }
        struct NoGate;
        #[async_trait::async_trait]
        impl crate::ports::CostGate for NoGate {
            async fn ask(
                &self,
                _summary: String,
                _estimate: sdw_domain::cost::CostEstimate,
                _local_available: bool,
                _local_reason: String,
            ) -> sdw_domain::cost::CostDecision {
                sdw_domain::cost::CostDecision::Approve
            }
            async fn pending(&self) -> Option<crate::ports::CostAsk> {
                None
            }
            async fn answer(&self, _id: &str, _decision: sdw_domain::cost::CostDecision) -> bool {
                false
            }
        }
        struct NoLedger;
        impl crate::ports::CostLedger for NoLedger {
            fn record(&self, _usage: &crate::ports::CostUsage) -> crate::ports::RepoResult<()> {
                Ok(())
            }
            fn month_total(&self, _currency: &str) -> crate::ports::RepoResult<f64> {
                Ok(0.0)
            }
        }
        let costs = Arc::new(CostService::new(
            Arc::new(NoEstimator),
            Arc::new(NoGate),
            Arc::new(NoLedger),
            crate::cost::BudgetPolicy::default(),
        ));
        let refiner = PromptRefiner::new(Arc::new(NoRoutes), Arc::new(NoGateway), costs);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let outcome = runtime
            .block_on(refiner.refine(ProjectId::new(), "原始提示词", None, 0, "test"))
            .unwrap();
        assert_eq!(outcome.prompt, "原始提示词");
        assert!(outcome.rounds.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdw_domain::prompt::{PromptLanguage, PromptProvider};

    #[test]
    fn service_delegates_to_domain_compiler() {
        let svc = PromptService::new();
        let plan = svc
            .compile(&PromptRequest {
                provider: PromptProvider::Generic,
                language: PromptLanguage::En,
                subject: "a cat".into(),
                action: String::new(),
                camera: String::new(),
                lighting: String::new(),
                mood: String::new(),
                location: String::new(),
                style: String::new(),
                characters: vec![],
                dialogue: vec![],
                negative: vec![],
                duration_ms: None,
                aspect_ratio: String::new(),
                max_chars: None,
                project: None,
            })
            .unwrap();
        assert!(plan.positive.contains("a cat"));
    }

    #[test]
    fn blank_subject_is_error() {
        let svc = PromptService::new();
        let err = svc
            .compile(&PromptRequest {
                provider: PromptProvider::Generic,
                language: PromptLanguage::En,
                subject: " ".into(),
                action: String::new(),
                camera: String::new(),
                lighting: String::new(),
                mood: String::new(),
                location: String::new(),
                style: String::new(),
                characters: vec![],
                dialogue: vec![],
                negative: vec![],
                duration_ms: None,
                aspect_ratio: String::new(),
                max_chars: None,
                project: None,
            })
            .unwrap_err();
        assert!(matches!(err, AppError::Domain(_)));
    }
}
