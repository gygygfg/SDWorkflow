//! 提示词编译与 AI 循环细化用例。纯函数在 domain，这里只提供应用层入口。

use std::sync::{Arc, OnceLock};

use serde::Deserialize;
use serde_json::{Map, Value};

use sdw_domain::agent::{AgentMessage, AgentSession, PROMPT_REFINER_IDENTITY};
use sdw_domain::ids::{AgentSessionId, ProjectId};
use sdw_domain::job::JobKind;
use sdw_domain::prompt::{compile, render_project_context, PromptPlan, PromptRequest};

use crate::cost::CostService;
use crate::error::AppError;
use crate::ports::{
    AgentRepo, ModelGateway, ModelRouteRequirement, ModelRouteResolver, UsageStats, UserAsk,
    UserAskGate, UserAskOption,
};

pub const DEFAULT_PROMPT_REFINE_ROUNDS: u32 = 2;
pub const MAX_PROMPT_REFINE_ROUNDS: u32 = 3;
pub const PROMPT_REFINE_OUTPUT_TOKENS: u64 = 3_000;
pub const MAX_REFINED_PROMPT_CHARS: usize = 6_000;
const REWORK_PARAMETER_OUTPUT_TOKENS: u64 = 1_600;
const PROMPT_HARD_MAX_ROUNDS: u32 = 8;
const PROMPT_SESSION_MESSAGE_LIMIT: usize = 40;
const PROMPT_SESSION_MESSAGE_CHARS: usize = 1_600;
const PROMPT_SESSION_TRANSCRIPT_CHARS: usize = 12_000;
/// 提示词优化器向用户追问时的最长等待时间；超时或取消后按最佳假设继续，不阻塞作业。
const PROMPT_CLARIFY_TIMEOUT_SECS: u64 = 120;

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

/// 提示词优化器在动手写提示词前先判断出的用户意图与侧重点。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PromptIntent {
    pub summary: String,
    pub focus_points: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptClarification {
    pub question: String,
    pub detail: String,
    pub options: Vec<UserAskOption>,
    pub multiple: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptTarget {
    pub kind: JobKind,
    pub provider: String,
    pub model: String,
    /// ComfyUI 等本地工作流 id；同一模型文件也可能绑定不同工作流（t2i/i2i/inpaint），
    /// 需要参与 skill 选择。
    pub workflow_ref: Option<String>,
}

/// 目标模型能理解的提示词方言。
///
/// - `natural`：云端多模态/对话式模型，中文/英文自然语言、编辑指令都可以。
/// - `diffusion_tags`：本地 ComfyUI + Stable Diffusion 等扩散模型，只理解英文
///   正向视觉短语；编辑任务也要输出“目标画面描述”而不是中文编辑指令，负向词
///   必须独立且为英文。提示词草稿、AI 优化和负向词投递都要按该方言切换，
///   不能把云端模型的自然语言提示词直接塞给本地模型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptDialect {
    Natural,
    DiffusionTags,
}

impl PromptDialect {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "natural" | "narrative" => Some(Self::Natural),
            "diffusion_tags" | "diffusion-tags" | "tags" | "sd" => Some(Self::DiffusionTags),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Natural => "natural",
            Self::DiffusionTags => "diffusion_tags",
        }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct PromptSkillInjection {
    /// 负向词投递方式：
    /// - `separate`：供应商有独立 negative 字段（百炼 qwen-image / ComfyUI / H3）；
    /// - `inline`：供应商没有 negative 字段，自动追加“避免：...”到正向提示词；
    /// - `omit`：模型不支持 negative（FLUX.2），不发送也不追加；
    /// - `auto`/空：按实际调用渠道能力兜底。
    #[serde(default)]
    pub negative_mode: String,
    /// 负向词字符上限；例如 qwen-image 官方 negative_prompt 上限 500 字符。
    #[serde(default)]
    pub negative_max_chars: usize,
    /// 不支持 negative 的模型可用正向可观察描述替代禁止项。
    #[serde(default)]
    pub positive_guard: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PromptSkill {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub source_kind: String,
    #[serde(default)]
    pub source_urls: Vec<String>,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub providers: Vec<String>,
    #[serde(default)]
    pub models: Vec<String>,
    /// ComfyUI 工作流 id 匹配片段（如 sd15 / sd35 / sdxl）；模型文件名自定义时
    /// 仍能通过 workflow_ref 选中对应 skill。
    #[serde(default)]
    pub workflows: Vec<String>,
    #[serde(default)]
    pub kinds: Vec<String>,
    /// 模型能理解的提示词方言，默认 natural。
    #[serde(default)]
    pub dialect: String,
    /// 期望的提示词输出语言（目前支持 en / zh / 空=跟随用户）；本地扩散模型固定 en。
    #[serde(default)]
    pub output_language: String,
    #[serde(default)]
    pub recommended_max_chars: usize,
    #[serde(default)]
    pub injection: PromptSkillInjection,
    #[serde(default)]
    pub instructions: String,
    #[serde(default)]
    pub template: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NegativePromptMode {
    Separate,
    Inline,
    Omit,
}

impl NegativePromptMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "separate" | "native" => Some(Self::Separate),
            "inline" => Some(Self::Inline),
            "omit" | "none" | "drop" => Some(Self::Omit),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Separate => "separate",
            Self::Inline => "inline",
            Self::Omit => "omit",
        }
    }
}

impl PromptSkill {
    pub fn negative_prompt_mode(&self) -> Option<NegativePromptMode> {
        NegativePromptMode::parse(&self.injection.negative_mode)
    }

    pub fn negative_max_chars(&self) -> usize {
        self.injection.negative_max_chars
    }

    pub fn positive_guard(&self) -> &str {
        self.injection.positive_guard.trim()
    }

    pub fn prompt_dialect(&self) -> PromptDialect {
        PromptDialect::parse(&self.dialect).unwrap_or(PromptDialect::Natural)
    }

    pub fn requires_english_output(&self) -> bool {
        self.prompt_dialect() == PromptDialect::DiffusionTags
            || self.output_language.eq_ignore_ascii_case("en")
    }
}

/// 模型专属提示词模板里的一个可自动设置参数。
#[derive(Debug, Clone, Deserialize)]
pub struct PromptParameterSpec {
    pub key: String,
    /// integer / number / string / boolean
    #[serde(default = "default_parameter_kind")]
    pub kind: String,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub default: Option<Value>,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub description: String,
}

fn default_parameter_kind() -> String {
    "string".into()
}

impl PromptParameterSpec {
    pub fn describe(&self) -> String {
        let kind = match self.kind.as_str() {
            "integer" => "整数",
            "number" => "数字",
            "boolean" => "布尔值 true/false",
            _ => "字符串",
        };
        let mut out = format!("- {}: {}", self.key, kind);
        if !self.options.is_empty() {
            out.push_str(&format!("，可选值：{}", self.options.join(" / ")));
        }
        if self.min.is_some() || self.max.is_some() {
            match (self.min, self.max) {
                (Some(min), Some(max)) => out.push_str(&format!("，范围 {min}–{max}")),
                (Some(min), None) => out.push_str(&format!("，不小于 {min}")),
                (None, Some(max)) => out.push_str(&format!("，不大于 {max}")),
                _ => {}
            }
        }
        if let Some(default) = &self.default {
            out.push_str(&format!(
                "，参考值 {default}（请按用户任务调整，不要机械沿用）"
            ));
        }
        if !self.description.trim().is_empty() {
            out.push_str(&format!("；{}", self.description.trim()));
        }
        out
    }

    /// 校验 AI 推荐的参数值；不在范围/枚举内的值一律丢弃，不直接信任文本模型。
    pub fn validate(&self, value: &Value) -> Option<Value> {
        match self.kind.as_str() {
            "integer" => {
                let number = value
                    .as_i64()
                    .map(|v| v as f64)
                    .or_else(|| value.as_u64().map(|v| v as f64))
                    .or_else(|| value.as_f64().filter(|v| v.fract() == 0.0))?;
                if let Some(min) = self.min {
                    if number < min {
                        return None;
                    }
                }
                if let Some(max) = self.max {
                    if number > max {
                        return None;
                    }
                }
                Some(Value::from(number as i64))
            }
            "number" => {
                let number = value.as_f64()?;
                if !number.is_finite() {
                    return None;
                }
                if let Some(min) = self.min {
                    if number < min {
                        return None;
                    }
                }
                if let Some(max) = self.max {
                    if number > max {
                        return None;
                    }
                }
                Some(serde_json::json!(number))
            }
            "boolean" => value.as_bool().map(Value::from),
            _ => {
                let text = value.as_str()?.trim();
                if self.options.is_empty() {
                    return Some(Value::String(text.to_string()));
                }
                self.options
                    .iter()
                    .find(|option| option.eq_ignore_ascii_case(text))
                    .map(|option| Value::String(option.clone()))
            }
        }
    }
}

/// 每个模型/工作流单独一份提示词模板和可自动设置的细节参数。
#[derive(Debug, Clone, Deserialize)]
pub struct ModelPromptProfile {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub providers: Vec<String>,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub workflows: Vec<String>,
    #[serde(default)]
    pub kinds: Vec<String>,
    #[serde(default)]
    pub template: String,
    #[serde(default)]
    pub parameters: Vec<PromptParameterSpec>,
}

impl ModelPromptProfile {
    pub fn supports(&self, target: &PromptTarget) -> bool {
        if !self.kinds.is_empty() && !self.kinds.iter().any(|kind| kind == target.kind.as_str()) {
            return false;
        }
        if !self.providers.is_empty()
            && !self
                .providers
                .iter()
                .any(|provider| provider.eq_ignore_ascii_case(&target.provider))
        {
            return false;
        }
        let model = target.model.to_ascii_lowercase();
        if !self.workflows.is_empty() {
            // 声明了 workflows 的 profile 是工作流专属模板（如 sd15_i2i 与 sd15_t2i
            // 共用同一权重但模板/参数不同）：必须按 workflow_ref 精确命中，
            // 不能因为模型名相同就串到另一个工作流的模板。
            return target.workflow_ref.as_deref().is_some_and(|workflow| {
                let workflow = workflow.to_ascii_lowercase();
                self.workflows
                    .iter()
                    .any(|pattern| workflow.contains(&pattern.to_ascii_lowercase()))
            });
        }
        self.models.is_empty()
            || self
                .models
                .iter()
                .any(|pattern| model.contains(&pattern.to_ascii_lowercase()))
    }

    fn specificity(&self) -> usize {
        let provider_score = if self.providers.is_empty() { 0 } else { 8 };
        let model_score = if self.models.is_empty() { 0 } else { 4 };
        let workflow_score = if self.workflows.is_empty() { 0 } else { 6 };
        let kind_score = if self.kinds.is_empty() { 0 } else { 2 };
        let model_specificity = self.models.iter().map(String::len).max().unwrap_or(0);
        let workflow_specificity = self.workflows.iter().map(String::len).max().unwrap_or(0);
        provider_score
            + model_score
            + workflow_score
            + kind_score
            + model_specificity
            + workflow_specificity
    }
}

#[derive(Debug, Deserialize)]
struct ModelPromptCatalog {
    #[serde(default)]
    profiles: Vec<ModelPromptProfile>,
}

static MODEL_PROMPTS: OnceLock<ModelPromptCatalog> = OnceLock::new();
const MODEL_PROMPT_CATALOG: &str = include_str!("../../../config/model-prompts.yaml");

fn model_prompt_catalog() -> &'static ModelPromptCatalog {
    MODEL_PROMPTS.get_or_init(|| {
        serde_yaml::from_str(MODEL_PROMPT_CATALOG)
            .expect("config/model-prompts.yaml 必须是合法 YAML")
    })
}

pub fn model_prompt_profiles() -> &'static [ModelPromptProfile] {
    &model_prompt_catalog().profiles
}

/// 按实际路由选择最具体的模型提示词模板/参数 schema。
pub fn select_model_prompt_profile(
    target: Option<&PromptTarget>,
) -> Option<&'static ModelPromptProfile> {
    let target = target?;
    model_prompt_profiles()
        .iter()
        .filter(|profile| profile.supports(target))
        .max_by_key(|profile| profile.specificity())
}

/// 只保留 profile 声明允许且通过范围/枚举校验的 AI 推荐参数。
pub fn validate_profile_parameters(
    profile: Option<&ModelPromptProfile>,
    raw: &Value,
) -> Map<String, Value> {
    let mut out = Map::new();
    let (Some(profile), Some(object)) = (profile, raw.as_object()) else {
        return out;
    };
    for spec in &profile.parameters {
        if let Some(value) = object.get(&spec.key) {
            if let Some(valid) = spec.validate(value) {
                out.insert(spec.key.clone(), valid);
            }
        }
    }
    out
}

/// 实测里最常见的风格参考帧污染是文字/伪文字/水印；未明确要求画内文字时
/// 自动并入 negative（有独立 negative 字段就走字段，没有就追加“避免：”）。
pub const VISUAL_TEXT_GUARD_NEGATIVE_ZH: &[&str] = &[
    "可读文字",
    "伪文字乱码",
    "水印",
    "品牌标志",
    "UI 控件",
    "分镜边框",
    "签名",
];
pub const VISUAL_TEXT_GUARD_NEGATIVE_EN: &[&str] = &[
    "readable text",
    "garbled or pseudo text",
    "watermark",
    "brand logo",
    "UI controls",
    "storyboard borders",
    "signature",
];

pub fn visual_text_guard_terms(zh: bool) -> &'static [&'static str] {
    if zh {
        VISUAL_TEXT_GUARD_NEGATIVE_ZH
    } else {
        VISUAL_TEXT_GUARD_NEGATIVE_EN
    }
}

/// 合并负向词并按大小写不敏感去重；用于模型 skill 的自动注入与网关兜底。
pub fn merge_negative_terms(existing: &str, extra: &[&str]) -> String {
    let mut terms: Vec<String> = existing
        .split([',', '，', '\n'])
        .map(str::trim)
        .filter(|term| !term.is_empty())
        .map(str::to_string)
        .collect();
    let lower = existing.to_lowercase();
    for term in extra {
        let term = term.trim();
        if term.is_empty() {
            continue;
        }
        let term_lower = term.to_lowercase();
        if lower.contains(&term_lower) || terms.iter().any(|item| item.to_lowercase() == term_lower)
        {
            continue;
        }
        terms.push(term.to_string());
    }
    terms.join("，")
}

pub fn prompt_contains_cjk(text: &str) -> bool {
    text.chars().any(|ch| {
        matches!(
            ch as u32,
            0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF
        )
    })
}

#[derive(Debug, Deserialize)]
struct PromptSkillCatalog {
    #[serde(default)]
    skills: Vec<PromptSkill>,
}

static PROMPT_SKILLS: OnceLock<PromptSkillCatalog> = OnceLock::new();

const PROMPT_SKILL_CATALOG: &str = include_str!("../../../config/prompt-skills/catalog.yaml");

fn prompt_skill_catalog() -> &'static PromptSkillCatalog {
    PROMPT_SKILLS.get_or_init(|| {
        serde_yaml::from_str(PROMPT_SKILL_CATALOG)
            .expect("config/prompt-skills/catalog.yaml 必须是合法 YAML")
    })
}

/// 当前编入二进制的模型提示词 skills；任务详情会显示选中的 skill id 与来源。
pub fn prompt_skills() -> &'static [PromptSkill] {
    &prompt_skill_catalog().skills
}

/// 按实际调用的 provider / model / 作业类型选择最匹配的提示词 skill。
pub fn select_prompt_skill(target: Option<&PromptTarget>) -> Option<&'static PromptSkill> {
    let skills = prompt_skills();
    let Some(target) = target else {
        return skills.iter().find(|skill| skill.id == "generic-media");
    };
    let model = target.model.to_ascii_lowercase();
    let kind = target.kind.as_str();
    skills
        .iter()
        .filter(|skill| skill.kinds.is_empty() || skill.kinds.iter().any(|item| item == kind))
        .filter(|skill| {
            skill.providers.is_empty()
                || skill
                    .providers
                    .iter()
                    .any(|item| item.eq_ignore_ascii_case(&target.provider))
        })
        .filter(|skill| {
            let model_matches = skill.models.is_empty()
                || skill
                    .models
                    .iter()
                    .any(|pattern| model.contains(&pattern.to_ascii_lowercase()));
            let workflow_matches = skill.workflows.is_empty()
                || target.workflow_ref.as_deref().is_some_and(|workflow| {
                    let workflow = workflow.to_ascii_lowercase();
                    skill
                        .workflows
                        .iter()
                        .any(|pattern| workflow.contains(&pattern.to_ascii_lowercase()))
                });
            // 同时声明 models 和 workflows 的 skill（本地内置 SD/SDXL/SD3.5 工作流）
            // 只要模型名或 workflow_ref 任一命中即可，这样用户自定义权重文件名
            // （如 my-checkpoint.safetensors）也能按 sd15_i2i 选中正确方言。
            if !skill.models.is_empty() && !skill.workflows.is_empty() {
                model_matches || workflow_matches
            } else {
                model_matches && workflow_matches
            }
        })
        .max_by_key(|skill| {
            let provider_score = if skill.providers.is_empty() { 0 } else { 8 };
            let model_score = if skill.models.is_empty() { 0 } else { 4 };
            let workflow_score = if skill.workflows.is_empty() { 0 } else { 6 };
            let kind_score = if skill.kinds.is_empty() { 0 } else { 2 };
            let model_specificity = skill.models.iter().map(String::len).max().unwrap_or(0);
            let workflow_specificity = skill.workflows.iter().map(String::len).max().unwrap_or(0);
            provider_score
                + model_score
                + workflow_score
                + kind_score
                + model_specificity
                + workflow_specificity
        })
}

#[derive(Debug, Clone, PartialEq)]
pub struct PromptRefineOutcome {
    pub prompt: String,
    /// AI 根据模型 profile 推荐的结构化细节参数（未校验；执行器会按 profile 校验后再应用）。
    pub parameters: Value,
    pub rounds: Vec<PromptRefineRound>,
    pub model: String,
    pub usage: UsageStats,
    pub skill_id: Option<String>,
    pub skill_title: Option<String>,
    pub skill_source_kind: Option<String>,
    pub skill_source_url: Option<String>,
    pub session_id: Option<String>,
    /// 优化器判断出的用户意图与侧重点；模型未返回时为 None。
    pub intent: Option<PromptIntent>,
    /// 模型请求并经用户回答的澄清记录（问题 => 用户选择）。
    pub clarifications: Vec<String>,
}

#[derive(Clone)]
pub struct PromptRefiner {
    routes: Arc<dyn ModelRouteResolver>,
    gateway: Arc<dyn ModelGateway>,
    costs: Arc<CostService>,
    sessions: Option<Arc<dyn AgentRepo>>,
    user_asks: Option<Arc<dyn UserAskGate>>,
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
            sessions: None,
            user_asks: None,
        }
    }

    /// 装配会话仓储后，每个任务会拥有独立、无工具的提示词子会话。
    pub fn with_sessions(mut self, sessions: Arc<dyn AgentRepo>) -> Self {
        self.sessions = Some(sessions);
        self
    }

    /// 意图确实不明确时，允许提示词优化器通过现有 ask_user 挂起队列向用户确认；
    /// 没有装配网关、用户取消或超时都按最合理假设继续优化。
    pub fn with_user_asks(mut self, gate: Arc<dyn UserAskGate>) -> Self {
        self.user_asks = Some(gate);
        self
    }

    pub async fn refine(
        &self,
        project_id: ProjectId,
        base_prompt: &str,
        context: Option<&str>,
        rounds: u32,
        subject: &str,
    ) -> Result<PromptRefineOutcome, AppError> {
        self.refine_for_target(
            project_id,
            base_prompt,
            context,
            rounds,
            subject,
            None,
            None,
            None,
        )
        .await
    }

    /// 在首版参数与用户修改合并结果上，让文本模型按修改要求重设整套参数。
    ///
    /// 没有可用的 `models/text` 时保留确定性合并结果；一旦存在模型路由，就必须经过
    /// `CostService` 门禁和真实网关，不能静默跳过。
    pub async fn reset_rework_parameters(
        &self,
        project_id: ProjectId,
        asset_kind: &str,
        original: &Value,
        candidate: &Value,
        request: &str,
        subject: &str,
    ) -> Result<Value, AppError> {
        let routes = self
            .routes
            .resolve_candidates_for(project_id, &ModelRouteRequirement::for_kind(JobKind::Text))
            .map_err(AppError::internal)?;
        if routes.is_empty() {
            return Ok(candidate.clone());
        }
        let prompt = build_rework_parameters_prompt(asset_kind, original, candidate, request);
        let mut failures = Vec::new();
        for route in routes {
            let ticket = self
                .costs
                .authorize_text(
                    &route,
                    "审阅修改参数重设",
                    prompt.chars().count(),
                    REWORK_PARAMETER_OUTPUT_TOKENS,
                    format!("review-rework:{subject}"),
                    Some(project_id),
                )
                .await?;
            let (raw, usage) = match self
                .gateway
                .chat_with_usage(&route, &prompt, REWORK_PARAMETER_OUTPUT_TOKENS)
                .await
            {
                Ok(value) => value,
                Err(error) => {
                    self.costs.release(&ticket);
                    failures.push(format!("{}: {error}", route.model));
                    continue;
                }
            };
            self.costs.settle(&ticket, usage)?;
            let mut generated = parse_parameter_object(&raw)?;
            if let Some(object) = generated.as_object_mut() {
                if object
                    .get("prompt")
                    .and_then(Value::as_str)
                    .is_some_and(|prompt| prompt.trim().is_empty())
                {
                    object.remove("prompt");
                }
            }
            let merged = crate::review::merge_generation_parameters(candidate, Some(&generated));
            let mut merged = crate::review::merge_generation_parameters(original, Some(&merged));
            // 用户在参数面板里下拉选择的新渠道/模型优先级最高，AI 不能改回旧值；
            // 候选参数没写时沿用首版，只有首版也没有渠道/模型时才允许 AI 决定。
            if let Some(object) = merged.as_object_mut() {
                for key in ["provider", "model"] {
                    if let Some(value) = candidate
                        .get(key)
                        .or_else(|| original.get(key))
                        .filter(|value| value.as_str().is_some_and(|text| !text.trim().is_empty()))
                    {
                        object.insert(key.to_string(), value.clone());
                    }
                }
            }
            return sdw_domain::review::validate_rework_parameters(
                sdw_domain::review::ReviewAction::Rework,
                Some(merged),
            )?
            .ok_or_else(|| {
                AppError::Domain(sdw_domain::DomainError::validation(
                    "AI 未返回可用的修改参数对象",
                ))
            });
        }
        Err(AppError::unavailable(format!(
            "文本模型候选均不可用，未重设修改参数：{}",
            failures.join("；")
        )))
    }

    /// 任务级提示词细化：
    /// - 绑定任务专属 `prompt_session_id`，多轮改版沿用同一上下文；
    /// - 子会话没有工具，只做提示词编辑；
    /// - 按用户请求的轮数执行，保持原意，不靠扩写凑长度。
    #[allow(clippy::too_many_arguments)]
    pub async fn refine_for_target(
        &self,
        project_id: ProjectId,
        base_prompt: &str,
        context: Option<&str>,
        rounds: u32,
        subject: &str,
        target: Option<PromptTarget>,
        session_id: Option<AgentSessionId>,
        revision_request: Option<&str>,
    ) -> Result<PromptRefineOutcome, AppError> {
        self.refine_for_target_with_instruction(
            project_id,
            base_prompt,
            context,
            rounds,
            subject,
            target,
            session_id,
            revision_request,
            None,
        )
        .await
    }

    /// 与 `refine_for_target` 相同，但可附加不可违反的画面约束（例如图生图必须
    /// 保留底图人物身份和姿势，只允许模型补全风格、材质、光影与细节）。
    #[allow(clippy::too_many_arguments)]
    pub async fn refine_for_target_with_instruction(
        &self,
        project_id: ProjectId,
        base_prompt: &str,
        context: Option<&str>,
        rounds: u32,
        subject: &str,
        target: Option<PromptTarget>,
        session_id: Option<AgentSessionId>,
        revision_request: Option<&str>,
        extra_instruction: Option<&str>,
    ) -> Result<PromptRefineOutcome, AppError> {
        self.refine_internal(
            project_id,
            base_prompt,
            None,
            context,
            rounds,
            subject,
            target,
            session_id,
            revision_request,
            extra_instruction,
            None,
        )
        .await
    }

    /// 图片/视频作业的豆包式自动提示词优化：
    ///
    /// `draft_prompt` 是确定性四段拼装后的草稿，`source_request` 是用户本次原始要求。
    /// 文本模型以原始要求为最高优先级扩写成自然、具体、可直接生成的高质量提示词，
    /// 逐点覆盖主体/动作/场景/颜色/构图/风格/文字等要求，不丢失用户要点。
    #[allow(clippy::too_many_arguments)]
    pub async fn optimize_media_prompt(
        &self,
        project_id: ProjectId,
        source_request: &str,
        draft_prompt: &str,
        context: Option<&str>,
        rounds: u32,
        subject: &str,
        target: Option<PromptTarget>,
        session_id: Option<AgentSessionId>,
        revision_request: Option<&str>,
        extra_instruction: Option<&str>,
    ) -> Result<PromptRefineOutcome, AppError> {
        self.optimize_media_prompt_with_visual_brief(
            project_id,
            source_request,
            draft_prompt,
            context,
            rounds,
            subject,
            target,
            session_id,
            revision_request,
            extra_instruction,
            None,
        )
        .await
    }

    /// 与 `optimize_media_prompt` 相同，但可附带视觉模型生成的参考图/底图可见内容简报。
    /// 带图优化只是给文本优化器补充“图中实际看到了什么”，用户原始要求仍是最高优先级。
    #[allow(clippy::too_many_arguments)]
    pub async fn optimize_media_prompt_with_visual_brief(
        &self,
        project_id: ProjectId,
        source_request: &str,
        draft_prompt: &str,
        context: Option<&str>,
        rounds: u32,
        subject: &str,
        target: Option<PromptTarget>,
        session_id: Option<AgentSessionId>,
        revision_request: Option<&str>,
        extra_instruction: Option<&str>,
        visual_brief: Option<&str>,
    ) -> Result<PromptRefineOutcome, AppError> {
        self.refine_internal(
            project_id,
            draft_prompt,
            Some(source_request),
            context,
            rounds,
            subject,
            target,
            session_id,
            revision_request,
            extra_instruction,
            visual_brief,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn refine_internal(
        &self,
        project_id: ProjectId,
        base_prompt: &str,
        source_request: Option<&str>,
        context: Option<&str>,
        rounds: u32,
        subject: &str,
        target: Option<PromptTarget>,
        session_id: Option<AgentSessionId>,
        revision_request: Option<&str>,
        extra_instruction: Option<&str>,
        visual_brief: Option<&str>,
    ) -> Result<PromptRefineOutcome, AppError> {
        let base = base_prompt.trim().to_string();
        if base.is_empty() {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "待细化的提示词不能为空",
            )));
        }
        let skill = select_prompt_skill(target.as_ref());
        let skill_fields = prompt_skill_fields(skill);
        let dialect = skill
            .map(PromptSkill::prompt_dialect)
            .unwrap_or(PromptDialect::Natural);
        if rounds == 0 {
            return Ok(PromptRefineOutcome {
                prompt: base,
                parameters: Value::Object(Map::new()),
                rounds: Vec::new(),
                model: "none".into(),
                usage: UsageStats::default(),
                skill_id: skill_fields.0,
                skill_title: skill_fields.1,
                skill_source_kind: skill_fields.2,
                skill_source_url: skill_fields.3,
                session_id: session_id.map(|id| id.to_string()),
                intent: None,
                clarifications: Vec::new(),
            });
        }
        let routes = self
            .routes
            .resolve_candidates_for(project_id, &ModelRouteRequirement::for_kind(JobKind::Text))
            .map_err(AppError::internal)?;
        if routes.is_empty() {
            return Err(AppError::unavailable(
                "未配置 models/text，无法让 AI 自动优化提示词",
            ));
        }

        let mut current = base.clone();
        let mut current_parameters = Map::new();
        let mut history = Vec::new();
        let mut total_usage = UsageStats::default();
        let mut intent: Option<PromptIntent> = None;
        let mut clarifications: Vec<String> = Vec::new();
        let requested_rounds = rounds.clamp(1, PROMPT_HARD_MAX_ROUNDS);
        let mut transcript = self.load_prompt_session(project_id, session_id, subject)?;
        if transcript.is_empty() {
            let message = AgentMessage::user(
                session_id.unwrap_or_default(),
                format!("任务提示词：\n{base}"),
            )?;
            self.append_prompt_message(session_id, &message)?;
            transcript.push(message);
        }
        let revision = revision_request
            .map(str::trim)
            .filter(|text| !text.is_empty());
        if let Some(revision) = revision {
            let message = AgentMessage::user(
                session_id.unwrap_or_default(),
                format!("用户提出新的改版要求：\n{revision}"),
            )?;
            self.append_prompt_message(session_id, &message)?;
            transcript.push(message);
        }

        let mut round = 0u32;
        let mut used_model = routes[0].model.clone();
        // 同一次提示词优化只向用户澄清一次；后续轮次直接按已得到的回答和最佳猜测继续，
        // 不反复弹同一类选择题。
        let mut asked_clarification = false;
        while round < requested_rounds && round < PROMPT_HARD_MAX_ROUNDS {
            round += 1;
            let media_optimizer = target
                .as_ref()
                .is_some_and(|target| matches!(target.kind, JobKind::Image | JobKind::Video));
            let focus = if media_optimizer {
                media_refine_focus(round, requested_rounds, dialect)
            } else {
                refine_focus(round, requested_rounds)
            };
            let mut round_usage = UsageStats::default();
            let (model, output, parameters) = 'round_attempt: loop {
                let prompt = build_refine_prompt(
                    &current,
                    source_request,
                    context,
                    &focus,
                    round,
                    requested_rounds,
                    target.as_ref(),
                    skill,
                    &transcript,
                    extra_instruction,
                    visual_brief,
                );
                let mut failures = Vec::new();
                let mut succeeded = None;
                for route in &routes {
                    // 本地扩散模型必须拿到纯英文视觉提示词；如果文本模型仍输出中文或
                    // 空内容，同一路由再纠正一次，避免中文提示词被送进 CLIP。
                    for attempt in 0..=1u32 {
                        let attempt_prompt = if attempt == 0 {
                            prompt.clone()
                        } else if media_optimizer {
                            format!(
                                "{prompt}\n\n【上一次输出不合格，必须重写】\n上一次输出不符合要求（prompt 字段为空、包含中文/标签/解释/负面词/元指令，或 JSON 不合法）。请严格按【输出格式】只输出一个合法 JSON 对象，prompt 字段必须是可用的正向视觉提示词（本地扩散模型必须是纯英文）；不要出现不合规内容，不要编号/标题/解释/负面词，不要写“图1/底图/编辑要求/保持底图”等元指令。\n"
                            )
                        } else {
                            format!(
                                "{prompt}\n\n【上一次输出不合格，必须重写】\n上一次输出不是可用的提示词正文（可能包含标签、解释、负面词或空内容）。请严格只输出优化后的提示词正文：不要编号/标题/解释/负面词。\n"
                            )
                        };
                        let ticket = self
                            .costs
                            .authorize_text(
                                route,
                                format!("提示词优化（第 {round}/{requested_rounds} 轮）"),
                                attempt_prompt.chars().count(),
                                PROMPT_REFINE_OUTPUT_TOKENS,
                                subject.to_string(),
                                Some(project_id),
                            )
                            .await?;
                        match self
                            .gateway
                            .chat_with_usage(route, &attempt_prompt, PROMPT_REFINE_OUTPUT_TOKENS)
                            .await
                        {
                            Ok((raw, usage)) => {
                                self.costs.settle(&ticket, usage)?;
                                round_usage.prompt_tokens += usage.prompt_tokens;
                                round_usage.completion_tokens += usage.completion_tokens;
                                round_usage.media_seconds += usage.media_seconds;
                                round_usage.characters += usage.characters;
                                let meta = if media_optimizer {
                                    parse_media_output_meta(&raw)
                                } else {
                                    MediaOutputMeta::default()
                                };
                                if let Some(parsed_intent) = meta.intent.clone() {
                                    intent =
                                        Some(merge_prompt_intent(intent.take(), parsed_intent));
                                }
                                let (candidate, candidate_parameters) =
                                    postprocess_media_output_parsed(
                                        &raw,
                                        source_request,
                                        media_optimizer,
                                        dialect,
                                    );
                                if media_optimizer
                                    && dialect == PromptDialect::DiffusionTags
                                    && !diffusion_output_valid(&candidate)
                                {
                                    failures.push(format!(
                                        "{}: 输出不是可用的纯英文正向提示词",
                                        route.model
                                    ));
                                    continue;
                                }
                                if media_optimizer && !asked_clarification {
                                    if let Some(clarification) = meta.clarification {
                                        if let Some(answer) = self
                                            .ask_prompt_clarification(
                                                project_id,
                                                session_id,
                                                &clarification,
                                            )
                                            .await
                                        {
                                            let text = format!(
                                                "用户澄清补充（回答提示词优化提问：{}）：\n{}",
                                                clarification.question, answer
                                            );
                                            let message = AgentMessage::user(
                                                session_id.unwrap_or_default(),
                                                text,
                                            )?;
                                            self.append_prompt_message(session_id, &message)?;
                                            transcript.push(message);
                                            clarifications.push(format!(
                                                "{} => {}",
                                                clarification.question, answer
                                            ));
                                            asked_clarification = true;
                                            continue 'round_attempt;
                                        }
                                    }
                                }
                                succeeded =
                                    Some((route.model.clone(), candidate, candidate_parameters));
                                break;
                            }
                            Err(error) => {
                                self.costs.release(&ticket);
                                failures.push(format!("{}: {error}", route.model));
                                break;
                            }
                        }
                    }
                    if succeeded.is_some() {
                        break;
                    }
                }
                let Some(succeeded) = succeeded else {
                    return Err(AppError::unavailable(format!(
                        "文本模型候选均不可用，提示词优化失败：{}",
                        failures.join("；")
                    )));
                };
                break 'round_attempt succeeded;
            };
            used_model = model;
            total_usage.prompt_tokens += round_usage.prompt_tokens;
            total_usage.completion_tokens += round_usage.completion_tokens;
            total_usage.media_seconds += round_usage.media_seconds;
            total_usage.characters += round_usage.characters;

            if !output.is_empty() {
                current = output.clone();
            }
            for (key, value) in parameters {
                current_parameters.insert(key, value);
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
        let assistant_message =
            AgentMessage::assistant(session_id.unwrap_or_default(), current.clone(), Vec::new())?;
        self.append_prompt_message(session_id, &assistant_message)?;
        Ok(PromptRefineOutcome {
            prompt: current,
            parameters: Value::Object(current_parameters),
            rounds: history,
            model: used_model,
            usage: total_usage,
            skill_id: skill_fields.0,
            skill_title: skill_fields.1,
            skill_source_kind: skill_fields.2,
            skill_source_url: skill_fields.3,
            session_id: session_id.map(|id| id.to_string()),
            intent,
            clarifications,
        })
    }

    async fn ask_prompt_clarification(
        &self,
        project_id: ProjectId,
        session_id: Option<AgentSessionId>,
        clarification: &PromptClarification,
    ) -> Option<String> {
        let gate = self.user_asks.as_ref()?;
        let ask = UserAsk {
            id: String::new(),
            session_id: session_id.unwrap_or_default(),
            project_id: Some(project_id),
            kind: "prompt_refine".into(),
            question: clarification.question.clone(),
            detail: clarification.detail.clone(),
            options: clarification.options.clone(),
            multiple: clarification.multiple,
            allow_cancel: true,
            created_at: sdw_domain::time::now_ms(),
        };
        let answer = tokio::time::timeout(
            std::time::Duration::from_secs(PROMPT_CLARIFY_TIMEOUT_SECS),
            gate.ask(ask),
        )
        .await
        .ok()?;
        if answer.cancelled || answer.selected.is_empty() {
            return None;
        }
        let mut parts = Vec::new();
        for value in &answer.selected {
            if let Some(option) = clarification
                .options
                .iter()
                .find(|option| &option.value == value)
            {
                let description = option.description.trim();
                if description.is_empty() {
                    parts.push(option.label.clone());
                } else {
                    parts.push(format!("{}（{}）", option.label, description));
                }
            } else if !value.trim().is_empty() {
                parts.push(value.trim().to_string());
            }
        }
        (!parts.is_empty()).then(|| parts.join("；"))
    }

    fn load_prompt_session(
        &self,
        project_id: ProjectId,
        session_id: Option<AgentSessionId>,
        subject: &str,
    ) -> Result<Vec<AgentMessage>, AppError> {
        let Some((sessions, session_id)) = self.sessions.as_ref().zip(session_id) else {
            return Ok(Vec::new());
        };
        if let Some(existing) = sessions
            .get_session(&session_id)
            .map_err(|error| AppError::internal(format!("读取提示词子会话失败: {error}")))?
        {
            if existing.identity != PROMPT_REFINER_IDENTITY {
                return Err(AppError::Domain(sdw_domain::DomainError::validation(
                    "提示词子会话标识与普通 Agent 会话冲突",
                )));
            }
            if existing.project_id != Some(project_id) {
                return Err(AppError::Domain(sdw_domain::DomainError::validation(
                    "提示词子会话不能跨工程复用",
                )));
            }
        } else {
            let title = format!(
                "提示词子会话 · {}",
                subject.chars().take(48).collect::<String>()
            );
            let mut session =
                AgentSession::new(session_id, Some(project_id), Some(title.as_str()))?;
            session.identity = PROMPT_REFINER_IDENTITY.to_string();
            sessions
                .insert_session(&session)
                .map_err(|error| AppError::internal(format!("创建提示词子会话失败: {error}")))?;
        }
        sessions
            .messages(&session_id, PROMPT_SESSION_MESSAGE_LIMIT)
            .map_err(|error| AppError::internal(format!("读取提示词子会话消息失败: {error}")))
    }

    fn append_prompt_message(
        &self,
        session_id: Option<AgentSessionId>,
        message: &AgentMessage,
    ) -> Result<(), AppError> {
        let Some((sessions, _)) = self.sessions.as_ref().zip(session_id) else {
            return Ok(());
        };
        sessions
            .append_message(message)
            .map_err(|error| AppError::internal(format!("写入提示词子会话失败: {error}")))
    }
}

fn build_rework_parameters_prompt(
    asset_kind: &str,
    original: &Value,
    candidate: &Value,
    request: &str,
) -> String {
    let original = serde_json::to_string_pretty(original).unwrap_or_else(|_| "{}".to_string());
    let candidate = serde_json::to_string_pretty(candidate).unwrap_or_else(|_| "{}".to_string());
    let request = if request.trim().is_empty() {
        "在保持原画面意图的前提下，合理优化生成参数"
    } else {
        request.trim()
    };
    format!(
        "你是 SDWorkflow 的生成参数编辑器。请根据用户的修改要求，在“用户合并参数”的基础上\
         重新设置一套完整、可直接执行且彼此一致的生成参数。\n\
         要求：\n\
         1. 只输出一个 JSON 对象，不要 Markdown 代码块、解释或额外文字。\n\
         2. 保留首版已确认的主体、风格、分辨率、时长和镜头参数，只按修改要求调整；\
            provider 与 model 优先沿用“用户合并参数”里的值（用户可在界面下拉切换模型），\
            不要擅自切回旧值或换成别的模型，只有用户修改要求明确要求切换时才可改变。\n\
         3. 不要输出 api_key、token、secret、password、project_id、scope、job_id 等敏感或系统字段。\n\
         4. width/height 为 1-8192，fps 为 1-120，steps 为 1-10000，duration_s 为 0.1-3600，\
            cfg 为大于 0 且不超过 100，seed 为非负整数，count/n 为 1-64。\n\
         5. 用户已改动的值应作为意图保留；若与修改要求冲突，再做最小必要调整。\n\n\
         素材类型：{asset_kind}\n\
         用户修改要求：{request}\n\n\
         首版生成参数：\n{original}\n\n\
         用户合并参数：\n{candidate}\n"
    )
}

fn parse_parameter_object(raw: &str) -> Result<Value, AppError> {
    let mut text = raw.trim();
    if let Some(rest) = text.strip_prefix("```") {
        text = rest
            .split_once('\n')
            .map(|(_, body)| body)
            .unwrap_or(rest)
            .trim();
        if let Some(body) = text.strip_suffix("```") {
            text = body.trim();
        }
    }
    let value: Value = serde_json::from_str(text).map_err(|error| {
        AppError::Domain(sdw_domain::DomainError::validation(format!(
            "AI 返回的修改参数不是合法 JSON: {error}"
        )))
    })?;
    if !value.is_object() {
        return Err(AppError::Domain(sdw_domain::DomainError::validation(
            "AI 返回的修改参数必须是 JSON 对象",
        )));
    }
    Ok(value)
}

fn refine_focus(round: u32, rounds: u32) -> String {
    if rounds == 1 {
        return "忠实保留用户的主体、动作、场景、画风与限制条件；只补齐目标模型可执行所必需的必要细节，不要擅自新增用户未要求的主体、服装、道具、文字或画风。".into();
    }
    match round {
        1 => "第一轮：把用户要求整理成目标模型可直接执行的提示词；只补充必要且不改变原意的视觉细节，不要增加用户没有提出的新元素。".into(),
        2 => "第二轮：审阅上一轮，删除与用户原始要求冲突、重复或擅自扩写的部分，保持简洁准确，输出最终提示词。".into(),
        _ if round <= rounds => "审校轮：再次核对用户原始要求是否被完整保留，删除多余扩写和冲突描述，输出可直接提交给目标模型的最终提示词。".into(),
        _ => "审校轮：保持用户原始要求不变，输出最终提示词。".into(),
    }
}

/// 图片/视频自动优化轮次目标：像豆包提示词优化一样把用户要点扩写成具体画面，
/// 第二轮专门逐点查漏，而不是把第一轮写出的细节删掉。
fn media_refine_focus(round: u32, rounds: u32, dialect: PromptDialect) -> String {
    if dialect == PromptDialect::DiffusionTags {
        if rounds == 1 {
            return "先判断用户意图与最看重的方面，再把用户原始要求（包括中文要求）完整翻译并改写成目标画面的英文正向视觉提示词：在模型长度上限内，用户侧重点相关的目标主体、目标风格/媒介、替换后的服装/背景/物体状态与可见细节要写得尽量具体详细；用英文逗号分隔短语，核心内容放最前面，不得保留中文、不得写编辑指令/保留清单/否定句/负面词，不得新增用户未提到的元素。".into();
        }
        return match round {
            1 => "第一轮：先判断用户意图与侧重点，把用户要求（包括中文要求）完整翻译成英文正向视觉提示词，用户最看重的对象/属性/目标状态优先写到最具体，再补必要视觉细节；只输出英文，不要中文、编辑元指令、保留清单、否定句或负面词。".into(),
            2 => "第二轮：逐条对照用户原始要求检查英文提示词，补齐每处修改对应的英文目标状态，并在长度上限内把用户侧重点写得更具体可观察；删除任何中文、编号、解释、负面词、否定句、元指令和编造内容，合并重复短语并输出最终英文提示词。".into(),
            _ if round <= rounds => "审校轮：再次检查英文提示词是否完整覆盖用户要求且没有任何中文、元指令或负面词，输出最终英文提示词。".into(),
            _ => "审校轮：保持用户要求完整不变，输出纯英文最终提示词。".into(),
        };
    }
    if rounds == 1 {
        return "先判断用户意图与最看重的方面，再忠实保留用户原始要求里的每一个点，按用户侧重点把主体、动作、场景、构图、光线、色彩、材质和风格扩写成尽量详细、具体、可观察、可直接生成的高质量画面描述；用户强调的部分要写足写细，可以补充与用户意图一致的细节，但不得新增用户未要求的主体、道具、剧情或文字，也不要用空泛词或同义重复凑字数。".into();
    }
    match round {
        1 => "第一轮：先判断用户意图与侧重点，再把用户原始要求逐点带入，按目标模型偏好的写法扩写成完整、具体、详细的提示词；用户最看重的方面优先写到最丰富，主体与关键动作放最前面，补充光线、构图、材质、色彩、氛围和细节，不得丢失、替换或模糊化任何用户要求。".into(),
        2 => "第二轮：逐条对照用户原始要求审查上一版，补齐漏掉的主体、数量、颜色、服装、动作、场景、道具、文字、禁止项、画幅和参考图分工；按用户侧重点补足更多具体可观察细节，合并重复和冲突，让画面语言更自然、更详细、更接近目标模型示例，输出最终提示词。禁止删除用户要求，也不要新增无关元素。".into(),
        _ if round <= rounds => "审校轮：再次逐条核对用户原始要求是否全部明确出现，补齐遗漏、合并冲突并优化画面表达，输出可直接提交给目标模型的最终提示词。".into(),
        _ => "审校轮：保持用户原始要求完整不变，输出最终提示词。".into(),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_refine_prompt(
    current: &str,
    source_request: Option<&str>,
    context: Option<&str>,
    focus: &str,
    round: u32,
    rounds: u32,
    target: Option<&PromptTarget>,
    skill: Option<&PromptSkill>,
    transcript: &[AgentMessage],
    extra_instruction: Option<&str>,
    visual_brief: Option<&str>,
) -> String {
    if target.is_some_and(|target| matches!(target.kind, JobKind::Image | JobKind::Video)) {
        return build_media_refine_prompt(
            current,
            source_request,
            context,
            focus,
            round,
            rounds,
            target,
            skill,
            transcript,
            extra_instruction,
            visual_brief,
        );
    }
    let context = context.map(str::trim).filter(|text| !text.is_empty());
    let mut prompt = String::new();
    prompt.push_str(
        "你是 SDWorkflow 的任务级提示词子会话。这个子会话没有工具，只负责把当前任务的提示词整理成可直接提交给媒体模型的形式；不要请求工具，也不要改变用户核心意图。\n",
    );
    prompt.push_str(&format!(
        "这是第 {round}/{rounds} 轮。\n本轮目标：{focus}\n"
    ));
    prompt.push_str(
        "先判断用户意图与侧重点：用户是在写新画面、修改画面、改角色/场景/风格/镜头，还是补充设定；明确哪些必须保留、哪些是用户最看重的方面，再据此优化描述。\n\
         硬约束：用户本次提示词是最高优先级；不要套模板或编造用户未提出的元素；保留人物、场景、画风、时代、镜头与限制条件。用户最看重的部分要尽量详细、具体、可观察地展开（越详细越好），其余部分准确简洁，不要用空泛词或同义重复凑字数。\n\
         输出必须按【风格】【角色】【镜头】【参数】四段拼装：风格段写画风/光线/色彩/材质；角色段写身份锚点（含明确年龄阶段与年龄感）与参考图编号；镜头段写主体动作/景别/运镜/站位/台词/声音；参数段写画幅/时长/画质/限制。不要输出项目受众、叙事结构、人物弧光等非画面元信息；不要输出标题、编号、Markdown、JSON 或引号。\n",
    );
    if let Some(instruction) = extra_instruction
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        prompt.push_str("\n【本次任务不可违反的画面约束】\n");
        prompt.push_str(instruction);
        prompt.push_str(
            "\n本轮目标如果与本约束冲突，必须以本约束为准；只允许在约束范围内补全细节。\n",
        );
    }
    if let Some(target) = target {
        prompt.push_str(&format!(
            "\n【目标模型】\n类型：{}\n渠道：{}\n模型：{}\n",
            target.kind.as_str(),
            target.provider,
            target.model
        ));
        if let Some(workflow_ref) = target
            .workflow_ref
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            prompt.push_str(&format!("工作流：{workflow_ref}\n"));
        }
    }
    if let Some(skill) = skill {
        prompt.push_str(&format!(
            "\n【模型提示词 skill：{} / {}】\n来源：{}（{}）\n",
            skill.id,
            skill.title,
            skill.source_kind,
            skill.source_urls.join(" , ")
        ));
        if skill.recommended_max_chars > 0 {
            prompt.push_str(&format!(
                "建议上限：约 {} 字符；在不超过上限的前提下保持简洁，不要为凑长度扩写。\n",
                skill.recommended_max_chars
            ));
        }
        if !skill.instructions.trim().is_empty() {
            prompt.push_str("\n【执行规范】\n");
            prompt.push_str(skill.instructions.trim());
            prompt.push('\n');
        }
        if !skill.template.trim().is_empty() {
            prompt.push_str("\n【推荐结构】\n");
            prompt.push_str(skill.template.trim());
            prompt.push('\n');
        }
    }
    if let Some(context) = context {
        prompt.push_str("\n【项目视觉设定（仅供画面参考，与用户本次要求冲突时以用户要求为准；不要把非视觉设定写进提示词）】\n");
        prompt.push_str(context);
        prompt.push('\n');
    }
    let transcript = render_session_transcript(transcript);
    if !transcript.is_empty() {
        prompt.push_str("\n【该任务专属子会话历史】\n");
        prompt.push_str(&transcript);
        prompt.push('\n');
    }
    prompt.push_str("\n【当前提示词】\n");
    prompt.push_str(current.trim());
    prompt.push('\n');
    prompt
}

/// 图片/视频的豆包式提示词优化提示词。
///
/// 与通用文字子会话不同：不再强制输出四段标签，而是要求自然语言、具体可观察、
/// 用户原始要求逐点覆盖，并只补充服务于用户意图的视觉细节。
#[allow(clippy::too_many_arguments)]
fn build_media_refine_prompt(
    current: &str,
    source_request: Option<&str>,
    context: Option<&str>,
    focus: &str,
    round: u32,
    rounds: u32,
    target: Option<&PromptTarget>,
    skill: Option<&PromptSkill>,
    transcript: &[AgentMessage],
    extra_instruction: Option<&str>,
    visual_brief: Option<&str>,
) -> String {
    let context = context.map(str::trim).filter(|text| !text.is_empty());
    let source_request = source_request
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let visual_brief = visual_brief.map(str::trim).filter(|text| !text.is_empty());
    let dialect = skill
        .map(PromptSkill::prompt_dialect)
        .unwrap_or(PromptDialect::Natural);
    let requires_english = skill.is_some_and(PromptSkill::requires_english_output);
    let max_chars = skill.map(|skill| skill.recommended_max_chars).unwrap_or(0);
    let profile = select_model_prompt_profile(target);
    let structured_parameters = profile.is_some_and(|profile| !profile.parameters.is_empty());
    let mut prompt = String::new();
    let output_schema = if structured_parameters {
        "{\"intent\":\"一句话概括用户意图\",\"focus_points\":[\"按优先级排列的用户侧重点\"],\"prompt\":\"最终提示词正文\",\"parameters\":{...},\"clarification\":{\"needed\":false,\"question\":\"\",\"detail\":\"\",\"options\":[]}}"
    } else {
        "{\"intent\":\"一句话概括用户意图\",\"focus_points\":[\"按优先级排列的用户侧重点\"],\"prompt\":\"最终提示词正文\",\"clarification\":{\"needed\":false,\"question\":\"\",\"detail\":\"\",\"options\":[]}}"
    };
    prompt.push_str(&format!(
        "你是 SDWorkflow 的媒体提示词优化器。你必须先判断用户意图与侧重点，再按用户最看重的方面详细优化素材描述和最终提示词。只输出一个合法 JSON 对象，格式为 {output_schema}；不要调用工具、不要解释、不要 Markdown 代码块或额外文字。\n"
    ));
    prompt.push_str(&format!(
        "这是第 {round}/{rounds} 轮。\n本轮目标：{focus}\n"
    ));
    if let Some(request) = source_request {
        prompt.push_str("\n【用户原始要求（最高优先级，必须逐点覆盖）】\n");
        prompt.push_str(request);
        prompt.push('\n');
    }
    prompt.push_str(
        "\n【第一步：先判断用户意图与侧重点（写提示词前必须先完成）】\n\
         1. 通读用户原始要求、会话历史、可见内容简报（若有）、项目视觉设定与确定性草稿，先判断用户真正想做什么：例如文生图、图生图编辑、换装、换背景、风格/媒介转换、人物或年龄一致性、修复去瑕疵、参考图融合、视频分镜等；区分明确要求、隐含意图、必须保留项、可自由发挥项与真正缺失的关键信息。\n\
         2. 找出用户最在意的侧重点并按优先级排序（例如人物身份/年龄/服装材质/场景氛围/光线/构图/动作/画风/画内文字/限制），写入 focus_points；用一句话概括核心意图写入 intent。后续提示词必须明显体现这些侧重点，而不是平均用力。\n\
         3. 只有在缺少会显著改变画面的关键信息、且无法从视觉简报/角色卡/项目设定/上下文合理推断时，才请求用户澄清：clarification.needed=true，给出一个清晰问题、补充说明和 2–5 个具体可点击选项（value 简短稳定，label 用清晰中文）；能从上下文合理推断就不要询问，clarification.needed=false。即使请求澄清，prompt 字段也必须先给出基于最合理假设的可用最佳版本。\n\
         4. 确定意图后，按用户侧重点优化素材描述与最终提示词：与用户侧重点直接相关的可见细节要尽可能详细、具体、可观察（形状结构、材质纹理、颜色层次、光影方向、空间关系、动作过程、表情变化、镜头参数等），越详细越好；可见内容简报（若有）、角色卡、项目设定中的相关细节要充分吸收并展开，不要只写概括词。未强调的部分保持准确简洁，不得编造未见事实，不得违反用户禁止项、人物一致性约束或目标模型长度/格式限制；模型有长度上限时，优先把用户侧重点写满写具体，其余压缩。\n",
    );
    if let Some(brief) = visual_brief {
        prompt.push_str(
            "\n【参考图视觉简报（由视觉模型实际查看底图/参考图后生成，只记录可见事实）】\n",
        );
        prompt.push_str(brief);
        prompt.push('\n');
        if dialect == PromptDialect::DiffusionTags {
            prompt.push_str(
                "使用规则：先按用户意图筛选简报中与本次编辑直接相关、尤其与用户侧重点相关的可见主体、旧对象、属性、材质、结构和衔接条件，并在最终英文提示词中写具体写细，不要压缩成笼统类别词；最终英文提示词仍只写用户要求的目标改动，不要把与改动无关的整张底图内容全部搬进提示词，也不要因为简报里出现某个元素就新增用户没要求的风格、场景、光线或道具。简报没有的内容一律禁止编造。\n",
            );
        } else {
            prompt.push_str(
                "使用规则：先按用户意图筛选简报中与用户侧重点直接相关的可见主体、服装、材质、表情、环境、旧对象或衔接条件，尽量详细写进修改后的目标描述，不要只写概括词；用户要求替换背景/场景/服装/物体时，简报只用于识别被替换的旧对象与主体衔接事实，不要把旧对象的属性带入替换后的新目标描述。用户没点名且与改动无关的底图内容不要逐项照抄；简报没有的内容一律禁止编造，也不能把简报当作新增元素的许可。\n",
            );
        }
    }
    prompt.push_str(
        "\n【人物与面部一致性（仅次于用户原始要求的最高优先级，覆盖后文冲突的精简要求）】\n",
    );
    if dialect == PromptDialect::DiffusionTags {
        prompt.push_str(
            "- 只要画面出现人物，最终英文提示词最前面必须写出可见主体人物的具体英文身份锚点（明确年龄阶段、脸型、五官/眉眼特征、肤色、发型/发色、体型、标志性服装与配饰），再写动作、场景或本次改动。\n\
             - 有角色卡、参考图文字或视觉模型提供的参考图简报时，只使用其中真实存在且可见的特征，不得编造未见细节；除非用户明确要求改变，否则不得改写人物身份、年龄阶段与年龄感、脸型五官、发型/发色、肤色、体型或标志性服装。\n\
             - 只换风格/媒介时也要保留简短主体身份锚点与年龄锚点防止换脸或年龄漂移；多人场景分别写清每个人的身份锚点与位置。任务没有任何人物外貌信息时不要凭空编造具体五官，只保留草稿/用户已给的主体身份描述。\n",
        );
    } else {
        prompt.push_str(
            "- 只要画面出现人物，必须把主体人物当作同一身份持续描述，并在最终提示词里明确写出可观察的人脸与人物身份锚点：年龄阶段与年龄感、脸型、五官比例与眉眼特征、鼻型、肤色、发型/发色/发际线、体型、标志性服装与配饰、妆造。\n\
             - 有角色卡、角色三视图、角色参考/脸锁、底图、首帧或视觉模型提供的参考图简报时，必须明确“图N 负责角色身份/人脸参考”，并优先对齐参考图中的脸型五官、发型、年龄阶段与年龄感、服装与配饰；这些可见锚点要直接写进提示词，不要只写“保持参考图一致/同一个人/保持一致”之类空泛表述，也不要编造参考材料里没有的外貌细节。\n\
             - 除用户明确要求改变人物身份、年龄阶段、脸型、发型、肤色、体型、服装主特征或表情动作外，不得改变人物身份、人脸特征、年龄阶段、发型、体型、服装主特征与配饰；换背景、换场景、换风格或改镜头都不等于换脸或改变年龄。\n\
             - 多人画面给每个角色稳定编号/称呼并分别写清各自人脸、人物锚点与年龄阶段，避免串脸、换人或混淆；视频、多镜头、组图必须沿用同一套角色锚点，保证主角人脸、发型、服装、配饰、年龄阶段和体态在各镜头间连续一致。\n",
        );
    }
    prompt.push_str(
        "\n【人物年龄（与人物身份同等重要，必须显式写出并严格保持）】\n\
         - 只要画面出现人物，必须把每个角色的年龄阶段写成明确锚点：中文用儿童/少年/青年/中年/老年等阶段或用户、角色卡、参考图、视觉简报明确给出的年龄段，英文用 child / teenager / young adult / middle-aged / elderly 等明确阶段（需要时加 20s、30s 等年龄段词）；可辅以面部成熟度、脸部轮廓、皮肤纹理、发际线/发色等可见线索，但不要只写“女性/男性/人物”含糊带过，也不要凭空猜测精确岁数。\n\
         - 除用户明确要求改变年龄外，换装、换背景、换场景、换风格、改镜头、扩图或补光都不得让人物变老、变年轻或跨年龄阶段（例如儿童画成少年、少女画成成熟女性、青年画成中年、中年画成老年、老人画成年轻人）；角色卡、底图、首帧或视觉简报已有年龄感时必须以它们为准。\n\
         - 多人画面分别写清每个人的年龄阶段；视频、多镜头和组图全程沿用同一套年龄锚点，保证各镜头人物年龄一致。\n\
         - 用户明确要求改变年龄（变年轻/变老/改年龄段等）时，按用户要求写出目标年龄阶段与相应可见变化，替换旧年龄描述，不要同时保留互相矛盾的旧年龄锚点。\n",
    );
    if dialect == PromptDialect::DiffusionTags {
        let max_note = if max_chars > 0 {
            format!("最终英文提示词不超过约 {max_chars} 字符（通常 30–80 个英文单词）；在不超过上限的前提下尽量写到最具体，用户侧重点相关的细节优先写满，核心主体、目标风格与本次改动放最前面。")
        } else {
            "最终英文提示词在不过度冗长的前提下尽量具体，通常约 30–80 个英文单词；用户侧重点相关的细节优先写满，核心主体、目标风格与本次改动放最前面。"
                .to_string()
        };
        let visual_rule = if visual_brief.is_some() {
            "视觉简报中的主体/环境只用来准确写出本次改动涉及的目标状态，不能据此虚构简报没有的人物、服装、背景、道具、文字或品牌，也不要把整张底图的所有细节都塞进提示词。\n"
        } else {
            "你看不到底图，禁止猜测或编造底图中未提及的人物、服装、背景、道具、文字或品牌。\n"
        };
        prompt.push_str(
            &format!(
            "\n【最高优先级输出规范：本地扩散模型（覆盖后文任何冲突要求）】\n\
             目标模型是本地 ComfyUI / Stable Diffusion 类扩散模型，只理解英文正向视觉提示词，不擅长中文、编辑指令、否定句和长段保留清单。必须严格遵守：\n\
             1. 最终输出只能是英文正向提示词，绝对不能出现任何中文字符（包括中文标点、中文括号或中英混写）。即使用户原始要求、确定性草稿、项目设定或子会话历史是中文，也必须完整翻译成英文后再输出。\n\
             2. 输出的是“目标画面”的英文视觉描述，不是对底图下的编辑指令：使用英文逗号分隔的视觉短语或简洁英文短句；不要输出编号指代（Image 1 / 图1）、base image、edit request、keep ... unchanged、do not / avoid / without / no ...、negative prompt、质量检查清单等元指令或否定句。负向词由系统单独以英文 negative 投递，你只负责正向画面。\n\
             3. 用户原始要求里的每处修改都必须体现在英文目标状态中；只写用户点名的对象、属性、风格或替换后的新状态，以及直接服务于该变化的具体视觉细节（媒介、笔触、材质、纹理、结构、色彩层次、光影/渲染）。在模型长度上限内，用户最侧重的对象/属性/目标状态要优先写到最具体、最丰富；用户没有提到的场景、背景、人物外形、服装、光线、色调、镜头、额外风格流派和泛泛 quality 套话一律不要新增或改写。\n\
             4. 编辑任务写法：只改风格/媒介时只写英文风格名 + 2–3 个可观察特征（如 oil painting, thick impasto brushstrokes, visible canvas texture），但必须按前文【人物与面部一致性】在最前面保留简短主体身份锚点；不要写 portrait style / natural lighting / soft shadows 等用户未要求的额外风格或光线；服装/背景/物体/角色替换写替换后的英文目标状态（如 red puffer jacket with quilted horizontal panels and stand collar）；移除物体时描述干净的目标画面，把禁止项留给系统 negative；不要把“保留姿势/构图/不裁切/其他不变”写成 same pose / same composition / keep unchanged 等英文画面词条，保留由系统去噪强度和底图潜空间负责。\n\
             {visual_rule}\
             5. 不要输出“避免/不要/负面词/negative prompt”列表，不要照抄草稿里的中文编辑模板，不要输出标题、解释、Markdown 或引号包裹（外层仅按【输出格式】要求输出 JSON）。\n"
            ),
        );
        prompt.push_str(&format!("长度要求：{max_note}\n"));
    } else {
        if requires_english {
            prompt.push_str("\n【输出语言】\n最终提示词必须使用英文输出；即使用户要求或草稿是中文，也要完整翻译成英文，不要中英混写。\n");
        }
        prompt.push_str(
            "\n【硬约束】\n\
             1. 用户原始要求是不可更改的意图：主体及数量、身份外貌、服装、颜色、动作、表情、交互、场景、时间天气、道具、构图机位、景别、运镜、风格媒介、参考图编号与保留/替换、画内文字原文、禁止项、画幅和时长，每一个明确点都必须在最终提示词里清楚出现，不得丢失、替换、弱化或只写笼统词；用户明确强调或最在意的方面要逐点展开成更细的可观察描述。\n\
             2. 只补充服务于用户要求的可观察视觉细节（形状结构、材质纹理、光线方向、色彩层次、空间关系、镜头参数、氛围、质感、动作过程），让画面更具体、更接近高质量商业生成效果；对用户侧重点相关的主体、动作、场景、构图、光线、色彩、材质与镜头要尽量详细具体、层次丰富（越详细越好）；绝不新增用户没有提出的主体、人物、道具、剧情、画风、文字、水印或品牌标识。\n\
             3. 使用自然流畅、具体可执行的描述性语言，把最重要主体和关键动作放最前面，再依次展开场景、构图、光线、色彩、风格、材质与细节；不要堆砌无意义标签，也不要用空泛形容词或同义重复凑字数，但用户侧重点相关的具体细节要尽量写足写细。\n\
             4. 禁止把“不要xxx/避免xxx”堆进正向正文：用正面可观察的目标特征描述想要的画面，负向约束由系统的 negative 字段处理。用户明确要求画内文字时，用引号保留原文并写明位置/样式；用户没有要求时不要添加文字、字幕、水印、logo 或 UI。\n\
             5. 有参考图时保留“图1/图2/图3”等编号及职责（底图、角色三视图、角色参考、场景、道具、风格），编号必须与实际发送顺序一致，写清保留什么、替换什么、作用区域。\n\
             6. 视频提示词按时间顺序写清动作与表情变化、景别/机位/运镜、场景光影连续性和声音设计；保留台词原文和台词后配音约束；单镜头只保留一种主要运镜。\n",
        );
    }
    if let Some(instruction) = extra_instruction
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        prompt.push_str("\n【本次任务不可违反的画面约束】\n");
        prompt.push_str(instruction);
        prompt.push_str(
            "\n本轮目标如果与本约束冲突，必须以本约束为准；只允许在约束范围内补全细节。\n",
        );
    }
    if let Some(target) = target {
        prompt.push_str(&format!(
            "\n【目标模型】\n类型：{}\n渠道：{}\n模型：{}\n",
            target.kind.as_str(),
            target.provider,
            target.model
        ));
        if let Some(workflow_ref) = target
            .workflow_ref
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            prompt.push_str(&format!("工作流：{workflow_ref}\n"));
        }
    }
    if let Some(skill) = skill {
        prompt.push_str(&format!(
            "\n【模型提示词 skill：{} / {}】\n来源：{}（{}）\n",
            skill.id,
            skill.title,
            skill.source_kind,
            skill.source_urls.join(" , ")
        ));
        if skill.recommended_max_chars > 0 {
            prompt.push_str(&format!(
                "目标模型建议长度：约 {} 字符以内；在建议长度内尽量具体，不要为凑长度扩写。\n",
                skill.recommended_max_chars
            ));
        }
        if skill.negative_max_chars() > 0 {
            prompt.push_str(&format!(
                "负向词由系统单独投递（上限 {} 字符），你只输出正向提示词正文，不要在正文里追加“避免：...”列表。\n",
                skill.negative_max_chars()
            ));
        }
        if !skill.instructions.trim().is_empty() {
            prompt.push_str("\n【目标模型执行规范】\n");
            prompt.push_str(skill.instructions.trim());
            prompt.push('\n');
        }
    }
    if let Some(profile) = profile {
        prompt.push_str(&format!(
            "\n【目标模型专属提示词模板：{} / {}（必须逐项填充）】\n{}\n必须用具体内容替换模板里的每个 [方括号栏目]，按模板栏目逐项写全，不要把栏目名或方括号原样输出。\n",
            profile.id,
            profile.title,
            profile.template.trim()
        ));
    }
    if let Some(context) = context {
        prompt.push_str("\n【项目视觉设定（只用于补充画面风格；与用户原始要求冲突时必须以用户原始要求为准，且不要把受众、叙事结构、人物弧光等非画面信息写进去）】\n");
        prompt.push_str(context);
        prompt.push('\n');
    }
    let transcript = render_session_transcript(transcript);
    if !transcript.is_empty()
        && transcript
            .lines()
            .any(|line| line.contains("用户提出新的改版要求") || line.contains("用户澄清补充"))
    {
        prompt.push_str("\n【该任务专属子会话历史（改版要求与用户澄清同样必须保留）】\n");
        prompt.push_str(&transcript);
        prompt.push('\n');
    }
    if dialect == PromptDialect::DiffusionTags {
        prompt.push_str("\n【确定性草稿（可能是中文或混有编辑模板，只作为用户要求与可用视觉细节的来源；请改写成纯英文目标画面提示词，不要照抄中文/元指令）】\n");
        prompt.push_str(current.trim());
    } else {
        prompt.push_str("\n【确定性草稿（已包含工程设定、风格卡、角色卡、参考图分工与负向词来源；优化表达时不得删掉用户要求，也不要原样复制【风格】【角色】【镜头】【参数】标签）】\n");
        prompt.push_str(current.trim());
    }
    if let (Some(profile), true) = (profile, structured_parameters) {
        prompt.push_str(
            "\n【模型细节参数自动设置（请根据用户意图、侧重点和最终提示词为模型推荐）】\n",
        );
        for spec in &profile.parameters {
            prompt.push_str(&spec.describe());
            prompt.push('\n');
        }
        prompt.push_str(
            "用户作业输入里已经显式给出的参数优先级最高，不要改；未显式给出的参数请直接给出你的推荐值。只能输出上面列出的键，不要输出 seed、width、height、negative 等未列出的字段。\n",
        );
    }
    prompt.push_str(
        "\n【输出格式（最高优先级，覆盖前文任何“不要输出 JSON”等描述）】\n\
         只输出一个合法 JSON 对象，不要 Markdown 代码块、解释或额外文字：\n",
    );
    if structured_parameters {
        prompt.push_str(
            "{\"intent\":\"一句话概括用户意图\",\"focus_points\":[\"按优先级排列的用户侧重点\"],\"prompt\":\"按模型模板逐项填好的最终正向提示词正文\",\"parameters\":{...},\"clarification\":{\"needed\":false,\"question\":\"\",\"detail\":\"\",\"options\":[]}}\n",
        );
        prompt.push_str(
            "parameters 只包含上面列出的键，值可省略表示沿用系统默认；prompt 字段必须是最新的最终提示词正文（不是草案、不是栏目名）。\n",
        );
    } else {
        prompt.push_str(
            "{\"intent\":\"一句话概括用户意图\",\"focus_points\":[\"按优先级排列的用户侧重点\"],\"prompt\":\"最终正向提示词正文\",\"clarification\":{\"needed\":false,\"question\":\"\",\"detail\":\"\",\"options\":[]}}\n",
        );
    }
    if dialect == PromptDialect::DiffusionTags {
        prompt.push_str(
            "其中 prompt 字段必须是纯英文、不能出现任何中文字符；intent、focus_points 与 clarification 可使用中文。\n",
        );
    } else {
        prompt.push_str(
            "其中 prompt 字段只写最终提示词正文；intent、focus_points 与 clarification 可使用中文。\n",
        );
    }
    prompt.push_str(
        "clarification.needed=true 时，question 必须是一句清晰问题，options 提供 2–5 个具体可点击选项（每项包含 value 与 label）；不需要澄清时必须输出 needed=false 且 options 留空。focus_points 为 1–5 条按优先级排序的具体侧重点。\n",
    );
    prompt
}

fn render_session_transcript(messages: &[AgentMessage]) -> String {
    let mut lines = Vec::new();
    for message in messages {
        let content = message.content.trim();
        if content.is_empty() {
            continue;
        }
        let role = match message.role {
            sdw_domain::agent::AgentRole::System => "系统",
            sdw_domain::agent::AgentRole::User => "任务要求",
            sdw_domain::agent::AgentRole::Assistant => "上一版",
            sdw_domain::agent::AgentRole::Tool => "工具结果",
        };
        let clipped: String = content.chars().take(PROMPT_SESSION_MESSAGE_CHARS).collect();
        lines.push(format!("[{role}]\n{clipped}"));
    }
    while lines.len() > 1 {
        let joined = lines.join("\n\n");
        if joined.chars().count() <= PROMPT_SESSION_TRANSCRIPT_CHARS {
            return joined;
        }
        lines.remove(0);
    }
    lines.join("\n\n")
}

fn prompt_skill_fields(
    skill: Option<&PromptSkill>,
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    (
        skill.map(|item| item.id.clone()),
        skill.map(|item| item.title.clone()),
        skill.map(|item| item.source_kind.clone()),
        skill.and_then(|item| item.source_urls.first().cloned()),
    )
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
        .trim_start_matches("优化后的提示词：")
        .trim_start_matches("优化后的提示词:")
        .trim_start_matches("提示词：")
        .trim_start_matches("提示词:")
        .trim()
        .trim_matches('"')
        .trim_matches('“')
        .trim_matches('”');
    text.chars().take(MAX_REFINED_PROMPT_CHARS).collect()
}

/// 去掉文本模型误输出的内联负向段；负向词由独立字段/路由注入统一维护。
fn strip_negative_section(text: &str) -> String {
    let kept: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| {
            !(line.starts_with("避免：")
                || line.starts_with("避免:")
                || line.to_ascii_lowercase().starts_with("avoid:")
                || line.to_ascii_lowercase().starts_with("negative prompt"))
        })
        .filter(|line| !line.is_empty())
        .collect();
    kept.join("\n")
}

/// 按目标模型方言后处理文本模型输出：
/// - 云端自然语言模型继续做用户要求覆盖兜底；
/// - 本地扩散模型必须清洗成纯英文正向视觉提示词：丢掉中文片段、标签、元指令和
///   负面句，避免中文/编辑模板被送进 CLIP 或把“保持底图”当画面内容理解。
fn parse_output_json_object(raw: &str) -> Option<Map<String, Value>> {
    let mut text = raw.trim();
    if let Some(rest) = text.strip_prefix("```") {
        let body = rest.split_once('\n').map(|(_, body)| body).unwrap_or(rest);
        text = body
            .rsplit_once("```")
            .map(|(body, _)| body)
            .unwrap_or(body);
        text = text.trim();
    }
    let value: Value = serde_json::from_str(text).ok()?;
    value.as_object().cloned()
}

fn parse_structured_media_output(raw: &str) -> Option<(String, Map<String, Value>)> {
    let object = parse_output_json_object(raw)?;
    let prompt = object
        .get("prompt")
        .or_else(|| object.get("positive_prompt"))
        .and_then(Value::as_str)?
        .trim()
        .to_string();
    if prompt.is_empty() {
        return None;
    }
    let parameters = object
        .get("parameters")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    Some((prompt, parameters))
}

#[derive(Debug, Clone, Default)]
struct MediaOutputMeta {
    intent: Option<PromptIntent>,
    clarification: Option<PromptClarification>,
}

fn collect_prompt_list(value: &Value) -> Vec<String> {
    let mut items = Vec::new();
    let mut push = |raw: &str| {
        let text = raw.trim();
        if !text.is_empty() && !items.iter().any(|item| item == text) {
            items.push(text.chars().take(200).collect::<String>());
        }
    };
    match value {
        Value::String(text) => {
            for line in text.lines() {
                let line = line.trim().trim_start_matches(['-', '•', '*']).trim();
                push(line);
            }
        }
        Value::Array(list) => {
            for item in list {
                if let Some(text) = item.as_str() {
                    push(text);
                } else if let Some(text) = item.get("text").and_then(Value::as_str) {
                    push(text);
                }
            }
        }
        _ => {}
    }
    items.truncate(8);
    items
}

fn parse_clarification_request(value: &Value) -> Option<PromptClarification> {
    let object = value.as_object()?;
    let needed = object
        .get("needed")
        .or_else(|| object.get("required"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !needed {
        return None;
    }
    let question = object
        .get("question")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())?
        .chars()
        .take(800)
        .collect::<String>();
    let detail = object
        .get("detail")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .chars()
        .take(800)
        .collect::<String>();
    let multiple = object
        .get("multiple")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut options: Vec<UserAskOption> = Vec::new();
    if let Some(items) = object.get("options").and_then(Value::as_array) {
        for item in items {
            let (value, label, description) = if let Some(text) = item.as_str() {
                let text = text.trim();
                (text.to_string(), text.to_string(), String::new())
            } else {
                let raw_value = item
                    .get("value")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|text| !text.is_empty());
                let raw_label = item
                    .get("label")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|text| !text.is_empty());
                match (raw_value, raw_label) {
                    (Some(value), label) => (
                        value.to_string(),
                        label.unwrap_or(value).to_string(),
                        item.get("description")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .trim()
                            .to_string(),
                    ),
                    (None, Some(label)) => (label.to_string(), label.to_string(), String::new()),
                    _ => continue,
                }
            };
            if options.iter().any(|option| option.value == value) {
                continue;
            }
            options.push(UserAskOption {
                value,
                label: label.chars().take(120).collect(),
                description: description.chars().take(400).collect(),
                group: None,
                preview_url: None,
            });
            if options.len() >= 8 {
                break;
            }
        }
    }
    if options.is_empty() {
        return None;
    }
    Some(PromptClarification {
        question,
        detail,
        options,
        multiple,
    })
}

fn parse_media_output_meta(raw: &str) -> MediaOutputMeta {
    let Some(object) = parse_output_json_object(raw) else {
        return MediaOutputMeta::default();
    };
    let intent_object = object.get("intent").and_then(Value::as_object);
    let summary = object
        .get("intent")
        .and_then(Value::as_str)
        .or_else(|| object.get("intent_summary").and_then(Value::as_str))
        .or_else(|| {
            intent_object
                .and_then(|value| value.get("summary"))
                .and_then(Value::as_str)
        })
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| text.chars().take(400).collect::<String>());
    let focus_value = object
        .get("focus_points")
        .or_else(|| object.get("focus"))
        .or_else(|| object.get("emphasis"))
        .or_else(|| object.get("priorities"))
        .or_else(|| {
            intent_object.and_then(|value| {
                value
                    .get("focus_points")
                    .or_else(|| value.get("focus"))
                    .or_else(|| value.get("emphasis"))
            })
        });
    let focus_points = focus_value.map(collect_prompt_list).unwrap_or_default();
    let intent = if summary.is_some() || !focus_points.is_empty() {
        Some(PromptIntent {
            summary: summary.unwrap_or_default(),
            focus_points,
        })
    } else {
        None
    };
    let clarification = object
        .get("clarification")
        .or_else(|| object.get("ask_user"))
        .and_then(parse_clarification_request);
    MediaOutputMeta {
        intent,
        clarification,
    }
}

fn merge_prompt_intent(existing: Option<PromptIntent>, next: PromptIntent) -> PromptIntent {
    let mut merged = existing.unwrap_or_default();
    if !next.summary.trim().is_empty() {
        merged.summary = next.summary;
    }
    for point in next.focus_points {
        if !merged.focus_points.iter().any(|item| item == &point) {
            merged.focus_points.push(point);
        }
    }
    merged.focus_points.truncate(8);
    merged
}

fn postprocess_media_output_parsed(
    raw: &str,
    source_request: Option<&str>,
    media_optimizer: bool,
    dialect: PromptDialect,
) -> (String, Map<String, Value>) {
    let (prompt_raw, parameters) = match parse_structured_media_output(raw) {
        Some((prompt, parameters)) => (prompt, parameters),
        None => (raw.to_string(), Map::new()),
    };
    let output = clean_refined_prompt(&prompt_raw);
    if !media_optimizer {
        return (output, parameters);
    }
    let output = strip_negative_section(&output);
    let output = match dialect {
        PromptDialect::DiffusionTags => sanitize_diffusion_prompt_output(&output),
        PromptDialect::Natural => match source_request {
            Some(request) if !output.is_empty() => ensure_media_requirements(request, &output),
            _ => output,
        },
    };
    (output, parameters)
}

#[cfg(test)]
fn postprocess_media_output(
    raw: &str,
    source_request: Option<&str>,
    media_optimizer: bool,
    dialect: PromptDialect,
) -> String {
    postprocess_media_output_parsed(raw, source_request, media_optimizer, dialect).0
}

fn diffusion_output_valid(text: &str) -> bool {
    let trimmed = text.trim();
    !trimmed.is_empty()
        && !prompt_contains_cjk(trimmed)
        && trimmed
            .chars()
            .filter(|ch| ch.is_ascii_alphabetic())
            .count()
            >= 3
}

fn strip_prompt_label(line: &str) -> String {
    let trimmed = line.trim();
    let lower = trimmed.to_ascii_lowercase();
    for label in [
        "positive prompt:",
        "positive:",
        "positive prompt：",
        "prompt:",
        "prompt：",
        "正向提示词：",
        "正向提示词:",
        "最终提示词：",
        "最终提示词:",
        "提示词：",
        "提示词:",
    ] {
        if lower.starts_with(&label.to_ascii_lowercase()) {
            let cut = label.chars().count();
            return trimmed
                .chars()
                .skip(cut)
                .collect::<String>()
                .trim()
                .to_string();
        }
    }
    trimmed.to_string()
}

fn contains_cjk(text: &str) -> bool {
    prompt_contains_cjk(text)
}

fn sanitize_diffusion_prompt_output(text: &str) -> String {
    let mut segments: Vec<String> = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("```") {
            continue;
        }
        let line = strip_prompt_label(line);
        let line = line.as_str();
        let lower_line = line.to_ascii_lowercase();
        if lower_line.starts_with("negative")
            || lower_line.starts_with("avoid:")
            || lower_line.starts_with("避免：")
            || lower_line.starts_with("避免:")
            || lower_line.starts_with("反向提示词")
        {
            continue;
        }
        for raw_segment in line.split([',', '，', ';', '；', '。', '\n']) {
            let segment = raw_segment
                .trim()
                .trim_matches(|ch: char| {
                    matches!(
                        ch,
                        '"' | '\'' | '“' | '”' | '‘' | '’' | '`' | '*' | '#' | '•'
                    )
                })
                .trim_start_matches(|ch: char| ch == '-' || ch == ' ')
                .trim();
            if segment.is_empty() || contains_cjk(segment) {
                continue;
            }
            let lower = segment.to_ascii_lowercase();
            let meta = [
                "image 1",
                "图1",
                "base image",
                "edit request",
                "keep ",
                "keep the ",
                "unchanged",
                "do not ",
                "don't ",
                "avoid ",
                "avoid:",
                "without ",
                "no ",
                "negative:",
                "same pose",
                "same composition",
                "preserve the ",
                "preserve original",
                "keep original",
                "keep the same",
                "negative prompt",
                "positive prompt",
                "note:",
                "explanation:",
            ]
            .iter()
            .any(|marker| lower.starts_with(marker));
            if meta {
                continue;
            }
            if !segment.chars().any(|ch| ch.is_ascii_alphabetic()) {
                continue;
            }
            if !segments
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(segment))
            {
                segments.push(segment.to_string());
            }
        }
    }
    segments
        .join(", ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_REFINED_PROMPT_CHARS)
        .collect()
}

/// 从用户原始提示词里抽取明确的禁止项（“不要文字和水印”等），
/// 交给 negative 通道，避免优化时被丢掉或写成“不要xxx”造成反向触发。
pub fn extract_prompt_negative_terms(text: &str) -> Vec<String> {
    const PREFIXES: &[&str] = &[
        "不要出现",
        "不要有",
        "不要带",
        "不要生成",
        "不要画",
        "不要添加",
        "不要使用",
        "不要",
        "不能出现",
        "不能有",
        "不能",
        "不得出现",
        "不得",
        "禁止出现",
        "禁止",
        "避免出现",
        "避免",
        "别出现",
        "别有",
        "别再",
        "别",
        "勿",
        "不需要",
        "无需",
        "不可",
    ];
    const LEADING: &[&str] = &["画面中", "画面里", "图中", "图片中", "海报中", "背景中"];
    const FILLER: &[&str] = &[
        "出现", "有", "带", "生成", "画", "添加", "使用", "任何", "明显", "多余",
    ];
    let mut out: Vec<String> = Vec::new();
    for raw_clause in text.split(['，', ',', '。', '.', '；', ';', '\n', '！', '!', '？', '?'])
    {
        let mut clause = raw_clause.trim();
        for leading in LEADING {
            if let Some(rest) = clause.strip_prefix(leading) {
                clause = rest.trim_start_matches(['的', '里', '中', '，', ',', ' ']);
            }
        }
        let Some(rest) = PREFIXES
            .iter()
            .find_map(|prefix| clause.strip_prefix(prefix))
        else {
            continue;
        };
        let mut term = rest.trim().trim_start_matches(['：', ':', '，', ',', ' ']);
        loop {
            let before = term;
            for filler in FILLER {
                if let Some(next) = term.strip_prefix(filler) {
                    term = next.trim_start_matches(['：', ':', '，', ',', ' ']);
                }
            }
            if term == before {
                break;
            }
        }
        let term = term.trim();
        if term.is_empty() || term.chars().count() > 32 {
            continue;
        }
        if !out.iter().any(|item| item == term) {
            out.push(term.to_string());
        }
    }
    out
}

/// 确定性兜底：检查用户原始要求里的每个正向要点是否在优化结果中出现。
/// CJK 用二元组、英文/数字用词元做近似覆盖判断，模型改写导致整句丢失时把原要点补回，
/// 这样“优化了表达”不等于“丢掉用户点名的东西”。
fn ensure_media_requirements(source_request: &str, optimized: &str) -> String {
    fn is_cjk(ch: char) -> bool {
        matches!(ch as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
    }
    fn strip_label(clause: &str) -> &str {
        const LABELS: &[&str] = &[
            "动作",
            "场景",
            "光线",
            "镜头",
            "氛围",
            "风格",
            "镜号",
            "场次",
            "景别",
            "运镜",
            "情绪",
            "转场",
            "构图与站位",
            "台词",
            "补充描述",
        ];
        for label in LABELS {
            if let Some(rest) = clause
                .strip_prefix(label)
                .and_then(|rest| rest.strip_prefix(['：', ':']))
            {
                return rest.trim();
            }
        }
        clause
    }
    fn tokens(clause: &str) -> Vec<String> {
        let lower = clause.to_lowercase();
        let mut out: Vec<String> = Vec::new();
        let mut ascii = String::new();
        let mut cjk = Vec::new();
        let flush_ascii = |ascii: &mut String, out: &mut Vec<String>| {
            if ascii.chars().count() >= 2 && !out.contains(ascii) {
                out.push(ascii.clone());
            }
            ascii.clear();
        };
        let flush_cjk = |cjk: &mut Vec<char>, out: &mut Vec<String>| {
            if cjk.len() >= 2 {
                for pair in cjk.windows(2) {
                    let token: String = pair.iter().collect();
                    if !out.contains(&token) {
                        out.push(token);
                    }
                }
            }
            cjk.clear();
        };
        for ch in lower.chars() {
            if is_cjk(ch) {
                flush_ascii(&mut ascii, &mut out);
                cjk.push(ch);
            } else if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                flush_cjk(&mut cjk, &mut out);
                ascii.push(ch);
            } else {
                flush_ascii(&mut ascii, &mut out);
                flush_cjk(&mut cjk, &mut out);
            }
        }
        flush_ascii(&mut ascii, &mut out);
        flush_cjk(&mut cjk, &mut out);
        out
    }
    let optimized_lower = optimized.to_lowercase();
    let mut missing: Vec<String> = Vec::new();
    for line in source_request.lines() {
        for raw_clause in line.split(['，', ',', '。', '.', '；', ';', '！', '!', '？', '?']) {
            let clause = strip_label(raw_clause.trim());
            if clause.chars().count() < 2 {
                continue;
            }
            let compact: String = clause.chars().filter(|ch| !ch.is_whitespace()).collect();
            let generic_preserve = (["其他", "其余", "其它", "一切", "全部"]
                .iter()
                .any(|word| compact.contains(word))
                && ["不变", "保持原样", "保持", "不要变", "别变"]
                    .iter()
                    .any(|word| compact.contains(word))
                && compact.chars().count() <= 16)
                || matches!(
                    compact.as_str(),
                    "保持不变" | "保持原样" | "不要变" | "别变" | "其他不变" | "其余不变"
                );
            if generic_preserve {
                continue;
            }
            // 否定/禁止项由 negative 通道处理，不强行补进正向正文。
            if [
                "不要",
                "不能",
                "不得",
                "禁止",
                "避免",
                "别",
                "勿",
                "无需",
                "不可",
                "不需要",
            ]
            .iter()
            .any(|prefix| clause.starts_with(prefix))
            {
                continue;
            }
            let terms = tokens(clause);
            if terms.is_empty() {
                continue;
            }
            let hit = terms
                .iter()
                .filter(|token| optimized_lower.contains(token.as_str()))
                .count();
            let ratio = hit as f32 / terms.len() as f32;
            if ratio < 0.34 && !missing.iter().any(|item| item == clause) {
                missing.push(clause.to_string());
            }
        }
    }
    if missing.is_empty() {
        return optimized.trim().to_string();
    }
    format!(
        "{}\n必须保留的用户要求：{}",
        optimized.trim(),
        missing.join("；")
    )
}

/// 将工程创作设定渲染为给文本模型看的中文摘要。
pub fn project_context_for_refine(creative: &sdw_domain::project::ProjectCreative) -> String {
    render_project_context(creative)
}

#[cfg(test)]
mod refine_tests {
    use std::collections::{HashMap, VecDeque};
    use std::sync::Mutex;

    use super::*;
    use crate::ports::GatewayError;
    use crate::ports::ModelRoute;
    use crate::ports::RepoResult;
    use crate::ports::{UserAsk, UserAskAnswer, UserAskGate};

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

    struct TextRoute;

    impl ModelRouteResolver for TextRoute {
        fn resolve(
            &self,
            _project_id: ProjectId,
            kind: JobKind,
        ) -> Result<Option<ModelRoute>, String> {
            Ok((kind == JobKind::Text).then(|| ModelRoute {
                provider: "deepseek".into(),
                base_url: "http://127.0.0.1:8080/v1".into(),
                model: "deepseek-chat".into(),
                api_key_env: None,
                timeout_secs: 30,
                options: serde_json::json!({}),
            }))
        }
    }

    struct SequenceGateway {
        replies: Mutex<VecDeque<String>>,
        prompts: Mutex<Vec<String>>,
    }

    impl SequenceGateway {
        fn new(replies: impl IntoIterator<Item = String>) -> Self {
            Self {
                replies: Mutex::new(replies.into_iter().collect()),
                prompts: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait::async_trait]
    impl ModelGateway for SequenceGateway {
        async fn chat(
            &self,
            _route: &ModelRoute,
            prompt: &str,
            _max_tokens: u64,
        ) -> Result<String, GatewayError> {
            self.prompts.lock().unwrap().push(prompt.to_string());
            Ok(self
                .replies
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| "雨夜霓虹细节补充".repeat(20)))
        }

        async fn media(
            &self,
            _route: &ModelRoute,
            _request: &crate::ports::MediaRequest,
        ) -> Result<crate::ports::GeneratedMedia, GatewayError> {
            Err(GatewayError::Failed("测试只调用文本模型".into()))
        }
    }

    struct FreeEstimator;

    impl crate::ports::CostEstimator for FreeEstimator {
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

    struct ApproveGate;

    #[async_trait::async_trait]
    impl crate::ports::CostGate for ApproveGate {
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

    struct ZeroLedger;

    impl crate::ports::CostLedger for ZeroLedger {
        fn record(&self, _usage: &crate::ports::CostUsage) -> RepoResult<()> {
            Ok(())
        }

        fn month_total(&self, _currency: &str) -> RepoResult<f64> {
            Ok(0.0)
        }
    }

    fn test_costs() -> Arc<CostService> {
        Arc::new(CostService::new(
            Arc::new(FreeEstimator),
            Arc::new(ApproveGate),
            Arc::new(ZeroLedger),
            crate::cost::BudgetPolicy::default(),
        ))
    }

    #[derive(Default)]
    struct SessionStore {
        sessions: Mutex<HashMap<String, AgentSession>>,
        messages: Mutex<Vec<AgentMessage>>,
    }

    impl AgentRepo for SessionStore {
        fn insert_session(&self, session: &AgentSession) -> RepoResult<()> {
            self.sessions
                .lock()
                .unwrap()
                .insert(session.id.to_string(), session.clone());
            Ok(())
        }

        fn update_session(&self, session: &AgentSession) -> RepoResult<()> {
            self.insert_session(session)
        }

        fn delete_session(&self, id: &AgentSessionId) -> RepoResult<bool> {
            Ok(self
                .sessions
                .lock()
                .unwrap()
                .remove(&id.to_string())
                .is_some())
        }

        fn get_session(&self, id: &AgentSessionId) -> RepoResult<Option<AgentSession>> {
            Ok(self.sessions.lock().unwrap().get(&id.to_string()).cloned())
        }

        fn list_sessions(
            &self,
            project_id: Option<&ProjectId>,
            _limit: usize,
            _after: Option<&str>,
        ) -> RepoResult<Vec<AgentSession>> {
            Ok(self
                .sessions
                .lock()
                .unwrap()
                .values()
                .filter(|session| project_id.is_none() || session.project_id.as_ref() == project_id)
                .cloned()
                .collect())
        }

        fn append_message(&self, message: &AgentMessage) -> RepoResult<()> {
            self.messages.lock().unwrap().push(message.clone());
            Ok(())
        }

        fn messages(
            &self,
            session_id: &AgentSessionId,
            limit: usize,
        ) -> RepoResult<Vec<AgentMessage>> {
            let mut rows: Vec<AgentMessage> = self
                .messages
                .lock()
                .unwrap()
                .iter()
                .filter(|message| &message.session_id == session_id)
                .cloned()
                .collect();
            if rows.len() > limit {
                rows = rows.split_off(rows.len() - limit);
            }
            Ok(rows)
        }
    }

    fn prompt_skill_target(kind: JobKind, provider: &str, model: &str) -> PromptTarget {
        PromptTarget {
            kind,
            provider: provider.into(),
            model: model.into(),
            workflow_ref: None,
        }
    }

    #[test]
    fn catalog_skills_keep_traceable_sources_and_select_by_model() {
        assert!(prompt_skills().len() >= 7);
        for skill in prompt_skills() {
            assert!(!skill.source_kind.trim().is_empty(), "{}", skill.id);
            if skill.source_kind != "project" {
                assert!(!skill.source_urls.is_empty(), "{}", skill.id);
                assert!(
                    skill
                        .source_urls
                        .iter()
                        .all(|url| url.starts_with("https://")),
                    "{}",
                    skill.id
                );
            }
        }
        let cases = [
            (
                JobKind::Image,
                "ark",
                "doubao-seedream-5-0-pro-260628",
                "volcengine-seedream",
            ),
            (
                JobKind::Video,
                "ark",
                "doubao-seedance-2-0-fast-260128",
                "volcengine-seedance",
            ),
            (JobKind::Video, "minimax", "MiniMax-H3", "minimax-h3"),
            (
                JobKind::Video,
                "comfyui",
                "minimax-h3-fl2va-pruned-int8",
                "minimax-h3",
            ),
            (
                JobKind::Video,
                "minimax",
                "MiniMax-Hailuo-2.3-Fast",
                "minimax-hailuo",
            ),
            (
                JobKind::Image,
                "minimax",
                "MiniMax-H3-Image",
                "minimax-h3-image",
            ),
            (JobKind::Video, "bailian", "MiniMax-H3", "minimax-h3"),
            (
                JobKind::Image,
                "bailian",
                "wan2.2-t2i-flash",
                "bailian-wan-image",
            ),
            (
                JobKind::Image,
                "bailian",
                "qwen-image-edit",
                "bailian-qwen-image",
            ),
            (
                JobKind::Video,
                "bailian",
                "wan2.2-i2v-flash",
                "bailian-wan-video",
            ),
            (
                JobKind::Video,
                "comfy_local",
                "wan2.2-ti2v-5b",
                "bailian-wan-video",
            ),
            (
                JobKind::Image,
                "comfyui",
                "flux-klein-int8",
                "black-forest-labs-flux",
            ),
            (JobKind::Image, "comfyui", "sdxl-fp8", "comfyui-sdxl"),
            (JobKind::Image, "comfy_local", "sd15-fp16", "comfyui-sdxl"),
            (JobKind::Image, "unknown", "custom", "generic-media"),
            (JobKind::Text, "deepseek", "deepseek-chat", "agent-deepseek"),
            (
                JobKind::Text,
                "ark",
                "doubao-seed-2-0-lite-260428",
                "agent-ark",
            ),
            (JobKind::Text, "bailian", "qwen-flash", "agent-bailian"),
            (
                JobKind::Text,
                "minimax",
                "MiniMax-M3.1-Flash",
                "agent-minimax",
            ),
            (
                JobKind::Text,
                "openai_compatible",
                "local",
                "agent-openai-compatible",
            ),
            (JobKind::Text, "unknown", "custom", "generic-agent"),
        ];
        for (kind, provider, model, expected) in cases {
            let skill = select_prompt_skill(Some(&prompt_skill_target(kind, provider, model)));
            assert_eq!(
                skill.map(|item| item.id.as_str()),
                Some(expected),
                "{provider}:{model}"
            );
        }
    }

    #[test]
    fn media_skills_declare_negative_injection_modes_by_invocation_method() {
        let qwen = select_prompt_skill(Some(&prompt_skill_target(
            JobKind::Image,
            "bailian",
            "qwen-image-2.0",
        )))
        .unwrap();
        assert_eq!(
            qwen.negative_prompt_mode(),
            Some(NegativePromptMode::Separate)
        );
        assert_eq!(qwen.negative_max_chars(), 500);

        let seedream = select_prompt_skill(Some(&prompt_skill_target(
            JobKind::Image,
            "ark",
            "doubao-seedream-5-0-pro-260628",
        )))
        .unwrap();
        assert_eq!(
            seedream.negative_prompt_mode(),
            Some(NegativePromptMode::Inline)
        );
        assert!(seedream.negative_max_chars() > 0);

        let flux = select_prompt_skill(Some(&prompt_skill_target(
            JobKind::Image,
            "comfyui",
            "flux-klein-int8",
        )))
        .unwrap();
        assert_eq!(flux.negative_prompt_mode(), Some(NegativePromptMode::Omit));
        assert!(!flux.positive_guard().is_empty());

        let generic = select_prompt_skill(Some(&prompt_skill_target(
            JobKind::Image,
            "unknown",
            "custom",
        )))
        .unwrap();
        assert_eq!(generic.id, "generic-media");
        assert_eq!(generic.negative_prompt_mode(), None);
    }

    #[test]
    fn merge_negative_terms_adds_visual_text_guard_without_duplicates() {
        let merged = merge_negative_terms("卡通化，水印", visual_text_guard_terms(true));
        assert!(merged.contains("卡通化"));
        assert_eq!(merged.matches("水印").count(), 1);
        assert!(merged.contains("可读文字"));
        assert!(merged.contains("伪文字乱码"));
        assert!(merged.contains("签名"));
        let english = merge_negative_terms("watermark", visual_text_guard_terms(false));
        assert_eq!(english.to_lowercase().matches("watermark").count(), 1);
        assert!(english.contains("readable text"));
        assert!(prompt_contains_cjk("雨夜天台"));
        assert!(!prompt_contains_cjk("rainy night"));
    }

    #[tokio::test]
    async fn refinement_uses_exact_requested_rounds_without_length_gate() {
        let target = prompt_skill_target(JobKind::Image, "ark", "doubao-seedream-5-0-pro-260628");
        let gateway = Arc::new(SequenceGateway::new([
            "短提示词".repeat(8),
            "雨夜天台，冷蓝霓虹映在积水里，主角穿深色风衣，低机位广角镜头缓慢推近，远处广告牌反射，35mm电影胶片颗粒与浅景深，人物发丝和衣摆被夜风吹动，画面层次清晰，禁止文字和水印。".repeat(3),
            "雨夜天台霓虹反光加强版，主体穿深色风衣站在积水边缘，低机位广角缓慢推进，远处广告牌冷蓝反射，35mm电影胶片颗粒、浅景深、雨滴轨迹与衣摆动态清晰，画面层次分明，保持人物与场景连续，禁止文字和水印。".repeat(3),
        ]));
        let sessions = Arc::new(SessionStore::default());
        let refiner = PromptRefiner::new(Arc::new(TextRoute), gateway.clone(), test_costs())
            .with_sessions(sessions.clone());
        let project_id = ProjectId::new();
        let session_id = AgentSessionId::new();
        let outcome = refiner
            .refine_for_target(
                project_id,
                "霓虹雨夜",
                None,
                1,
                "job:image-1",
                Some(target.clone()),
                Some(session_id),
                None,
            )
            .await
            .unwrap();
        assert_eq!(outcome.rounds.len(), 1);
        assert_eq!(outcome.prompt, "短提示词".repeat(8));
        assert_eq!(outcome.skill_id.as_deref(), Some("volcengine-seedream"));
        assert_eq!(outcome.session_id, Some(session_id.to_string()));
        {
            let prompts = gateway.prompts.lock().unwrap();
            assert!(prompts[0].contains("火山方舟 Seedream"));
        }

        let session = sessions
            .get_session(&session_id)
            .unwrap()
            .expect("应创建任务专属子会话");
        assert_eq!(session.identity, PROMPT_REFINER_IDENTITY);
        assert!(sessions
            .list_visible_sessions(Some(&project_id), 20, None)
            .unwrap()
            .is_empty());
        let history = sessions.messages(&session_id, 100).unwrap();
        assert_eq!(history.len(), 2);
        assert!(history[0].content.contains("任务提示词"));
        assert!(history[0].content.contains("霓虹雨夜"));
        assert_eq!(history[1].content, outcome.prompt);
        assert!(history
            .iter()
            .all(|message| !message.content.contains("任务级提示词子会话")));

        let revised = refiner
            .refine_for_target(
                project_id,
                &outcome.prompt,
                None,
                1,
                "job:image-1",
                Some(target),
                Some(session_id),
                Some("加强霓虹反光与积水倒影"),
            )
            .await
            .unwrap();
        assert!(!revised.prompt.is_empty());
        let prompts = gateway.prompts.lock().unwrap();
        let last = prompts.last().unwrap();
        assert!(last.contains("加强霓虹反光与积水倒影"));
        assert!(last.contains("该任务专属子会话历史"));
        assert_eq!(
            last.matches("加强霓虹反光与积水倒影").count(),
            1,
            "改版要求只能在子会话上下文中出现一次"
        );
        let history = sessions.messages(&session_id, 100).unwrap();
        assert_eq!(history.len(), 4);
        assert_eq!(
            history
                .iter()
                .filter(|message| message.content.contains("加强霓虹反光与积水倒影"))
                .count(),
            1
        );
        assert_eq!(history.last().unwrap().content, revised.prompt);
    }

    #[test]
    fn media_requirement_safeguard_keeps_missing_user_points() {
        let output = ensure_media_requirements(
            "雨夜天台，穿深色风衣的女孩回头，冷蓝霓虹",
            "雨夜街角，一个女孩",
        );
        assert!(output.contains("必须保留的用户要求"));
        assert!(output.contains("穿深色风衣的女孩回头"));
        assert!(output.contains("冷蓝霓虹"));
        let covered = ensure_media_requirements(
            "雨夜天台，穿深色长风衣的女孩回头",
            "雨夜天台，穿深色长风衣的女孩回头望向镜头",
        );
        assert!(!covered.contains("必须保留的用户要求"));
    }

    #[test]
    fn explicit_prohibitions_are_extracted_for_negative_channel() {
        let terms = extract_prompt_negative_terms(
            "雨夜天台的女主，画面中不要出现任何文字和水印，禁止红色，避免塑料感",
        );
        assert!(
            terms.iter().any(|item| item.contains("文字和水印")),
            "{terms:?}"
        );
        assert!(terms.iter().any(|item| item == "红色"), "{terms:?}");
        assert!(terms.iter().any(|item| item == "塑料感"), "{terms:?}");
        assert!(!terms.iter().any(|item| item.contains("女主")), "{terms:?}");
    }

    #[tokio::test]
    async fn media_prompt_optimizer_prioritizes_raw_user_request_and_strips_inline_negative() {
        let gateway = Arc::new(SequenceGateway::new([
            "雨夜天台，一位穿深色风衣的女孩站在积水边缘回头，冷蓝霓虹倒映在潮湿地面，低机位广角镜头，35mm 胶片颗粒与细密雨丝，电影感写实摄影。\n避免：模糊，水印".to_string(),
        ]));
        let refiner = PromptRefiner::new(Arc::new(TextRoute), gateway.clone(), test_costs());
        let target = prompt_skill_target(JobKind::Image, "bailian", "qwen-image-2.0");
        let outcome = refiner
            .optimize_media_prompt(
                ProjectId::new(),
                "雨夜天台，穿深色风衣的女孩回头，冷蓝霓虹",
                "【风格】冷蓝霓虹\n【镜头】雨夜天台，穿深色风衣的女孩回头",
                Some("画风：电影感写实"),
                1,
                "job:optimize-image",
                Some(target),
                None,
                None,
                None,
            )
            .await
            .unwrap();
        assert!(outcome.prompt.contains("深色风衣"));
        assert!(!outcome.prompt.contains("避免："));
        let prompts = gateway.prompts.lock().unwrap();
        let prompt = &prompts[0];
        assert!(prompt.contains("用户原始要求（最高优先级，必须逐点覆盖）"));
        assert!(prompt.contains("雨夜天台，穿深色风衣的女孩回头，冷蓝霓虹"));
        assert!(!prompt.contains("输出必须按【风格】【角色】【镜头】【参数】四段拼装"));
        assert!(prompt.contains("qwen-image-2.0"));
    }

    #[derive(Default)]
    struct ImmediateClarifyGate {
        asks: Mutex<Vec<UserAsk>>,
    }

    #[async_trait::async_trait]
    impl UserAskGate for ImmediateClarifyGate {
        async fn ask(&self, ask: UserAsk) -> UserAskAnswer {
            self.asks.lock().unwrap().push(ask);
            UserAskAnswer {
                selected: vec!["keep_face".into()],
                cancelled: false,
            }
        }

        async fn pending(&self) -> Vec<UserAsk> {
            Vec::new()
        }

        async fn answer(&self, _id: &str, _answer: UserAskAnswer) -> bool {
            false
        }
    }

    #[tokio::test]
    async fn media_optimizer_judges_intent_and_asks_user_when_needed() {
        let gateway = Arc::new(SequenceGateway::new([
            r#"{"intent":"把女孩的服装换成红色羽绒服，同时保持人物一致","focus_points":["人物脸型、年龄和姿势一致","红色羽绒服的材质与结构"],"prompt":"第一次最佳猜测提示词","clarification":{"needed":true,"question":"这次换装希望最优先保持哪一项？","detail":"选择后会把对应描述写得更详细","options":[{"value":"keep_face","label":"优先保持人物脸部与年龄一致"},{"value":"keep_pose","label":"优先保持姿势与构图"}]}}"#.to_string(),
            r#"{"intent":"把女孩的服装换成红色羽绒服，同时保持人物一致","focus_points":["人物脸型、年龄和姿势一致","红色羽绒服的材质与结构"],"prompt":"把深色风衣换成红色羽绒服，重点保持女孩原有脸型、年龄感与姿势，红色羽绒服写出立领、绗缝充绒格和面料光泽。","clarification":{"needed":false}}"#.to_string(),
        ]));
        let gate = Arc::new(ImmediateClarifyGate::default());
        let refiner = PromptRefiner::new(Arc::new(TextRoute), gateway.clone(), test_costs())
            .with_user_asks(gate.clone());
        let project_id = ProjectId::new();
        let target = prompt_skill_target(JobKind::Image, "bailian", "qwen-image-2.0-pro");
        let outcome = refiner
            .optimize_media_prompt(
                project_id,
                "把深色风衣换成红色羽绒服",
                "图1是待编辑底图。编辑要求：把深色风衣换成红色羽绒服",
                None,
                1,
                "job:intent-ask",
                Some(target),
                None,
                None,
                None,
            )
            .await
            .unwrap();
        let intent = outcome.intent.as_ref().expect("应记录用户意图");
        assert!(intent.summary.contains("红色羽绒服"));
        assert_eq!(intent.focus_points.len(), 2);
        assert_eq!(outcome.clarifications.len(), 1);
        assert!(outcome.clarifications[0].contains("优先保持人物脸部与年龄一致"));
        assert!(outcome.prompt.contains("绗缝充绒格"));
        let prompts = gateway.prompts.lock().unwrap();
        assert_eq!(prompts.len(), 2);
        assert!(prompts[0].contains("第一步：先判断用户意图与侧重点"));
        assert!(prompts[0].contains("focus_points"));
        assert!(prompts[0].contains("clarification.needed=true"));
        assert!(prompts[1].contains("用户澄清补充"));
        assert!(prompts[1].contains("优先保持人物脸部与年龄一致"));
        let asks = gate.asks.lock().unwrap();
        assert_eq!(asks.len(), 1);
        assert_eq!(asks[0].kind, "prompt_refine");
        assert_eq!(asks[0].project_id, Some(project_id));
        assert_eq!(asks[0].question, "这次换装希望最优先保持哪一项？");
    }

    #[tokio::test]
    async fn media_optimizer_asks_clarification_at_most_once_across_rounds() {
        let gateway = Arc::new(SequenceGateway::new([
            r#"{"intent":"换红色羽绒服并保持人物","focus_points":["人物一致","红色羽绒服"],"prompt":"红色羽绒服女孩，第一次猜测","clarification":{"needed":true,"question":"优先保持哪一项？","options":[{"value":"keep_face","label":"保持脸和年龄"}]}}"#.to_string(),
            r#"{"intent":"换红色羽绒服并保持人物","focus_points":["人物一致","红色羽绒服"],"prompt":"红色羽绒服女孩站在雪地，保持原脸型与年龄，立领绗缝充绒格，画面细节清楚","clarification":{"needed":false}}"#.to_string(),
            r#"{"intent":"换红色羽绒服并保持人物","focus_points":["人物一致","红色羽绒服"],"prompt":"红色羽绒服女孩站在雪地，保持原脸型与年龄，立领绗缝充绒格，稳定柔光与清晰面料纹理","clarification":{"needed":true,"question":"第二次不该再问","options":[{"value":"x","label":"不该出现"}]}}"#.to_string(),
        ]));
        let gate = Arc::new(ImmediateClarifyGate::default());
        let refiner = PromptRefiner::new(Arc::new(TextRoute), gateway.clone(), test_costs())
            .with_user_asks(gate.clone());
        let outcome = refiner
            .optimize_media_prompt(
                ProjectId::new(),
                "把深色风衣换成红色羽绒服",
                "把深色风衣换成红色羽绒服",
                None,
                2,
                "job:intent-ask-once",
                Some(prompt_skill_target(
                    JobKind::Image,
                    "bailian",
                    "qwen-image-2.0-pro",
                )),
                None,
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(outcome.clarifications.len(), 1);
        assert_eq!(gate.asks.lock().unwrap().len(), 1);
        assert!(outcome.prompt.contains("稳定柔光"));
    }

    #[test]
    fn media_output_meta_parses_intent_and_ignores_empty_clarification() {
        let meta = parse_media_output_meta(
            r#"{"intent":"换背景并保持人物","focus_points":["人物身份与年龄","雪山日落背景"],"prompt":"ok","clarification":{"needed":false,"question":"不该问"}}"#,
        );
        let intent = meta.intent.expect("intent");
        assert_eq!(intent.summary, "换背景并保持人物");
        assert_eq!(intent.focus_points, vec!["人物身份与年龄", "雪山日落背景"]);
        assert!(meta.clarification.is_none());
    }

    #[test]
    fn model_prompt_profiles_are_separate_and_match_specific_models() {
        let local = PromptTarget {
            kind: JobKind::Image,
            provider: "comfyui".into(),
            model: "sd15-emaonly".into(),
            workflow_ref: Some("sd15_i2i".into()),
        };
        let profile = select_model_prompt_profile(Some(&local)).unwrap();
        assert_eq!(profile.id, "comfyui-sd15-i2i");
        assert!(profile.template.contains("目标主体或风格"));
        assert!(profile.parameters.iter().any(|item| item.key == "denoise"));
        let validated = validate_profile_parameters(
            Some(profile),
            &serde_json::json!({
                "steps": 12,
                "cfg": 6.5,
                "sampler": "DPMpp_2m",
                "scheduler": "KARRAS",
                "denoise": 0.9,
                "unknown": 1
            }),
        );
        assert_eq!(validated["steps"], 12);
        assert_eq!(validated["cfg"], 6.5);
        assert_eq!(validated["sampler"], "dpmpp_2m");
        assert_eq!(validated["scheduler"], "karras");
        assert!(!validated.contains_key("denoise"));
        assert!(!validated.contains_key("unknown"));

        let sd35 = PromptTarget {
            kind: JobKind::Image,
            provider: "comfyui".into(),
            model: "sd35-fp16".into(),
            workflow_ref: Some("sd35_i2i".into()),
        };
        let sd35_profile = select_model_prompt_profile(Some(&sd35)).unwrap();
        assert_eq!(sd35_profile.id, "comfyui-sd35-i2i");
        assert_ne!(sd35_profile.template, profile.template);
        assert!(sd35_profile
            .parameters
            .iter()
            .any(|item| item.key == "shift"));

        let qwen20 = prompt_skill_target(JobKind::Image, "bailian", "qwen-image-2.0");
        let qwen20_profile = select_model_prompt_profile(Some(&qwen20)).unwrap();
        assert_eq!(qwen20_profile.id, "qwen-image-2.0");
        let qwen_pro = prompt_skill_target(JobKind::Image, "bailian", "qwen-image-2.0-pro");
        let qwen_pro_profile = select_model_prompt_profile(Some(&qwen_pro)).unwrap();
        assert_eq!(qwen_pro_profile.id, "qwen-image-pro");
        assert_ne!(qwen_pro_profile.template, qwen20_profile.template);

        let seedream5 =
            prompt_skill_target(JobKind::Image, "ark", "doubao-seedream-5-0-pro-260628");
        assert_eq!(
            select_model_prompt_profile(Some(&seedream5)).unwrap().id,
            "doubao-seedream-5"
        );
        let seedream4 = prompt_skill_target(JobKind::Image, "ark", "doubao-seedream-4-0-260415");
        assert_eq!(
            select_model_prompt_profile(Some(&seedream4)).unwrap().id,
            "doubao-seedream"
        );
        let generic = prompt_skill_target(JobKind::Image, "unknown", "custom-model");
        assert_eq!(
            select_model_prompt_profile(Some(&generic)).unwrap().id,
            "generic-image"
        );
    }

    #[test]
    fn structured_media_output_parses_prompt_and_rejects_invalid_parameters() {
        let raw = r#"```json
{"prompt":"oil painting, thick impasto brushstrokes, visible canvas texture","parameters":{"steps":12,"cfg":6.5,"sampler":"DPMpp_2m","denoise":0.9,"bogus":"x"}}
```"#;
        let (prompt, parameters) = postprocess_media_output_parsed(
            raw,
            Some("把整张图改成油画风格"),
            true,
            PromptDialect::DiffusionTags,
        );
        assert_eq!(
            prompt,
            "oil painting, thick impasto brushstrokes, visible canvas texture"
        );
        assert_eq!(parameters["steps"], 12);
        assert_eq!(parameters["sampler"], "DPMpp_2m");
        let profile = select_model_prompt_profile(Some(&PromptTarget {
            kind: JobKind::Image,
            provider: "comfyui".into(),
            model: "sd15-emaonly".into(),
            workflow_ref: Some("sd15_i2i".into()),
        }))
        .unwrap();
        let applied = validate_profile_parameters(Some(profile), &Value::Object(parameters));
        assert_eq!(applied["steps"], 12);
        assert_eq!(applied["cfg"], 6.5);
        assert_eq!(applied["sampler"], "dpmpp_2m");
        assert!(!applied.contains_key("denoise"));
        assert!(!applied.contains_key("bogus"));
    }

    #[tokio::test]
    async fn optimizer_fills_model_template_and_returns_ai_parameters() {
        let gateway = Arc::new(SequenceGateway::new([r#"{
            "prompt": "oil painting, thick impasto brushstrokes, visible canvas texture, warm painterly colors",
            "parameters": {"steps": 14, "cfg": 6.5, "sampler": "dpmpp_2m", "scheduler": "karras", "denoise": 0.38}
        }"#.to_string()]));
        let refiner = PromptRefiner::new(Arc::new(TextRoute), gateway.clone(), test_costs());
        let target = PromptTarget {
            kind: JobKind::Image,
            provider: "comfyui".into(),
            model: "sd15-emaonly".into(),
            workflow_ref: Some("sd15_i2i".into()),
        };
        let outcome = refiner
            .optimize_media_prompt(
                ProjectId::new(),
                "把整张图改成油画风格，保留人物姿势和构图",
                "把整张图改成油画风格",
                None,
                1,
                "job:template-fill",
                Some(target),
                None,
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            outcome.prompt,
            "oil painting, thick impasto brushstrokes, visible canvas texture, warm painterly colors"
        );
        assert_eq!(outcome.parameters["steps"], 14);
        assert_eq!(outcome.parameters["sampler"], "dpmpp_2m");
        assert_eq!(outcome.parameters["denoise"], 0.38);
        let prompt = &gateway.prompts.lock().unwrap()[0];
        assert!(prompt.contains("目标模型专属提示词模板：comfyui-sd15-i2i"));
        assert!(prompt.contains("[修改后的目标主体或风格]"));
        assert!(prompt.contains("模型细节参数自动设置"));
        assert!(prompt.contains("\"prompt\""));
        assert!(prompt.contains("denoise"));
        assert!(prompt.contains("0.2–0.6"));
    }

    #[test]
    fn diffusion_skill_is_selected_by_workflow_ref_even_with_custom_model_name() {
        let local = PromptTarget {
            kind: JobKind::Image,
            provider: "comfyui".into(),
            model: "my-checkpoint".into(),
            workflow_ref: Some("sd15_i2i".into()),
        };
        let skill = select_prompt_skill(Some(&local)).unwrap();
        assert_eq!(skill.id, "comfyui-sdxl");
        assert_eq!(skill.prompt_dialect(), PromptDialect::DiffusionTags);
        assert!(skill.requires_english_output());

        let h3 = PromptTarget {
            kind: JobKind::Image,
            provider: "comfyui".into(),
            model: "whatever".into(),
            workflow_ref: Some("h3_image_t2i".into()),
        };
        let h3_skill = select_prompt_skill(Some(&h3)).unwrap();
        assert_eq!(h3_skill.id, "minimax-h3-image");
        assert_eq!(h3_skill.prompt_dialect(), PromptDialect::Natural);
    }

    #[test]
    fn diffusion_refine_prompt_forces_english_target_description() {
        let target = PromptTarget {
            kind: JobKind::Image,
            provider: "comfyui".into(),
            model: "sd15-emaonly".into(),
            workflow_ref: Some("sd15_i2i".into()),
        };
        let skill = select_prompt_skill(Some(&target));
        let prompt = build_media_refine_prompt(
            "图1是待编辑底图。编辑要求：把整张图改成油画风格",
            Some("把整张图改成油画风格，保留人物姿势和构图"),
            None,
            "focus",
            1,
            1,
            Some(&target),
            skill,
            &[],
            Some("把编辑要求改写成英文目标画面"),
            None,
        );
        assert!(prompt.contains("本地扩散模型"));
        assert!(prompt.contains("绝对不能出现任何中文字符"));
        assert!(prompt.contains("目标画面"));
        assert!(prompt.contains("English") || prompt.contains("英文"));
        assert!(prompt.contains("negative"));
        assert!(prompt.contains("工作流：sd15_i2i"));
        assert!(prompt.contains("人物与面部一致性"));
        assert!(prompt.contains("英文身份锚点"));
        assert!(prompt.contains("防止换脸"));
        assert!(prompt.contains("人物年龄"));
        assert!(prompt.contains("young adult"));
        assert!(prompt.contains("跨年龄阶段"));
    }

    #[test]
    fn diffusion_output_sanitizer_strips_chinese_meta_and_negative() {
        let raw = "Positive prompt: oil painting style, thick impasto brushstrokes, visible canvas texture\n图1是底图，保持与底图一致\nNegative prompt: blurry, watermark\n避免：白边，不要文字";
        let cleaned = sanitize_diffusion_prompt_output(&strip_negative_section(&raw));
        assert_eq!(
            cleaned,
            "oil painting style, thick impasto brushstrokes, visible canvas texture"
        );
        assert!(!prompt_contains_cjk(&cleaned));
        assert!(diffusion_output_valid(&cleaned));
        assert!(!diffusion_output_valid("把整张图改成油画风格"));
        let mixed = sanitize_diffusion_prompt_output(
            "oil painting style, 厚涂笔触, thick impasto brushstrokes, avoid: blurry, high detail",
        );
        assert_eq!(
            mixed,
            "oil painting style, thick impasto brushstrokes, high detail"
        );

        let chinese_only = postprocess_media_output(
            "把整张图改成油画风格，保留人物姿势",
            Some("把整张图改成油画风格，保留人物姿势"),
            true,
            PromptDialect::DiffusionTags,
        );
        assert!(chinese_only.is_empty());
    }

    #[tokio::test]
    async fn diffusion_media_optimizer_retries_until_pure_english_and_skips_cjk_requirement_patch()
    {
        let gateway = Arc::new(SequenceGateway::new([
            "把整张图改成油画风格，保留人物姿势和构图".to_string(),
            "oil painting style, thick impasto brushstrokes, visible canvas texture, warm painterly colors, high detail".to_string(),
        ]));
        let refiner = PromptRefiner::new(Arc::new(TextRoute), gateway.clone(), test_costs());
        let target = PromptTarget {
            kind: JobKind::Image,
            provider: "comfyui".into(),
            model: "sd15-emaonly".into(),
            workflow_ref: Some("sd15_i2i".into()),
        };
        let outcome = refiner
            .optimize_media_prompt(
                ProjectId::new(),
                "把整张图改成油画风格，保留人物姿势和构图",
                "把整张图改成油画风格，保留人物姿势和构图",
                None,
                1,
                "job:local-diffusion",
                Some(target),
                None,
                None,
                Some("输出英文目标画面"),
            )
            .await
            .unwrap();
        assert_eq!(
            outcome.prompt,
            "oil painting style, thick impasto brushstrokes, visible canvas texture, warm painterly colors, high detail"
        );
        assert!(!prompt_contains_cjk(&outcome.prompt));
        assert!(!outcome.prompt.contains("必须保留的用户要求"));
        let prompts = gateway.prompts.lock().unwrap();
        assert_eq!(prompts.len(), 2);
        assert!(prompts[0].contains("本地扩散模型"));
        assert!(prompts[1].contains("上一次输出不合格"));
    }

    #[tokio::test]
    async fn prompt_refine_falls_back_text_models_and_keeps_extra_instruction() {
        struct FallbackRoutes;
        impl ModelRouteResolver for FallbackRoutes {
            fn resolve(
                &self,
                _project_id: ProjectId,
                _kind: JobKind,
            ) -> Result<Option<ModelRoute>, String> {
                Ok(Some(ModelRoute {
                    provider: "deepseek".into(),
                    base_url: "http://127.0.0.1:8080/v1".into(),
                    model: "first-unavailable".into(),
                    api_key_env: None,
                    timeout_secs: 30,
                    options: serde_json::json!({}),
                }))
            }
            fn resolve_candidates_for(
                &self,
                project_id: ProjectId,
                requirement: &ModelRouteRequirement,
            ) -> Result<Vec<ModelRoute>, String> {
                let first = self.resolve(project_id, requirement.kind)?.unwrap();
                Ok(vec![
                    first,
                    ModelRoute {
                        provider: "deepseek".into(),
                        base_url: "http://127.0.0.1:8080/v1".into(),
                        model: "second-available".into(),
                        api_key_env: None,
                        timeout_secs: 30,
                        options: serde_json::json!({}),
                    },
                ])
            }
        }
        struct FallbackGateway {
            prompts: Mutex<Vec<String>>,
        }
        #[async_trait::async_trait]
        impl ModelGateway for FallbackGateway {
            async fn chat(
                &self,
                route: &ModelRoute,
                prompt: &str,
                _max_tokens: u64,
            ) -> Result<String, GatewayError> {
                self.prompts.lock().unwrap().push(prompt.to_string());
                if route.model == "first-unavailable" {
                    Err(GatewayError::Unavailable("模型未开通".into()))
                } else {
                    Ok("二次元赛璐璐风格，保留原人物身份与姿势，线条干净，平涂色块与柔和阴影，背景材质清晰，光线明亮通透，画面完整无水印。".repeat(5))
                }
            }
            async fn media(
                &self,
                _route: &ModelRoute,
                _request: &crate::ports::MediaRequest,
            ) -> Result<crate::ports::GeneratedMedia, GatewayError> {
                Err(GatewayError::Failed("测试只调用文本模型".into()))
            }
        }
        let gateway = Arc::new(FallbackGateway {
            prompts: Mutex::new(Vec::new()),
        });
        let refiner = PromptRefiner::new(Arc::new(FallbackRoutes), gateway.clone(), test_costs());
        let outcome = refiner
            .refine_for_target_with_instruction(
                ProjectId::new(),
                "二次元化",
                None,
                1,
                "job:image-edit-fallback",
                Some(prompt_skill_target(
                    JobKind::Image,
                    "bailian",
                    "qwen-image-2.0-pro",
                )),
                None,
                None,
                Some("保持底图人物身份、姿势和构图不变，只补全画风与细节"),
            )
            .await
            .unwrap();
        assert_eq!(outcome.model, "second-available");
        assert!(!outcome.prompt.is_empty());
        let prompts = gateway.prompts.lock().unwrap();
        assert!(prompts
            .iter()
            .all(|prompt| prompt.contains("保持底图人物身份、姿势和构图不变，只补全画风与细节")));
    }

    #[tokio::test]
    async fn rework_parameters_refine_the_merged_user_seed() {
        let gateway = Arc::new(SequenceGateway::new([r#"
```json
{"prompt":"雨夜天台，修好角色手部，保持原场景","provider":"minimax","model":"wrong-model","width":1920,"height":1080,"fps":24,"duration_s":7.5,"steps":36,"seed":444}
```
"#
        .to_string()]));
        let refiner = PromptRefiner::new(Arc::new(TextRoute), gateway.clone(), test_costs());
        let original = serde_json::json!({
            "prompt": "雨夜天台",
            "provider": "ark",
            "model": "doubao-seedream-5-0-pro-260628",
            "width": 1280,
            "height": 720,
            "seed": 111,
            "steps": 30
        });
        let candidate = serde_json::json!({
            "prompt": "雨夜天台",
            "width": 1920,
            "height": 720,
            "seed": 333,
            "steps": 30
        });
        let result = refiner
            .reset_rework_parameters(
                ProjectId::new(),
                "image",
                &original,
                &candidate,
                "修好角色手部并改成横屏",
                "asset-1",
            )
            .await
            .unwrap();
        assert_eq!(result["prompt"], "雨夜天台，修好角色手部，保持原场景");
        assert_eq!(result["width"], 1920);
        assert_eq!(result["height"], 1080);
        assert_eq!(result["fps"], 24);
        assert_eq!(result["duration_s"], 7.5);
        assert_eq!(result["steps"], 36);
        assert_eq!(result["seed"], 444);
        assert_eq!(result["provider"], "ark");
        assert_eq!(result["model"], "doubao-seedream-5-0-pro-260628");
        let prompt = gateway.prompts.lock().unwrap();
        assert!(prompt[0].contains("修好角色手部并改成横屏"));
        assert!(prompt[0].contains("\"seed\": 333"));
        assert!(prompt[0].contains("\"seed\": 111"));
    }

    #[tokio::test]
    async fn rework_parameters_do_not_clear_existing_prompt_when_ai_returns_blank() {
        let gateway = Arc::new(SequenceGateway::new([
            r#"{"prompt":"   ","width":1280}"#.to_string()
        ]));
        let refiner = PromptRefiner::new(Arc::new(TextRoute), gateway, test_costs());
        let original = serde_json::json!({
            "prompt": "红裙女孩站在海边",
            "provider": "ark",
            "model": "doubao-seedream-5-0-pro-260628"
        });
        let candidate = serde_json::json!({"prompt": "红裙女孩站在海边", "width": 1280});
        let result = refiner
            .reset_rework_parameters(
                ProjectId::new(),
                "image",
                &original,
                &candidate,
                "改成夜景",
                "asset-blank-prompt",
            )
            .await
            .unwrap();
        assert_eq!(result["prompt"], "红裙女孩站在海边");
        assert_eq!(result["width"], 1280);
    }

    #[tokio::test]
    async fn rework_parameters_reject_invalid_ai_json_and_bounds() {
        let invalid_json = Arc::new(SequenceGateway::new(["不是 JSON".to_string()]));
        let refiner = PromptRefiner::new(Arc::new(TextRoute), invalid_json, test_costs());
        let error = refiner
            .reset_rework_parameters(
                ProjectId::new(),
                "image",
                &serde_json::json!({"prompt": "原画面"}),
                &serde_json::json!({"prompt": "原画面", "width": 1280}),
                "放大主体",
                "asset-2",
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("合法 JSON"), "{error}");

        let out_of_range = Arc::new(SequenceGateway::new([
            r#"{"prompt":"错误参数","width":0}"#.to_string()
        ]));
        let refiner = PromptRefiner::new(Arc::new(TextRoute), out_of_range, test_costs());
        let error = refiner
            .reset_rework_parameters(
                ProjectId::new(),
                "image",
                &serde_json::json!({"prompt": "原画面"}),
                &serde_json::json!({"prompt": "原画面", "width": 1280}),
                "放大主体",
                "asset-3",
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("width"), "{error}");
    }

    #[tokio::test]
    async fn rework_parameters_automatically_try_the_next_available_text_model() {
        struct FallbackRoutes;
        impl ModelRouteResolver for FallbackRoutes {
            fn resolve(
                &self,
                _project_id: ProjectId,
                _kind: JobKind,
            ) -> Result<Option<ModelRoute>, String> {
                Ok(Some(ModelRoute {
                    provider: "deepseek".into(),
                    base_url: "http://127.0.0.1:8080/v1".into(),
                    model: "first-unavailable".into(),
                    api_key_env: None,
                    timeout_secs: 30,
                    options: serde_json::json!({}),
                }))
            }

            fn resolve_candidates_for(
                &self,
                project_id: ProjectId,
                requirement: &ModelRouteRequirement,
            ) -> Result<Vec<ModelRoute>, String> {
                let first = self.resolve(project_id, requirement.kind)?.unwrap();
                Ok(vec![
                    first,
                    ModelRoute {
                        provider: "deepseek".into(),
                        base_url: "http://127.0.0.1:8080/v1".into(),
                        model: "second-available".into(),
                        api_key_env: None,
                        timeout_secs: 30,
                        options: serde_json::json!({}),
                    },
                ])
            }
        }
        struct FallbackGateway {
            calls: Mutex<Vec<String>>,
        }
        #[async_trait::async_trait]
        impl ModelGateway for FallbackGateway {
            async fn chat(
                &self,
                route: &ModelRoute,
                _prompt: &str,
                _max_tokens: u64,
            ) -> Result<String, GatewayError> {
                self.calls.lock().unwrap().push(route.model.clone());
                if route.model == "first-unavailable" {
                    Err(GatewayError::Unavailable("模型未开通".into()))
                } else {
                    Ok(r#"{"prompt":"可用模型输出","width":1024}"#.into())
                }
            }
            async fn media(
                &self,
                _route: &ModelRoute,
                _request: &crate::ports::MediaRequest,
            ) -> Result<crate::ports::GeneratedMedia, GatewayError> {
                Err(GatewayError::Failed("测试只调用文本模型".into()))
            }
        }
        let gateway = Arc::new(FallbackGateway {
            calls: Mutex::new(Vec::new()),
        });
        let refiner = PromptRefiner::new(Arc::new(FallbackRoutes), gateway.clone(), test_costs());
        let result = refiner
            .reset_rework_parameters(
                ProjectId::new(),
                "image",
                &serde_json::json!({"prompt": "原画面"}),
                &serde_json::json!({"prompt": "原画面", "width": 1280}),
                "修改",
                "asset-fallback",
            )
            .await
            .unwrap();
        assert_eq!(result["prompt"], "可用模型输出");
        assert_eq!(
            *gateway.calls.lock().unwrap(),
            vec!["first-unavailable", "second-available"]
        );
    }

    #[tokio::test]
    async fn empty_later_round_keeps_previous_prompt() {
        let long_valid = "雨夜天台，冷蓝霓虹映在积水里，主角穿深色风衣，低机位广角镜头缓慢推近，远处广告牌反射，35mm电影胶片颗粒与浅景深。".repeat(4);
        let gateway = Arc::new(SequenceGateway::new([long_valid.clone(), String::new()]));
        let refiner = PromptRefiner::new(Arc::new(TextRoute), gateway, test_costs());
        let outcome = refiner
            .refine_for_target(
                ProjectId::new(),
                &long_valid,
                None,
                2,
                "job:image-2",
                Some(prompt_skill_target(
                    JobKind::Image,
                    "ark",
                    "doubao-seedream-5-0-pro-260628",
                )),
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(outcome.rounds.len(), 2);
        assert_eq!(outcome.prompt, long_valid);
    }

    #[tokio::test]
    async fn prompt_session_cannot_read_a_user_session_or_another_project() {
        let gateway = Arc::new(SequenceGateway::new(["霓虹雨夜细节补充".repeat(20)]));
        let sessions = Arc::new(SessionStore::default());
        let project_id = ProjectId::new();
        let other_project = ProjectId::new();
        let session_id = AgentSessionId::new();
        let mut user_session =
            AgentSession::new(session_id, Some(project_id), Some("普通 Agent 会话")).unwrap();
        user_session.identity = "assistant".into();
        sessions.insert_session(&user_session).unwrap();

        let refiner = PromptRefiner::new(Arc::new(TextRoute), gateway.clone(), test_costs())
            .with_sessions(sessions.clone());
        let error = refiner
            .refine_for_target(
                project_id,
                "霓虹雨夜",
                None,
                1,
                "job:image-user-session",
                Some(prompt_skill_target(
                    JobKind::Image,
                    "ark",
                    "doubao-seedream-5-0-pro-260628",
                )),
                Some(session_id),
                None,
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("普通 Agent 会话"));

        let prompt_session_id = AgentSessionId::new();
        let mut owned =
            AgentSession::new(prompt_session_id, Some(project_id), Some("提示词子会话")).unwrap();
        owned.identity = PROMPT_REFINER_IDENTITY.into();
        sessions.insert_session(&owned).unwrap();
        let error = refiner
            .refine_for_target(
                other_project,
                "霓虹雨夜",
                None,
                1,
                "job:image-other-project",
                Some(prompt_skill_target(
                    JobKind::Image,
                    "ark",
                    "doubao-seedream-5-0-pro-260628",
                )),
                Some(prompt_session_id),
                None,
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("跨工程"));
        assert!(gateway.prompts.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn media_prompt_optimizer_injects_visual_brief_as_grounded_context() {
        let gateway = Arc::new(SequenceGateway::new([
            "把深色风衣换成红色羽绒服，女孩穿红色羽绒服站在雨夜天台，保持人物身份、姿势和构图与底图一致。".to_string(),
        ]));
        let refiner = PromptRefiner::new(Arc::new(TextRoute), gateway.clone(), test_costs());
        let target = prompt_skill_target(JobKind::Image, "bailian", "qwen-image-2.0");
        let outcome = refiner
            .optimize_media_prompt_with_visual_brief(
                ProjectId::new(),
                "把深色风衣换成红色羽绒服",
                "图1是待编辑底图。编辑要求：把深色风衣换成红色羽绒服",
                None,
                1,
                "job:visual-brief",
                Some(target),
                None,
                None,
                None,
                Some("图1（base/底图）：可见一位黑色长发女性，身穿深色风衣，侧身回头，背景是夜晚城市街头。"),
            )
            .await
            .unwrap();
        assert!(outcome.prompt.contains("红色羽绒服"));
        let prompts = gateway.prompts.lock().unwrap();
        let prompt = &prompts[0];
        assert!(prompt.contains("参考图视觉简报"));
        assert!(prompt.contains("身穿深色风衣"));
        assert!(prompt.contains("简报没有的内容一律禁止编造"));
        assert!(!prompt.contains("你看不到底图"));
        assert!(prompt.contains("人物与面部一致性"));
        assert!(prompt.contains("图N 负责角色身份/人脸参考"));
        assert!(prompt.contains("都不等于换脸"));
        assert!(prompt.contains("多人画面"));
        assert!(prompt.contains("人物年龄"));
        assert!(prompt.contains("年龄阶段与年龄感"));
        assert!(prompt.contains("变老、变年轻"));
    }

    #[test]
    fn diffusion_refine_prompt_with_visual_brief_drops_blind_base_rule() {
        let target = PromptTarget {
            kind: JobKind::Image,
            provider: "comfyui".into(),
            model: "sd15-emaonly".into(),
            workflow_ref: Some("sd15_i2i".into()),
        };
        let skill = select_prompt_skill(Some(&target));
        let blind = build_media_refine_prompt(
            "把整张图改成油画风格",
            Some("把整张图改成油画风格，保留人物姿势和构图"),
            None,
            "focus",
            1,
            1,
            Some(&target),
            skill,
            &[],
            Some("把编辑要求改写成英文目标画面"),
            None,
        );
        assert!(blind.contains("你看不到底图"));
        assert!(!blind.contains("参考图视觉简报"));
        let with_brief = build_media_refine_prompt(
            "把整张图改成油画风格",
            Some("把整张图改成油画风格，保留人物姿势和构图"),
            None,
            "focus",
            1,
            1,
            Some(&target),
            skill,
            &[],
            Some("把编辑要求改写成英文目标画面"),
            Some("图1（base/底图）：可见一位黑发女性穿深色风衣站在街边。"),
        );
        assert!(!with_brief.contains("你看不到底图"));
        assert!(with_brief.contains("参考图视觉简报"));
        assert!(with_brief.contains("可见一位黑发女性穿深色风衣站在街边"));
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
                shot_id: String::new(),
                episode: None,
                scene_id: String::new(),
                shot_size: String::new(),
                camera_move: String::new(),
                emotion: String::new(),
                transition: String::new(),
                shot_context: String::new(),
                references: vec![],
                characters: vec![],
                dialogue: vec![],
                negative: vec![],
                duration_ms: None,
                aspect_ratio: String::new(),
                post_tts: false,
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
                shot_id: String::new(),
                episode: None,
                scene_id: String::new(),
                shot_size: String::new(),
                camera_move: String::new(),
                emotion: String::new(),
                transition: String::new(),
                shot_context: String::new(),
                references: vec![],
                characters: vec![],
                dialogue: vec![],
                negative: vec![],
                duration_ms: None,
                aspect_ratio: String::new(),
                post_tts: false,
                max_chars: None,
                project: None,
            })
            .unwrap_err();
        assert!(matches!(err, AppError::Domain(_)));
    }
}
