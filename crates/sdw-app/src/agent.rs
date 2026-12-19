//! Agent 对话编排：会话持久化、工具调用循环、事件通知。
//!
//! 安全边界与作业执行器一致：只允许 loopback 模型地址；云端调用必须先接入
//! 花费确认网关。工具面由 `ToolExecutor` 注入，本层不关心具体工具实现。

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::json;

use sdw_domain::agent::{
    agent_identity, default_agent_identity, derived_title, AgentMessage, AgentSession, ToolSpec,
    DEFAULT_SESSION_TITLE,
};
use sdw_domain::events::EventTopic;
use sdw_domain::ids::{AgentSessionId, ProjectId};

use crate::cost::{text_estimate_chars, CostService};
use crate::error::AppError;
use crate::page::{clamp_limit, finish, Page};
use crate::ports::{
    AgentModel, AgentRepo, AgentRouteResolver, GatewayError, ProjectRepo, SharedEventSink,
    ToolApprovalGate, ToolApprovalPolicy, ToolAsk, ToolExecutor,
};

/// 回灌给模型的历史消息上限。超过后只保留最近的消息，避免上下文无限增长。
const HISTORY_LIMIT: usize = 200;
/// 单轮对话里允许的最大工具调用轮次，防止模型陷入死循环。
pub const MAX_TOOL_ROUNDS: usize = 8;
/// 估价时按输出上限保守估算；实际请求会带同一个 `max_tokens`。
pub const MAX_OUTPUT_TOKENS: u64 = 1000;
pub const MAX_SUBAGENT_DEPTH: usize = 2;
pub const SUBAGENT_TOOL: &str = "agent_subtask";
/// 送给模型的历史字符预算。超过后从最早的完整“用户轮次”开始丢弃。
pub const CONTEXT_CHAR_BUDGET: usize = 24_000;

/// 历史压缩：只压缩超过预算、即将被丢弃的旧轮次，最多读 12k 字符。
const SUMMARY_MAX_CHARS: usize = 12_000;
const SUMMARY_OUTPUT_TOKENS: u64 = 600;
const SUMMARY_MIN_CHARS: usize = 500;

const SHARED_RULES: &str = "\
规则：\n\
1. 需要工程、素材、作业、时间轴的真实数据时，先调用工具，不要编造 ID 或结果。\n\
2. 工具返回错误时，如实说明并给出下一步建议，不要把失败说成成功。\n\
3. 你不能删除/归档工程、不能替用户确认审阅或花费；这些只能由用户在界面操作。\n\
4. 创建作业代表排队，不代表已经生成完成；完成情况需要再查询 job_list。\n\
5. 回答使用中文，简洁、直接，必要时列步骤或表格。";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewAgentSession {
    pub project_id: Option<ProjectId>,
    pub title: Option<String>,
    pub identity: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatOutcome {
    pub session: AgentSession,
    /// 本轮新增的消息，按时间顺序。
    pub messages: Vec<AgentMessage>,
}

/// 默认不审批任何工具（生产由配置策略覆盖）。
struct NoApprovalPolicy;
impl ToolApprovalPolicy for NoApprovalPolicy {
    fn requires_approval(&self, _tool: &str, _project_id: Option<ProjectId>) -> bool {
        false
    }
}

struct AllowAllApprovals;
#[async_trait]
impl ToolApprovalGate for AllowAllApprovals {
    async fn ask(&self, _ask: ToolAsk) -> sdw_domain::agent::ToolDecision {
        sdw_domain::agent::ToolDecision::Approve
    }
    async fn pending(&self) -> Option<ToolAsk> {
        None
    }
    async fn answer(&self, _id: &str, _decision: sdw_domain::agent::ToolDecision) -> bool {
        false
    }
}

pub struct AgentService {
    sessions: Arc<dyn AgentRepo>,
    projects: Arc<dyn ProjectRepo>,
    routes: Arc<dyn AgentRouteResolver>,
    model: Arc<dyn AgentModel>,
    tools: Arc<dyn ToolExecutor>,
    costs: Arc<CostService>,
    approvals: Arc<dyn ToolApprovalGate>,
    approval_policy: Arc<dyn ToolApprovalPolicy>,
    events: SharedEventSink,
}

impl AgentService {
    pub fn new(
        sessions: Arc<dyn AgentRepo>,
        projects: Arc<dyn ProjectRepo>,
        routes: Arc<dyn AgentRouteResolver>,
        model: Arc<dyn AgentModel>,
        tools: Arc<dyn ToolExecutor>,
        costs: Arc<CostService>,
        events: SharedEventSink,
    ) -> Self {
        Self {
            sessions,
            projects,
            routes,
            model,
            tools,
            costs,
            approvals: Arc::new(AllowAllApprovals),
            approval_policy: Arc::new(NoApprovalPolicy),
            events,
        }
    }

    /// 装配工具审批网关/策略；默认是全部放行。
    pub fn with_tool_approval(
        mut self,
        approvals: Arc<dyn ToolApprovalGate>,
        policy: Arc<dyn ToolApprovalPolicy>,
    ) -> Self {
        self.approvals = approvals;
        self.approval_policy = policy;
        self
    }

    pub async fn pending_tool_approval(&self) -> Option<ToolAsk> {
        self.approvals.pending().await
    }

    pub async fn answer_tool_approval(
        &self,
        id: &str,
        decision: sdw_domain::agent::ToolDecision,
    ) -> bool {
        self.approvals.answer(id, decision).await
    }

    pub fn create_session(&self, input: NewAgentSession) -> Result<AgentSession, AppError> {
        if let Some(project_id) = input.project_id {
            self.projects
                .get(&project_id)?
                .ok_or_else(|| AppError::not_found(format!("工程 {project_id} 不存在")))?;
        }
        let session = AgentSession::with_identity(
            AgentSessionId::new(),
            input.project_id,
            input.title.as_deref(),
            input.identity.as_deref(),
        )?;
        self.sessions.insert_session(&session)?;
        self.publish(&session);
        Ok(session)
    }

    /// 切换已有会话的标题或身份；只允许内置身份，`None` 表示保持原值。
    pub fn update_session(
        &self,
        id: AgentSessionId,
        title: Option<&str>,
        identity: Option<&str>,
    ) -> Result<AgentSession, AppError> {
        let mut session = self.get_session(id)?;
        if let Some(title) = title {
            session.rename(title)?;
        }
        if let Some(identity) = identity {
            session.set_identity(identity)?;
        }
        self.sessions.update_session(&session)?;
        self.publish(&session);
        Ok(session)
    }

    pub fn list_sessions(
        &self,
        project_id: Option<ProjectId>,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<Page<AgentSession>, AppError> {
        if let Some(project_id) = project_id {
            self.projects
                .get(&project_id)?
                .ok_or_else(|| AppError::not_found(format!("工程 {project_id} 不存在")))?;
        }
        let limit = clamp_limit(limit);
        let items = self
            .sessions
            .list_sessions(project_id.as_ref(), limit + 1, cursor)?;
        Ok(finish(items, limit, |s| s.id.to_string()))
    }

    pub fn get_session(&self, id: AgentSessionId) -> Result<AgentSession, AppError> {
        self.sessions
            .get_session(&id)?
            .ok_or_else(|| AppError::not_found(format!("会话 {id} 不存在")))
    }

    pub fn messages(
        &self,
        id: AgentSessionId,
        limit: usize,
    ) -> Result<Vec<AgentMessage>, AppError> {
        self.get_session(id)?;
        Ok(self.sessions.messages(&id, clamp_limit(limit))?)
    }

    pub fn tool_specs(&self) -> Vec<ToolSpec> {
        let mut specs = self.tools.specs();
        if let Ok(spec) = subagent_spec() {
            specs.push(spec);
        }
        specs
    }

    /// 运行一轮对话：落库用户消息 → 反复调用模型/工具 → 落库最终回答。
    pub async fn chat(
        &self,
        session_id: AgentSessionId,
        content: &str,
    ) -> Result<ChatOutcome, AppError> {
        self.chat_with_depth(session_id, content, 0).await
    }

    fn chat_with_depth<'a>(
        &'a self,
        session_id: AgentSessionId,
        content: &'a str,
        depth: usize,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<ChatOutcome, AppError>> + Send + 'a>,
    > {
        Box::pin(async move {
            let mut session = self.get_session(session_id)?;
            let user_message = AgentMessage::user(session_id, content)?;
            self.sessions.append_message(&user_message)?;

            // 第一条用户消息作为会话标题，避免列表里全是“新对话”。
            if session.title == DEFAULT_SESSION_TITLE
                && self.sessions.messages(&session_id, 2)?.len() <= 1
            {
                session.rename(derived_title(content))?;
            } else {
                session.touch();
            }
            self.sessions.update_session(&session)?;

            let route = self
                .routes
                .resolve_text(session.project_id)
                .map_err(AppError::internal)?
                .ok_or_else(|| {
                    AppError::unavailable("未配置 models/text，请先在配置页启用本地对话模型")
                })?;

            let mut tools = self.tools.specs();
            if depth == 0 {
                tools.push(subagent_spec()?);
            }
            let mut history = self.sessions.messages(&session_id, HISTORY_LIMIT)?;
            let mut turn = vec![user_message];
            let mut omitted = 0usize;
            let mut compacted: Option<String> = None;
            let mut compact_attempted = false;

            for round in 0..MAX_TOOL_ROUNDS {
                if let Some(keep_from) = trim_plan(&history) {
                    let dropped: Vec<AgentMessage> = history.drain(0..keep_from).collect();
                    omitted += dropped.len();
                    // 首次溢出时让模型把被丢弃的旧轮次压成摘要；失败就退回“已省略”提示。
                    if !compact_attempted {
                        compact_attempted = true;
                        if let Ok(Some(text)) =
                            self.summarize_history(&session, &route, &dropped).await
                        {
                            compacted = Some(text);
                            omitted = 0;
                        }
                    }
                }
                let mut prompt = Vec::with_capacity(history.len() + 3);
                prompt.push(AgentMessage::system(
                    session_id,
                    system_prompt(&session.identity, session.project_id),
                ));
                if let Some(text) = &compacted {
                    prompt.push(AgentMessage::system(
                        session_id,
                        format!("更早对话的压缩摘要（供你理解上下文）：{text}"),
                    ));
                }
                if omitted > 0 {
                    prompt.push(AgentMessage::system(
                        session_id,
                        format!("更早的 {omitted} 条对话因上下文长度限制已省略。"),
                    ));
                }
                prompt.extend(history.iter().cloned());

                let summary = format!("Agent 对话「{}」第 {} 轮模型调用", session.title, round + 1);
                let ticket = self
                    .costs
                    .authorize_text(
                        &route,
                        summary,
                        text_estimate_chars(&prompt),
                        MAX_OUTPUT_TOKENS,
                        format!("agent:{session_id}"),
                        session.project_id,
                    )
                    .await?;

                let reply = self
                    .model
                    .chat(&route, &prompt, &tools, MAX_OUTPUT_TOKENS)
                    .await
                    .map_err(gateway_error)?;
                self.costs.settle(&ticket, reply.usage)?;

                let content = reply.content.unwrap_or_default().trim().to_string();
                if reply.tool_calls.is_empty() {
                    let content = if content.is_empty() {
                        "（模型没有返回文本）".to_string()
                    } else {
                        content
                    };
                    let message = AgentMessage::assistant(session_id, content, Vec::new())?;
                    self.append(&message, &mut history, &mut turn)?;
                    self.publish(&session);
                    return Ok(ChatOutcome {
                        session,
                        messages: turn,
                    });
                }

                let message =
                    AgentMessage::assistant(session_id, content, reply.tool_calls.clone())?;
                self.append(&message, &mut history, &mut turn)?;

                for call in reply.tool_calls {
                    let result = self.run_tool(&session, depth, &call).await;
                    let text = serde_json::to_string(&result).unwrap_or_else(|_| "null".into());
                    let message = AgentMessage::tool(session_id, call.id, text)?;
                    self.append(&message, &mut history, &mut turn)?;
                }
            }

            let message = AgentMessage::assistant(
                session_id,
                format!(
                    "工具调用超过 {MAX_TOOL_ROUNDS} 轮，已停止本轮对话。请缩小任务范围后重试。"
                ),
                Vec::new(),
            )?;
            self.append(&message, &mut history, &mut turn)?;
            self.publish(&session);
            Ok(ChatOutcome {
                session,
                messages: turn,
            })
        })
    }

    fn append(
        &self,
        message: &AgentMessage,
        history: &mut Vec<AgentMessage>,
        turn: &mut Vec<AgentMessage>,
    ) -> Result<(), AppError> {
        self.sessions.append_message(message)?;
        history.push(message.clone());
        turn.push(message.clone());
        Ok(())
    }

    async fn run_tool(
        &self,
        session: &AgentSession,
        depth: usize,
        call: &sdw_domain::agent::ToolCall,
    ) -> serde_json::Value {
        if self
            .approval_policy
            .requires_approval(&call.name, session.project_id)
        {
            let ask = ToolAsk {
                id: String::new(),
                session_id: session.id,
                project_id: session.project_id,
                tool: call.name.clone(),
                arguments: call.arguments.clone(),
                created_at: sdw_domain::time::now_ms(),
            };
            if self.approvals.ask(ask).await == sdw_domain::agent::ToolDecision::Reject {
                return json!({
                    "error": format!("用户拒绝了这个工具调用：{}", call.name),
                    "tool": call.name,
                    "rejected": true,
                });
            }
        }
        if call.name == SUBAGENT_TOOL {
            match self.run_subtask(session, depth, &call.arguments).await {
                Ok(value) => value,
                Err(error) => json!({ "error": error.to_string() }),
            }
        } else {
            self.tools
                .execute(&call.name, &call.arguments)
                .unwrap_or_else(|error| json!({ "error": error }))
        }
    }

    /// 子 Agent：新建一个子会话，用同一套模型/工具/花费网关跑一轮，返回最终回答。
    /// 子会话会出现在会话列表里，便于用户查看完整过程。
    async fn run_subtask(
        &self,
        parent: &AgentSession,
        depth: usize,
        arguments: &serde_json::Value,
    ) -> Result<serde_json::Value, AppError> {
        if depth + 1 >= MAX_SUBAGENT_DEPTH {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                format!("子 Agent 最多嵌套 {MAX_SUBAGENT_DEPTH} 层"),
            )));
        }
        let prompt = arguments
            .get("prompt")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| {
                AppError::Domain(sdw_domain::DomainError::validation(
                    "agent_subtask 需要非空 prompt",
                ))
            })?;
        let title = arguments
            .get("title")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(|text| text.chars().take(60).collect::<String>())
            .unwrap_or_else(|| format!("子任务：{}", derived_title(prompt)));

        let child = self.create_session(NewAgentSession {
            project_id: parent.project_id,
            title: Some(title),
            identity: Some(parent.identity.clone()),
        })?;
        let outcome = self.chat_with_depth(child.id, prompt, depth + 1).await?;
        let text = outcome
            .messages
            .iter()
            .rev()
            .find(|message| message.role == sdw_domain::agent::AgentRole::Assistant)
            .map(|message| message.content.clone())
            .unwrap_or_default();
        Ok(json!({
            "session_id": child.id.to_string(),
            "text": text,
            "messages": outcome.messages.len(),
        }))
    }

    /// 把即将被丢弃的旧消息压成摘要。失败不阻断主对话（调用方退回“已省略”）。
    async fn summarize_history(
        &self,
        session: &AgentSession,
        route: &crate::ports::ModelRoute,
        dropped: &[AgentMessage],
    ) -> Result<Option<String>, AppError> {
        let transcript = transcript_for_summary(dropped);
        if transcript.chars().count() < SUMMARY_MIN_CHARS {
            return Ok(None);
        }
        let messages = vec![
            AgentMessage::system(
                session.id,
                "把下面的对话历史压缩成不超过 400 字的中文摘要。保留用户目标、已确认的决定、\
                 仍在进行的工作和关键 ID/路径；不要编造没出现过的信息。只输出摘要正文。",
            ),
            AgentMessage::user(session.id, transcript)?,
        ];
        let ticket = self
            .costs
            .authorize_text(
                route,
                format!("Agent 对话「{}」历史摘要", session.title),
                text_estimate_chars(&messages),
                SUMMARY_OUTPUT_TOKENS,
                format!("agent:{}:summary", session.id),
                session.project_id,
            )
            .await?;
        let reply = self
            .model
            .chat(route, &messages, &[], SUMMARY_OUTPUT_TOKENS)
            .await
            .map_err(gateway_error)?;
        self.costs.settle(&ticket, reply.usage)?;
        Ok(reply
            .content
            .map(|text| text.trim().chars().take(2000).collect::<String>())
            .filter(|text| !text.is_empty()))
    }

    fn publish(&self, session: &AgentSession) {
        self.events
            .publish(EventTopic::Agent, session.project_id.map(|p| p.to_string()));
    }
}

/// 计算需要丢弃多少条历史：对齐到完整“用户轮次”，保证 assistant.tool_calls
/// 与 tool 结果不被拆开。返回保留起点；`None` 表示不需要裁剪。
fn trim_plan(history: &[AgentMessage]) -> Option<usize> {
    let chars = |message: &AgentMessage| message.content.chars().count();
    let mut keep_from = 0;
    // 窗口可能从半截轮次开始（比如被 200 条上限截断），先对齐到第一个 user，
    // 避免把孤立的 tool 结果送给模型。
    if let Some(first_user) = history
        .iter()
        .position(|message| message.role == sdw_domain::agent::AgentRole::User)
    {
        if first_user > 0 {
            keep_from = first_user;
        }
    }

    let mut total: usize = history.iter().map(chars).sum();
    while total > CONTEXT_CHAR_BUDGET {
        let next_user = history
            .iter()
            .enumerate()
            .skip(keep_from + 1)
            .find(|(_, message)| message.role == sdw_domain::agent::AgentRole::User)
            .map(|(index, _)| index);
        let Some(next_user) = next_user else {
            break;
        };
        total -= history[keep_from..next_user]
            .iter()
            .map(chars)
            .sum::<usize>();
        keep_from = next_user;
    }
    (keep_from > 0).then_some(keep_from)
}

/// 按完整轮次丢弃最早的历史，返回被丢弃的消息数（仅供单测）。
#[cfg(test)]
fn fit_history(history: &mut Vec<AgentMessage>) -> usize {
    match trim_plan(history) {
        Some(keep_from) => {
            history.drain(0..keep_from);
            keep_from
        }
        None => 0,
    }
}

fn transcript_for_summary(messages: &[AgentMessage]) -> String {
    let mut out = String::new();
    for message in messages {
        let role = match message.role {
            sdw_domain::agent::AgentRole::User => "用户",
            sdw_domain::agent::AgentRole::Assistant => "助手",
            sdw_domain::agent::AgentRole::Tool => "工具结果",
            sdw_domain::agent::AgentRole::System => "系统",
        };
        let content: String = message.content.chars().take(1000).collect();
        if !content.trim().is_empty() {
            out.push_str(&format!("[{role}] {content}\n"));
        }
        for call in &message.tool_calls {
            out.push_str(&format!("[工具调用] {} {}\n", call.name, call.arguments));
        }
        if out.chars().count() >= SUMMARY_MAX_CHARS {
            break;
        }
    }
    out.chars().take(SUMMARY_MAX_CHARS).collect()
}

fn subagent_spec() -> Result<ToolSpec, AppError> {
    ToolSpec::new(
        SUBAGENT_TOOL,
        "把一个相对独立的子任务交给新的子 Agent 会话执行。子 Agent 共用当前工程和工具；\
         适合拆分调研/整理/多步生成。不要在子任务里再无限拆分子任务。",
        serde_json::json!({
            "type": "object",
            "properties": {
                "prompt": {
                    "type": "string",
                    "description": "交给子 Agent 的完整任务描述（它看不到当前对话）"
                },
                "title": {
                    "type": "string",
                    "description": "可选的子会话标题"
                }
            },
            "required": ["prompt"]
        }),
    )
    .map_err(AppError::Domain)
}

fn system_prompt(identity: &str, project_id: Option<ProjectId>) -> String {
    let profile = agent_identity(identity).unwrap_or_else(default_agent_identity);
    let mut prompt = format!("{}\n\n{SHARED_RULES}", profile.prompt);
    match project_id {
        Some(project_id) => {
            prompt.push_str(&format!(
                "\n\n当前工程 ID: {project_id}。操作该工程时直接使用这个 ID。"
            ));
        }
        None => {
            prompt.push_str(
                "\n\n当前是全局会话，没有绑定工程。操作工程前先调用 project_list 获取真实 ID。",
            );
        }
    }
    prompt
}

fn gateway_error(error: GatewayError) -> AppError {
    match error {
        GatewayError::Unavailable(message) | GatewayError::Failed(message) => {
            AppError::unavailable(format!("模型调用失败: {message}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use async_trait::async_trait;
    use serde_json::{json, Value};

    use sdw_domain::agent::ToolCall;
    use sdw_domain::cost::CostDecision;
    use sdw_domain::project::Project;

    use super::*;
    use crate::cost::BudgetPolicy;
    use crate::ports::{
        AgentReply, CostAsk, CostLedger, CostUsage, ModelRoute, RepoError, RepoResult,
        ToolApprovalGate, ToolApprovalPolicy, ToolAsk,
    };

    fn reply(content: Option<&str>, tool_calls: Vec<ToolCall>) -> AgentReply {
        AgentReply {
            content: content.map(str::to_string),
            tool_calls,
            ..AgentReply::default()
        }
    }

    #[derive(Default)]
    struct Sessions {
        rows: Mutex<BTreeMap<String, AgentSession>>,
        messages: Mutex<Vec<AgentMessage>>,
    }

    impl AgentRepo for Sessions {
        fn insert_session(&self, session: &AgentSession) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(session.id.to_string(), session.clone());
            Ok(())
        }

        fn update_session(&self, session: &AgentSession) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(session.id.to_string(), session.clone());
            Ok(())
        }

        fn get_session(&self, id: &AgentSessionId) -> RepoResult<Option<AgentSession>> {
            Ok(self.rows.lock().unwrap().get(&id.to_string()).cloned())
        }

        fn list_sessions(
            &self,
            project_id: Option<&ProjectId>,
            limit: usize,
            _after: Option<&str>,
        ) -> RepoResult<Vec<AgentSession>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .values()
                .filter(|s| project_id.map(|p| s.project_id == Some(*p)).unwrap_or(true))
                .take(limit)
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
            let rows = self.messages.lock().unwrap();
            let mut filtered: Vec<_> = rows
                .iter()
                .filter(|m| m.session_id == *session_id)
                .cloned()
                .collect();
            if filtered.len() > limit {
                filtered = filtered.split_off(filtered.len() - limit);
            }
            Ok(filtered)
        }
    }

    #[derive(Default)]
    struct Projects {
        rows: Mutex<BTreeMap<String, Project>>,
    }

    impl ProjectRepo for Projects {
        fn insert(&self, project: &Project) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(project.id.to_string(), project.clone());
            Ok(())
        }
        fn list(&self, _limit: usize, _after: Option<&str>) -> RepoResult<Vec<Project>> {
            Ok(self.rows.lock().unwrap().values().cloned().collect())
        }
        fn get(&self, id: &ProjectId) -> RepoResult<Option<Project>> {
            Ok(self.rows.lock().unwrap().get(&id.to_string()).cloned())
        }
        fn update(&self, project: &Project) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(project.id.to_string(), project.clone());
            Ok(())
        }
        fn delete(&self, id: &ProjectId) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .remove(&id.to_string())
                .map(|_| ())
                .ok_or_else(|| RepoError::NotFound(id.to_string()))
        }
    }

    struct Routes {
        route: Result<Option<ModelRoute>, String>,
    }

    impl AgentRouteResolver for Routes {
        fn resolve_text(
            &self,
            _project_id: Option<ProjectId>,
        ) -> Result<Option<ModelRoute>, String> {
            self.route.clone()
        }
    }

    struct ScriptedModel {
        replies: Mutex<Vec<AgentReply>>,
        seen: Mutex<Vec<Vec<AgentMessage>>>,
        fail_summary: std::sync::atomic::AtomicBool,
    }

    impl ScriptedModel {
        fn new(replies: Vec<AgentReply>) -> Self {
            Self {
                replies: Mutex::new(replies),
                seen: Mutex::new(Vec::new()),
                fail_summary: std::sync::atomic::AtomicBool::new(false),
            }
        }
    }

    #[async_trait]
    impl AgentModel for ScriptedModel {
        async fn chat(
            &self,
            _route: &ModelRoute,
            messages: &[AgentMessage],
            _tools: &[ToolSpec],
            _max_output_tokens: u64,
        ) -> Result<AgentReply, GatewayError> {
            self.seen.lock().unwrap().push(messages.to_vec());
            if self.fail_summary.load(std::sync::atomic::Ordering::Relaxed)
                && messages
                    .first()
                    .is_some_and(|message| message.content.contains("压缩"))
            {
                return Err(GatewayError::Failed("摘要模型不可用".into()));
            }
            let mut replies = self.replies.lock().unwrap();
            if replies.is_empty() {
                return Err(GatewayError::Failed("没有更多脚本回复".into()));
            }
            Ok(replies.remove(0))
        }
    }

    struct Tools {
        calls: Mutex<Vec<(String, Value)>>,
        result: Result<Value, String>,
    }

    impl Tools {
        fn ok(result: Value) -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                result: Ok(result),
            }
        }
    }

    impl ToolExecutor for Tools {
        fn specs(&self) -> Vec<ToolSpec> {
            vec![ToolSpec::new("project_list", "列出工程", json!({"type": "object"})).unwrap()]
        }

        fn execute(&self, name: &str, arguments: &Value) -> Result<Value, String> {
            self.calls
                .lock()
                .unwrap()
                .push((name.to_string(), arguments.clone()));
            self.result.clone()
        }
    }

    #[derive(Default)]
    struct Events {
        count: Mutex<usize>,
    }

    impl crate::ports::EventSink for Events {
        fn publish(&self, _topic: EventTopic, _project_id: Option<String>) {
            *self.count.lock().unwrap() += 1;
        }
    }

    struct FixedEstimator {
        total: f64,
        threshold: f64,
    }

    impl crate::ports::CostEstimator for FixedEstimator {
        fn estimate_text(
            &self,
            route: &ModelRoute,
            _prompt_chars: usize,
            _max_output_tokens: u64,
        ) -> sdw_domain::cost::CostEstimate {
            use sdw_domain::cost::{CostConfidence, CostEstimate, CostItem};
            CostEstimate::from_items(
                "CNY",
                CostConfidence::Official,
                "test",
                None,
                vec![CostItem::new(
                    route.model.clone(),
                    1.0,
                    "次",
                    self.total,
                    self.total,
                )],
            )
        }

        fn estimate_media(
            &self,
            _route: &ModelRoute,
            _input: crate::ports::MediaCostInput,
        ) -> sdw_domain::cost::CostEstimate {
            sdw_domain::cost::CostEstimate::free("media")
        }

        fn threshold_cny(&self) -> f64 {
            self.threshold
        }
    }

    struct TestLedger {
        usages: Mutex<Vec<CostUsage>>,
    }

    impl Default for TestLedger {
        fn default() -> Self {
            Self {
                usages: Mutex::new(Vec::new()),
            }
        }
    }

    impl CostLedger for TestLedger {
        fn record(&self, usage: &CostUsage) -> RepoResult<()> {
            self.usages.lock().unwrap().push(usage.clone());
            Ok(())
        }

        fn month_total(&self, _currency: &str) -> RepoResult<f64> {
            Ok(self.usages.lock().unwrap().iter().map(|u| u.total).sum())
        }
    }

    fn empty_ledger() -> Arc<dyn CostLedger> {
        Arc::new(TestLedger::default())
    }

    struct Gate {
        decision: Mutex<CostDecision>,
        asks: Mutex<Vec<CostAsk>>,
    }

    #[async_trait]
    impl crate::ports::CostGate for Gate {
        async fn ask(
            &self,
            summary: String,
            estimate: sdw_domain::cost::CostEstimate,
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

    struct Fixture {
        svc: AgentService,
        sessions: Arc<Sessions>,
        model: Arc<ScriptedModel>,
        tools: Arc<Tools>,
        gate: Arc<Gate>,
        events: Arc<Events>,
    }

    fn route() -> ModelRoute {
        ModelRoute {
            provider: "openai_compatible".into(),
            base_url: "http://127.0.0.1:8080/v1".into(),
            model: "local".into(),
            api_key_env: None,
            timeout_secs: 30,
            options: json!({}),
        }
    }

    fn fixture(
        project_id: Option<ProjectId>,
        replies: Vec<AgentReply>,
        tools: Tools,
        resolved: Result<Option<ModelRoute>, String>,
    ) -> Fixture {
        fixture_with_cost(
            project_id,
            replies,
            tools,
            resolved,
            0.0,
            CostDecision::Approve,
        )
    }

    fn fixture_with_cost(
        project_id: Option<ProjectId>,
        replies: Vec<AgentReply>,
        tools: Tools,
        resolved: Result<Option<ModelRoute>, String>,
        total: f64,
        decision: CostDecision,
    ) -> Fixture {
        let sessions = Arc::new(Sessions::default());
        let projects = Arc::new(Projects::default());
        let model = Arc::new(ScriptedModel::new(replies));
        let tools = Arc::new(tools);
        let gate = Arc::new(Gate {
            decision: Mutex::new(decision),
            asks: Mutex::new(Vec::new()),
        });
        let events = Arc::new(Events::default());
        let costs = Arc::new(CostService::new(
            Arc::new(FixedEstimator {
                total,
                threshold: 1.0,
            }),
            gate.clone(),
            empty_ledger(),
            BudgetPolicy::default(),
        ));
        let svc = AgentService::new(
            sessions.clone(),
            projects.clone(),
            Arc::new(Routes { route: resolved }),
            model.clone(),
            tools.clone(),
            costs,
            events.clone(),
        );
        let session = svc
            .create_session(NewAgentSession {
                project_id,
                title: None,
                identity: None,
            })
            .unwrap();
        assert!(sessions.get_session(&session.id).unwrap().is_some());
        Fixture {
            svc,
            sessions,
            model,
            tools,
            gate,
            events,
        }
    }

    #[tokio::test]
    async fn tool_call_roundtrip_persists_messages_and_feedback() {
        let call = ToolCall::new("call-1", "project_list", json!({"limit": 10})).unwrap();
        let f = fixture(
            None,
            vec![
                reply(None, vec![call]),
                reply(Some("你有一个工程。"), vec![]),
            ],
            Tools::ok(json!({"projects": [{"name": "demo"}]})),
            Ok(Some(route())),
        );
        let session = f.svc.list_sessions(None, 10, None).unwrap().items[0].id;
        let outcome = f.svc.chat(session, "看看我的工程").await.unwrap();

        assert_eq!(outcome.messages.len(), 4);
        assert_eq!(
            outcome
                .messages
                .iter()
                .map(|m| m.role.as_str())
                .collect::<Vec<_>>(),
            vec!["user", "assistant", "tool", "assistant"]
        );
        assert_eq!(outcome.messages[1].tool_calls[0].name, "project_list");
        assert!(outcome.messages[2].content.contains("demo"));
        assert_eq!(outcome.messages[3].content, "你有一个工程。");
        assert_eq!(outcome.session.title, "看看我的工程");

        let seen = f.model.seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0][0].role.as_str(), "system");
        assert!(seen[0][0].content.contains("全局会话"));
        assert_eq!(
            f.tools.calls.lock().unwrap()[0],
            ("project_list".into(), json!({"limit": 10}))
        );
        assert_eq!(*f.events.count.lock().unwrap(), 2);

        // 历史消息只追加，不改写。
        let stored = f.sessions.messages.lock().unwrap();
        assert_eq!(stored.len(), 4);
    }

    #[tokio::test]
    async fn tool_error_is_fed_back_instead_of_aborting() {
        let call = ToolCall::new("call-1", "project_list", json!({})).unwrap();
        let f = fixture(
            None,
            vec![reply(None, vec![call]), reply(Some("工具失败了。"), vec![])],
            Tools {
                calls: Mutex::new(Vec::new()),
                result: Err("数据库忙".into()),
            },
            Ok(Some(route())),
        );
        let session = f.svc.list_sessions(None, 10, None).unwrap().items[0].id;
        let outcome = f.svc.chat(session, "x").await.unwrap();
        assert!(outcome.messages[2].content.contains("数据库忙"));
        assert_eq!(outcome.messages[3].content, "工具失败了。");
    }

    #[tokio::test]
    async fn blank_message_and_missing_model_are_rejected() {
        let f = fixture(None, vec![], Tools::ok(json!({})), Ok(Some(route())));
        let session = f.svc.list_sessions(None, 10, None).unwrap().items[0].id;
        assert!(matches!(
            f.svc.chat(session, "  ").await.unwrap_err(),
            AppError::Domain(_)
        ));

        let f = fixture(None, vec![], Tools::ok(json!({})), Ok(None));
        let session = f.svc.list_sessions(None, 10, None).unwrap().items[0].id;
        assert!(matches!(
            f.svc.chat(session, "hi").await.unwrap_err(),
            AppError::Unavailable(_)
        ));
    }

    #[test]
    fn history_fit_drops_orphan_prefix() {
        let session = AgentSessionId::new();
        let call = ToolCall::new("c0", "project_list", json!({})).unwrap();
        let mut history = vec![
            AgentMessage::assistant(session, "", vec![call]).unwrap(),
            AgentMessage::tool(session, "c0", "result").unwrap(),
            AgentMessage::user(session, "next").unwrap(),
            AgentMessage::assistant(session, "ok", vec![]).unwrap(),
        ];
        assert_eq!(fit_history(&mut history), 2);
        assert_eq!(history[0].role, sdw_domain::agent::AgentRole::User);
        assert_eq!(history.len(), 2);
    }

    #[test]
    fn history_fit_drops_whole_turns_and_keeps_tool_pairs() {
        let session = AgentSessionId::new();
        let mut history = Vec::new();
        for i in 0..10 {
            history
                .push(AgentMessage::user(session, format!("u{i} {}", "x".repeat(4000))).unwrap());
            let call = ToolCall::new(format!("c{i}"), "project_list", json!({})).unwrap();
            history.push(AgentMessage::assistant(session, "", vec![call]).unwrap());
            history.push(AgentMessage::tool(session, format!("c{i}"), "y".repeat(4000)).unwrap());
            history.push(AgentMessage::assistant(session, "ok", vec![]).unwrap());
        }
        let omitted = fit_history(&mut history);
        assert!(omitted > 0);
        assert_eq!(history[0].role, sdw_domain::agent::AgentRole::User);
        let remaining: usize = history.iter().map(|m| m.content.chars().count()).sum();
        assert!(remaining <= CONTEXT_CHAR_BUDGET);

        let tool_ids: std::collections::HashSet<_> = history
            .iter()
            .filter(|m| m.role == sdw_domain::agent::AgentRole::Tool)
            .filter_map(|m| m.tool_call_id.clone())
            .collect();
        for message in &history {
            for call in &message.tool_calls {
                assert!(
                    tool_ids.contains(&call.id),
                    "工具调用 {} 没有对应的结果",
                    call.id
                );
            }
        }
    }

    #[tokio::test]
    async fn long_history_is_compacted_by_model_summary() {
        let f = fixture(
            None,
            vec![
                reply(Some("历史摘要内容"), vec![]),
                reply(Some("最终回答"), vec![]),
            ],
            Tools::ok(json!({})),
            Ok(Some(route())),
        );
        let session = f.svc.list_sessions(None, 10, None).unwrap().items[0].id;
        {
            let mut store = f.sessions.messages.lock().unwrap();
            for i in 0..8 {
                store.push(
                    AgentMessage::user(session, format!("u{i} {}", "x".repeat(4000))).unwrap(),
                );
                store.push(
                    AgentMessage::assistant(session, format!("a{i} {}", "y".repeat(4000)), vec![])
                        .unwrap(),
                );
            }
        }

        let outcome = f.svc.chat(session, "继续").await.unwrap();
        assert_eq!(outcome.messages.last().unwrap().content, "最终回答");

        let seen = f.model.seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        // 第一次是摘要调用，第二次主对话里带摘要。
        assert!(
            seen[0][0].content.contains("压缩"),
            "{}",
            seen[0][0].content
        );
        assert!(seen[1]
            .iter()
            .any(|message| message.content.contains("历史摘要内容")));
        // 摘要本身也已经落库为普通消息之外的内容，不污染历史。
        assert_eq!(f.sessions.messages.lock().unwrap().len(), 16 + 2);
    }

    struct ApprovalGate {
        decision: Mutex<sdw_domain::agent::ToolDecision>,
        asks: Mutex<Vec<ToolAsk>>,
    }

    #[async_trait]
    impl ToolApprovalGate for ApprovalGate {
        async fn ask(&self, ask: ToolAsk) -> sdw_domain::agent::ToolDecision {
            self.asks.lock().unwrap().push(ask);
            *self.decision.lock().unwrap()
        }
        async fn pending(&self) -> Option<ToolAsk> {
            self.asks.lock().unwrap().last().cloned()
        }
        async fn answer(&self, _id: &str, decision: sdw_domain::agent::ToolDecision) -> bool {
            *self.decision.lock().unwrap() = decision;
            true
        }
    }

    struct ApprovalPolicy {
        tools: Vec<String>,
    }

    impl ToolApprovalPolicy for ApprovalPolicy {
        fn requires_approval(&self, tool: &str, _project_id: Option<ProjectId>) -> bool {
            self.tools.iter().any(|name| name == tool)
        }
    }

    fn approval_gate(decision: sdw_domain::agent::ToolDecision) -> Arc<ApprovalGate> {
        Arc::new(ApprovalGate {
            decision: Mutex::new(decision),
            asks: Mutex::new(Vec::new()),
        })
    }

    #[tokio::test]
    async fn approved_tool_calls_execute_and_rejected_ones_do_not() {
        for (decision, expected_calls) in [
            (sdw_domain::agent::ToolDecision::Approve, 1),
            (sdw_domain::agent::ToolDecision::Reject, 0),
        ] {
            let call = ToolCall::new("call-1", "project_list", json!({"limit": 5})).unwrap();
            let mut f = fixture(
                None,
                vec![reply(None, vec![call]), reply(Some("完成"), vec![])],
                Tools::ok(json!({"projects": []})),
                Ok(Some(route())),
            );
            let gate = approval_gate(decision);
            let policy = Arc::new(ApprovalPolicy {
                tools: vec!["project_list".into()],
            });
            f.svc = f.svc.with_tool_approval(gate.clone(), policy);
            let session = f.svc.list_sessions(None, 10, None).unwrap().items[0].id;
            let outcome = f.svc.chat(session, "列工程").await.unwrap();

            assert_eq!(gate.asks.lock().unwrap().len(), 1);
            assert_eq!(gate.asks.lock().unwrap()[0].tool, "project_list");
            assert_eq!(f.tools.calls.lock().unwrap().len(), expected_calls);
            let tool_message = outcome
                .messages
                .iter()
                .find(|message| message.role == sdw_domain::agent::AgentRole::Tool)
                .unwrap();
            if expected_calls == 0 {
                assert!(tool_message.content.contains("拒绝"));
            }
            assert_eq!(outcome.messages.last().unwrap().content, "完成");
        }
    }

    #[tokio::test]
    async fn subtask_runs_in_child_session_and_returns_result() {
        let call = ToolCall::new(
            "call-sub",
            SUBAGENT_TOOL,
            json!({"prompt": "列一下工程并总结", "title": "调研"}),
        )
        .unwrap();
        let f = fixture(
            None,
            vec![
                reply(None, vec![call]),
                reply(Some("子结果：两个工程"), vec![]),
                reply(Some("汇总完成"), vec![]),
            ],
            Tools::ok(json!({})),
            Ok(Some(route())),
        );
        let session = f.svc.list_sessions(None, 10, None).unwrap().items[0].id;
        let outcome = f.svc.chat(session, "帮我整理").await.unwrap();
        assert_eq!(outcome.messages.last().unwrap().content, "汇总完成");
        let tool_message = outcome
            .messages
            .iter()
            .find(|message| message.role == sdw_domain::agent::AgentRole::Tool)
            .unwrap();
        assert!(
            tool_message.content.contains("子结果：两个工程"),
            "{}",
            tool_message.content
        );
        assert!(tool_message.content.contains("session_id"));
        // 子会话单独存在，标题来自工具参数。
        let sessions = f.svc.list_sessions(None, 10, None).unwrap();
        assert_eq!(sessions.items.len(), 2);
        assert!(sessions.items.iter().any(|item| item.title == "调研"));
        // 子 Agent 不经过 ToolRegistry；它是 AgentService 内部编排的。
        assert!(f.tools.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn subtask_depth_limit_is_reported_to_model() {
        let outer =
            ToolCall::new("call-outer", SUBAGENT_TOOL, json!({"prompt": "第一层"})).unwrap();
        let inner =
            ToolCall::new("call-inner", SUBAGENT_TOOL, json!({"prompt": "第二层"})).unwrap();
        let f = fixture(
            None,
            vec![
                reply(None, vec![outer]),
                reply(None, vec![inner]),
                reply(Some("子层收尾"), vec![]),
                reply(Some("上层收尾"), vec![]),
            ],
            Tools::ok(json!({})),
            Ok(Some(route())),
        );
        let session = f.svc.list_sessions(None, 10, None).unwrap().items[0].id;
        let outcome = f.svc.chat(session, "开始").await.unwrap();
        assert_eq!(outcome.messages.last().unwrap().content, "上层收尾");
        // 只创建了一个子会话，没有第二层；错误回灌在子会话里。
        let sessions = f.svc.list_sessions(None, 10, None).unwrap();
        assert_eq!(sessions.items.len(), 2);
        let child = sessions
            .items
            .iter()
            .find(|item| item.id != session)
            .unwrap();
        let text = f
            .svc
            .messages(child.id, 100)
            .unwrap()
            .iter()
            .map(|message| message.content.clone())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("最多嵌套 2 层"), "{text}");
    }

    #[tokio::test]
    async fn summary_failure_falls_back_to_omitted_note() {
        let f = fixture(
            None,
            vec![
                // 摘要调用失败（没有更多脚本回复），主对话仍然继续。
                reply(Some("最终回答"), vec![]),
            ],
            Tools::ok(json!({})),
            Ok(Some(route())),
        );
        let session = f.svc.list_sessions(None, 10, None).unwrap().items[0].id;
        f.model
            .fail_summary
            .store(true, std::sync::atomic::Ordering::Relaxed);
        {
            let mut store = f.sessions.messages.lock().unwrap();
            for i in 0..8 {
                store.push(
                    AgentMessage::user(session, format!("u{i} {}", "x".repeat(4000))).unwrap(),
                );
                store.push(
                    AgentMessage::assistant(session, format!("a{i} {}", "y".repeat(4000)), vec![])
                        .unwrap(),
                );
            }
        }
        let outcome = f.svc.chat(session, "继续").await.unwrap();
        assert_eq!(outcome.messages.last().unwrap().content, "最终回答");
        let seen = f.model.seen.lock().unwrap();
        let main = seen.last().unwrap();
        assert!(main
            .iter()
            .any(|message| message.content.contains("因上下文长度限制已省略")));
    }

    #[tokio::test]
    async fn tool_round_limit_stops_runaway_models() {
        let call = ToolCall::new("call", "project_list", json!({})).unwrap();
        let replies = (0..MAX_TOOL_ROUNDS + 1)
            .map(|_| reply(None, vec![call.clone()]))
            .collect();
        let f = fixture(None, replies, Tools::ok(json!({})), Ok(Some(route())));
        let session = f.svc.list_sessions(None, 10, None).unwrap().items[0].id;
        let outcome = f.svc.chat(session, "loop").await.unwrap();
        let last = outcome.messages.last().unwrap();
        assert_eq!(last.role.as_str(), "assistant");
        assert!(last.content.contains("超过"));
        assert_eq!(f.tools.calls.lock().unwrap().len(), MAX_TOOL_ROUNDS);
    }

    fn approve_cost() -> Arc<CostService> {
        Arc::new(CostService::new(
            Arc::new(FixedEstimator {
                total: 0.0,
                threshold: 1.0,
            }),
            Arc::new(Gate {
                decision: Mutex::new(CostDecision::Approve),
                asks: Mutex::new(Vec::new()),
            }),
            empty_ledger(),
            BudgetPolicy::default(),
        ))
    }

    #[tokio::test]
    async fn cloud_route_goes_through_cost_gate() {
        let mut cloud = route();
        cloud.base_url = "https://api.example.com/v1".into();

        let f = fixture_with_cost(
            None,
            vec![reply(Some("云端完成"), vec![])],
            Tools::ok(json!({})),
            Ok(Some(cloud.clone())),
            2.0,
            CostDecision::Approve,
        );
        let session = f.svc.list_sessions(None, 10, None).unwrap().items[0].id;
        let outcome = f.svc.chat(session, "云端问题").await.unwrap();
        assert_eq!(outcome.messages.last().unwrap().content, "云端完成");
        let asks = f.gate.asks.lock().unwrap();
        assert_eq!(asks.len(), 1);
        assert_eq!(asks[0].estimate.total, 2.0);
        assert!(asks[0].summary.contains("第 1 轮"));
        assert!(!asks[0].local_available);

        let f = fixture_with_cost(
            None,
            vec![reply(Some("不应该执行"), vec![])],
            Tools::ok(json!({})),
            Ok(Some(cloud.clone())),
            2.0,
            CostDecision::Cancel,
        );
        let session = f.svc.list_sessions(None, 10, None).unwrap().items[0].id;
        let err = f.svc.chat(session, "取消").await.unwrap_err();
        assert!(matches!(err, AppError::Unavailable(_)));
        assert!(f.model.seen.lock().unwrap().is_empty());

        // 低于阈值不再弹窗。
        let f = fixture_with_cost(
            None,
            vec![reply(Some("小额完成"), vec![])],
            Tools::ok(json!({})),
            Ok(Some(cloud)),
            0.5,
            CostDecision::Cancel,
        );
        let session = f.svc.list_sessions(None, 10, None).unwrap().items[0].id;
        f.svc.chat(session, "小额").await.unwrap();
        assert!(f.gate.asks.lock().unwrap().is_empty());
    }

    #[test]
    fn project_scoped_session_requires_existing_project() {
        let sessions = Arc::new(Sessions::default());
        let projects = Arc::new(Projects::default());
        let svc = AgentService::new(
            sessions,
            projects,
            Arc::new(Routes { route: Ok(None) }),
            Arc::new(ScriptedModel::new(vec![])),
            Arc::new(Tools::ok(json!({}))),
            approve_cost(),
            Arc::new(Events::default()),
        );
        let err = svc
            .create_session(NewAgentSession {
                project_id: Some(ProjectId::new()),
                title: None,
                identity: None,
            })
            .unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));
    }
}
