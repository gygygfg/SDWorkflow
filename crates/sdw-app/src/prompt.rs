//! 提示词编译与 AI 循环细化用例。纯函数在 domain，这里只提供应用层入口。

use std::sync::{Arc, OnceLock};

use serde::Deserialize;
use serde_json::Value;

use sdw_domain::agent::{AgentMessage, AgentSession, PROMPT_REFINER_IDENTITY};
use sdw_domain::ids::{AgentSessionId, ProjectId};
use sdw_domain::job::JobKind;
use sdw_domain::prompt::{compile, render_project_context, PromptPlan, PromptRequest};

use crate::cost::CostService;
use crate::error::AppError;
use crate::ports::{
    AgentRepo, ModelGateway, ModelRouteRequirement, ModelRouteResolver, UsageStats,
};

pub const DEFAULT_PROMPT_REFINE_ROUNDS: u32 = 2;
pub const MAX_PROMPT_REFINE_ROUNDS: u32 = 3;
pub const PROMPT_REFINE_OUTPUT_TOKENS: u64 = 1_600;
pub const MAX_REFINED_PROMPT_CHARS: usize = 6_000;
const REWORK_PARAMETER_OUTPUT_TOKENS: u64 = 1_600;
/// 媒体模型提示词的硬约束：最终提交给模型的提示词必须**大于**该长度。
pub const PROMPT_MIN_CHARS_EXCLUSIVE: usize = 200;
const PROMPT_HARD_MAX_ROUNDS: u32 = 8;
const PROMPT_SESSION_MESSAGE_LIMIT: usize = 40;
const PROMPT_SESSION_MESSAGE_CHARS: usize = 1_600;
const PROMPT_SESSION_TRANSCRIPT_CHARS: usize = 12_000;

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptTarget {
    pub kind: JobKind,
    pub provider: String,
    pub model: String,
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
    #[serde(default)]
    pub kinds: Vec<String>,
    #[serde(default)]
    pub recommended_max_chars: usize,
    #[serde(default)]
    pub instructions: String,
    #[serde(default)]
    pub template: String,
}

#[derive(Debug, Deserialize)]
struct PromptSkillCatalog {
    #[serde(default)]
    hard_min_chars: usize,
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
            skill.models.is_empty()
                || skill
                    .models
                    .iter()
                    .any(|pattern| model.contains(&pattern.to_ascii_lowercase()))
        })
        .max_by_key(|skill| {
            let provider_score = if skill.providers.is_empty() { 0 } else { 8 };
            let model_score = if skill.models.is_empty() { 0 } else { 4 };
            let kind_score = if skill.kinds.is_empty() { 0 } else { 2 };
            let model_specificity = skill.models.iter().map(String::len).max().unwrap_or(0);
            provider_score + model_score + kind_score + model_specificity
        })
}

#[derive(Debug, Clone, PartialEq)]
pub struct PromptRefineOutcome {
    pub prompt: String,
    pub rounds: Vec<PromptRefineRound>,
    pub model: String,
    pub usage: UsageStats,
    pub skill_id: Option<String>,
    pub skill_title: Option<String>,
    pub skill_source_kind: Option<String>,
    pub skill_source_url: Option<String>,
    pub session_id: Option<String>,
    pub min_chars: usize,
}

#[derive(Clone)]
pub struct PromptRefiner {
    routes: Arc<dyn ModelRouteResolver>,
    gateway: Arc<dyn ModelGateway>,
    costs: Arc<CostService>,
    sessions: Option<Arc<dyn AgentRepo>>,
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
        }
    }

    /// 装配会话仓储后，每个任务会拥有独立、无工具的提示词子会话。
    pub fn with_sessions(mut self, sessions: Arc<dyn AgentRepo>) -> Self {
        self.sessions = Some(sessions);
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
            let generated = parse_parameter_object(&raw)?;
            let merged = crate::review::merge_generation_parameters(candidate, Some(&generated));
            let merged = crate::review::merge_generation_parameters(original, Some(&merged));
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
    /// - 自动循环直到最终提示词满足「>200 字符」硬约束。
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
        let base = base_prompt.trim().to_string();
        if base.is_empty() {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "待细化的提示词不能为空",
            )));
        }
        let skill = select_prompt_skill(target.as_ref());
        let minimum_chars = prompt_skill_catalog()
            .hard_min_chars
            .max(PROMPT_MIN_CHARS_EXCLUSIVE);
        let skill_fields = prompt_skill_fields(skill);
        if rounds == 0 {
            return Ok(PromptRefineOutcome {
                prompt: base,
                rounds: Vec::new(),
                model: "none".into(),
                usage: UsageStats::default(),
                skill_id: skill_fields.0,
                skill_title: skill_fields.1,
                skill_source_kind: skill_fields.2,
                skill_source_url: skill_fields.3,
                session_id: session_id.map(|id| id.to_string()),
                min_chars: minimum_chars,
            });
        }
        let routes = self
            .routes
            .resolve_candidates_for(project_id, &ModelRouteRequirement::for_kind(JobKind::Text))
            .map_err(AppError::internal)?;
        if routes.is_empty() {
            return Err(AppError::unavailable(
                "未配置 models/text，无法让 AI 循环细化提示词",
            ));
        }

        let mut current = base.clone();
        let mut history = Vec::new();
        let mut total_usage = UsageStats::default();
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
        loop {
            round += 1;
            let needs_hard_constraint = current.chars().count() <= minimum_chars;
            if round > requested_rounds && !needs_hard_constraint {
                break;
            }
            if round > PROMPT_HARD_MAX_ROUNDS {
                break;
            }
            let focus = refine_focus(round, requested_rounds);
            let prompt = build_refine_prompt(
                &current,
                context,
                &focus,
                round,
                requested_rounds,
                target.as_ref(),
                skill,
                minimum_chars,
                &transcript,
                extra_instruction,
            );
            let mut failures = Vec::new();
            let mut succeeded = None;
            for route in &routes {
                let ticket = self
                    .costs
                    .authorize_text(
                        route,
                        format!("提示词细化（第 {round}/{requested_rounds} 轮）"),
                        prompt.chars().count(),
                        PROMPT_REFINE_OUTPUT_TOKENS,
                        subject.to_string(),
                        Some(project_id),
                    )
                    .await?;
                match self
                    .gateway
                    .chat_with_usage(route, &prompt, PROMPT_REFINE_OUTPUT_TOKENS)
                    .await
                {
                    Ok((raw, usage)) => {
                        self.costs.settle(&ticket, usage)?;
                        succeeded = Some((route.model.clone(), raw, usage));
                        break;
                    }
                    Err(error) => {
                        self.costs.release(&ticket);
                        failures.push(format!("{}: {error}", route.model));
                    }
                }
            }
            let Some((model, raw, usage)) = succeeded else {
                return Err(AppError::unavailable(format!(
                    "文本模型候选均不可用，提示词细化失败：{}",
                    failures.join("；")
                )));
            };
            used_model = model;
            total_usage.prompt_tokens += usage.prompt_tokens;
            total_usage.completion_tokens += usage.completion_tokens;
            total_usage.media_seconds += usage.media_seconds;
            total_usage.characters += usage.characters;

            let output = clean_refined_prompt(&raw);
            if !output.is_empty() {
                let current_chars = current.chars().count();
                let output_chars = output.chars().count();
                if output_chars > minimum_chars || current_chars <= minimum_chars {
                    current = output.clone();
                }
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
        let final_chars = current.chars().count();
        if final_chars <= minimum_chars {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                format!(
                    "提示词细化 {round} 轮后仍只有 {final_chars} 字符，未满足“大于 {minimum_chars} 字符”的硬约束"
                ),
            )));
        }
        let assistant_message =
            AgentMessage::assistant(session_id.unwrap_or_default(), current.clone(), Vec::new())?;
        self.append_prompt_message(session_id, &assistant_message)?;
        Ok(PromptRefineOutcome {
            prompt: current,
            rounds: history,
            model: used_model,
            usage: total_usage,
            skill_id: skill_fields.0,
            skill_title: skill_fields.1,
            skill_source_kind: skill_fields.2,
            skill_source_url: skill_fields.3,
            session_id: session_id.map(|id| id.to_string()),
            min_chars: minimum_chars,
        })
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
            provider 与 model 必须原样保留，绝不能切换生图或视频模型。\n\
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
        return "补全主体动作、环境层次、道具、服装、光线、色彩、材质、情绪与镜头构图，并严格保持项目设定一致；最终正文必须超过 200 个字符。".into();
    }
    match round {
        1 => "第一轮：补全主体动作、环境层次、道具、服装、光线、色彩、材质、情绪与镜头构图；把空泛词改写成可绘制的具体视觉细节。".into(),
        2 => "第二轮：审阅上一轮，继续补充微表情、空间纵深、镜头运动、声音暗示、连续性与角色一致性锚点，删除重复、冲突和空泛描述。".into(),
        _ if round <= rounds => "审校轮：从导演与美术指导视角确认主体、角色、场景、画风、光线和镜头高度一致，删除重复与冲突，输出可直接提交给目标模型的最终提示词。".into(),
        _ => format!(
            "硬约束补充轮（当前仍不足 {PROMPT_MIN_CHARS_EXCLUSIVE} 字符）：保留原始意图和已确认设定，补充真正可见的细节，不要靠重复字词凑长度；最终必须超过 {PROMPT_MIN_CHARS_EXCLUSIVE} 个字符。"
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_refine_prompt(
    current: &str,
    context: Option<&str>,
    focus: &str,
    round: u32,
    rounds: u32,
    target: Option<&PromptTarget>,
    skill: Option<&PromptSkill>,
    minimum_chars: usize,
    transcript: &[AgentMessage],
    extra_instruction: Option<&str>,
) -> String {
    let context = context.map(str::trim).filter(|text| !text.is_empty());
    let mut prompt = String::new();
    prompt.push_str(
        "你是 SDWorkflow 的任务级提示词子会话。这个子会话没有工具，只负责把当前任务的提示词改到可直接提交给媒体模型；不要请求工具，也不要改变用户核心意图。\n",
    );
    prompt.push_str(&format!(
        "这是第 {round}/{rounds} 轮，至少需要超过 {minimum_chars} 个字符。\n本轮目标：{focus}\n"
    ));
    prompt.push_str(
        "硬约束：最终提示词必须大于 200 个字符；保留人物、场景、画风、时代、镜头与限制条件；优先补充可见细节而不是形容词堆砌；不要靠重复字词凑长度；只输出最终提示词正文，不要标题、编号、Markdown、JSON 或引号。\n",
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
                "建议上限：约 {} 字符；系统硬约束仍以“大于 {} 字符”为准。\n",
                skill.recommended_max_chars, minimum_chars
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
        prompt.push_str("\n【项目创作设定】\n");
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

#[cfg(test)]
mod refine_tests {
    use std::collections::{HashMap, VecDeque};
    use std::sync::Mutex;

    use super::*;
    use crate::ports::GatewayError;
    use crate::ports::ModelRoute;
    use crate::ports::RepoResult;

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
        }
    }

    #[test]
    fn catalog_skills_keep_traceable_sources_and_select_by_model() {
        assert!(prompt_skills().len() >= 7);
        for skill in prompt_skills() {
            if skill.id != "generic-media" {
                assert!(!skill.source_kind.trim().is_empty(), "{}", skill.id);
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

    #[tokio::test]
    async fn refinement_loops_past_requested_rounds_until_over_200_chars() {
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
        assert_eq!(outcome.rounds.len(), 2);
        assert!(outcome.prompt.chars().count() > PROMPT_MIN_CHARS_EXCLUSIVE);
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
        assert!(revised.prompt.chars().count() > PROMPT_MIN_CHARS_EXCLUSIVE);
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
                Some(prompt_skill_target(JobKind::Image, "comfyui", "sd15-fp16")),
                None,
                None,
                Some("保持底图人物身份、姿势和构图不变，只补全画风与细节"),
            )
            .await
            .unwrap();
        assert_eq!(outcome.model, "second-available");
        assert!(outcome.prompt.chars().count() > PROMPT_MIN_CHARS_EXCLUSIVE);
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
    async fn short_later_round_does_not_discard_a_valid_refined_prompt() {
        let long_valid = "雨夜天台，冷蓝霓虹映在积水里，主角穿深色风衣，低机位广角镜头缓慢推近，远处广告牌反射，35mm电影胶片颗粒与浅景深。".repeat(4);
        let short_invalid = "只剩一个很短的提示词。".repeat(4);
        let gateway = Arc::new(SequenceGateway::new([long_valid.clone(), short_invalid]));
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
        assert!(outcome.prompt.chars().count() > PROMPT_MIN_CHARS_EXCLUSIVE);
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
