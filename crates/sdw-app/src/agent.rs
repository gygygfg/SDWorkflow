//! Agent 对话编排：会话持久化、工具调用循环、事件通知。
//!
//! 安全边界与作业执行器一致：只允许 loopback 模型地址；云端调用必须先接入
//! 花费确认网关。工具面由 `ToolExecutor` 注入，本层不关心具体工具实现。

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Instant;

use async_trait::async_trait;
use serde_json::json;
use tokio::sync::watch;

use sdw_domain::agent::{
    default_agent_identity, derived_title, AgentMessage, AgentSession, ToolSpec,
    DEFAULT_SESSION_TITLE,
};
use sdw_domain::events::EventTopic;
use sdw_domain::ids::{AgentSessionId, ProjectId};
use sdw_domain::job::{Job, JobKind, JobState};
use sdw_domain::project::ProjectCreative;

use crate::cost::{text_estimate_chars, CostService};
use crate::error::AppError;
use crate::job::AGENT_SESSION_ID_KEY;
use crate::page::{clamp_limit, finish, Page};
use crate::ports::{
    AgentModel, AgentRepo, AgentRouteResolver, GatewayError, ProjectRepo, SharedEventSink,
    StyleChoiceProvider, ToolApprovalGate, ToolApprovalPolicy, ToolAsk, ToolExecutor, UserAsk,
    UserAskAnswer, UserAskGate, UserAskOption,
};
use crate::prompt::{select_prompt_skill, PromptTarget};
use crate::worker::JobTerminalHook;

/// 回灌给模型的历史消息上限。超过后只保留最近的消息，避免上下文无限增长。
const HISTORY_LIMIT: usize = 200;
/// 估价时按输出上限保守估算；实际请求会带同一个 `max_tokens`。
pub const MAX_OUTPUT_TOKENS: u64 = 1000;
pub const MAX_SUBAGENT_DEPTH: usize = 2;
pub const SUBAGENT_TOOL: &str = "agent_subtask";
pub const ASK_USER_TOOL: &str = "ask_user";
/// 送给模型的历史字符预算。超过后从最早的完整“用户轮次”开始丢弃。
pub const CONTEXT_CHAR_BUDGET: usize = 24_000;
const MAX_ASK_USER_OPTIONS: usize = 60;
const MAX_ASK_USER_TEXT_CHARS: usize = 800;
const AGENT_CANCELLED_MESSAGE: &str = "Agent 已暂停";

/// 历史压缩：只压缩超过预算、即将被丢弃的旧轮次，最多读 12k 字符。
const SUMMARY_MAX_CHARS: usize = 12_000;
const SUMMARY_OUTPUT_TOKENS: u64 = 600;
const SUMMARY_MIN_CHARS: usize = 500;

const SHARED_RULES: &str = "\
规则：\n\
1. 你只处理当前工作空间内的分支、素材、作业、时间轴、工作流、配置和角色/风格资源；工具会自动绑定当前工作空间，不要索要、猜测或输出内部 ID，也不要编造结果。\n\
2. 数据读取和配置操作统一用 workspace：action=query 按表名、列和过滤条件读取，action=config_resolve 读取生效配置，action=production_playbook 查询内置生产配方（不传 name 返回目录，传 name 返回完整方法、来源和验收门禁），action=model_config_set 修改模型路由；不要直接访问主数据库。复杂短剧、商业 UGC、动态漫、分镜时长审计或视频逆向复刻前，必须先查询对应生产配方，再结合当前工程和可用模型执行。\n\
3. workspace action=shell 和 python_run 都会先拿到本次数据库副本，环境变量 SDW_DATABASE 指向该副本。你可以用 SQLite 读取或修改副本；命令成功后系统会检查表、字段和作用域，并原子合并。校验不通过时会返回明确原因并整批回滚。\n\
4. 作业统一用 job：action=compile 编译提示词，action=create 创建并排队，action=update 修改已有作业并自动重新请求。创建/更新图片或视频时使用统一参数（width/height/duration_s/fps/count/seed/negative/aspect_ratio/首尾帧素材/asset_id 等）；多参考图用 reference_assets（带 role：character_turnaround / character_reference / scene / prop / style / base）或 reference_asset_ids，不能与首尾帧混用。分镜字段用 shot_id/episode/scene_id/shot_size/camera_move/emotion/transition/shot_context。台词后配音用 post_tts=true（H3 避免伪语音）。可选指定 provider/model，不指定时系统自动路由，并统一转换成各供应商自己的参数。排队状态不代表已生成完成；系统会在作业成功或失败后把结果消息自动发回本会话，不要反复轮询 job 表。\n\
5. 工具返回错误时，如实说明并给出下一步建议，不要把失败说成成功。\n\
6. 你不能替用户确认审阅或花费；这些只能由用户在界面操作。\n\
7. 图片/视频作业默认引用当前工程视觉设定、风格卡和角色卡，并默认由文本模型先判断用户意图与侧重点，再按用户最看重的方面把素材描述和提示词尽量详细地优化成具体、可直接生成的高质量提示词（逐点保留主体/数量/服装/颜色/动作/场景/构图/风格/文字/限制等要点，类似豆包提示词优化）；显式 ai_refine=false 才关闭并回到确定性四段拼装。创建图片/视频作业前你也必须先判断用户意图：若关键创作意图/侧重点不明确（例如要改什么、保留什么、画风/用途/人物设定缺失且无法从工程设定推断），先用 ask_user 给出 2–5 个具体选项向用户确认，再把用户选择与侧重点写进提示词；意图明确时不要多问。图生图/图片改写（带 asset_id）默认不注入工程设定/风格卡/角色卡，编辑要求放最前面，只改用户点名的内容、未点名部分保持与底图一致；配置了 models/vision 时系统会先让视觉模型查看底图/参考图并生成详细的可见内容简报再优化提示词，失败自动退回纯文本优化；Agent 自身看不到底图，不要编造底图内容。提示词里不要漏写用户明说的要点；尚未绑定风格卡且未填写画风时，系统会弹出 ask_user 让用户点选，用户选择后自动继续创建作业。\n\
8. 需要手把手引导用户操作界面时调用 ui_guide 编写引导脚本：selector 可直接写 data-guide-id/data-testid 的值或 CSS 选择器，instruction 是高亮旁边的文字，wait_for 可用 click/input/change/dblclick/hover/manual；不会代用户点击，用户可随时退出。\n\
9. 鼓励把可复用流程沉淀为 Python 脚本和工具，放到 scripts/、workflows/；工作流就是可重复执行的 Python 脚本，可直接读写 SDW_DATABASE 并管理脚本文件。\n\
10. 回答使用中文，简洁、直接，必要时列步骤或表格。";
const WORKSPACE_RULE: &str = "\
11. 文件和脚本只能放在当前工作空间专属目录：python_run 与 shell 的当前目录都是该目录；\
    查看/修改文件用 workspace 的 list/read/write action，只传相对路径，禁止绝对路径、.. 和跨目录访问。\
    shell 只能使用工作区相对路径；不要试图读取或写入工作区外的文件。\
    平台登录脚本在 platforms/<平台>/login.js，可在确认内容后更新；Cookie 登录态仍需真实浏览器完成。";

const DRAMA_GUIDE: &str = "\
短剧制作规范（Agent 作为短剧导演/制片助手时遵守）：\n\
1. 链路顺序：立项/一句话梗概 → 角色圣经 → 分镜表 → 资产图（定妆/三视图/场景/道具）→ 单镜图片/视频 → 审查与定点返修。复杂短剧、商业 UGC、动态漫、分镜时长审计或视频逆向拆解前，先用 workspace action=production_playbook 查配方；配方给出的是生产起点与验收门禁，当前模型能力、用户明确要求和程序估价优先。\n\
2. 角色圣经至少锁定：脸型、发型、肤色、服装、配饰、体态；角色描述词从设定表原封不动带到每次生图和生视频，不要每镜改写外貌。\n\
3. 分镜表用结构化字段/CSV 管理：shot_id,ep,scene_id,shot_size,camera_move,duration_sec,characters,action,dialogue,emotion,transition，不要只写一大段散文。\n\
4. 单镜提示词按【风格】【角色】【镜头】【参数】四段写；一镜只保留一种主要运镜；动作写到具体部位与幅度、速度、承接；每镜重新写明开场站位和构图，禁止写“仍然/如前/同上”。\n\
5. 相邻镜头尾首衔接用不同景别、同一摄影轴线，避免同机位同景别直接硬切造成闪烁；同一场次保持空间关系、道具、光线与服装连续。\n\
6. 做视频先确认是否需要原生对白/口型：短剧常用台词后配音（post_tts=true）只保留画面与环境声，避免 H3 吐伪语音；明确写对白时用引号并归属角色。\n\
7. 多参考图必须说明分工：图1=底图或角色三视图、图2=立绘/脸锁、图3=场景、图4=道具；提示词里的“图N”编号必须与实际 reference_assets 顺序一致。\n\
8. 质检独立逐条判定：角色一致性、场景连贯、台词归属、节奏（镜数×时长）、合规；不通过时按原因定点修（角色参考/负向词/重设 seed/单镜重生成），不要整批盲换种子。只给结论和基准，不编造检查结果。\n\
9. 调用 job 工具创建图片/视频时优先填结构化字段，不要把所有信息堆在一个 prompt 字符串里；compile 可用于先预览四段拼装结果。\n10. 系统会按实际路由模型自动注入项目视觉设定、风格卡、角色卡、参考图分工、模型调用约束和“文字/水印”负面守卫；不要在 prompt 里手工重复这些系统段落，也不要把 provider 参数写成正文。";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewAgentSession {
    pub project_id: Option<ProjectId>,
    pub title: Option<String>,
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

#[derive(Clone)]
struct CancelSignal {
    rx: watch::Receiver<bool>,
}

impl CancelSignal {
    fn is_cancelled(&self) -> bool {
        *self.rx.borrow()
    }
}

struct ActiveRunGuard {
    runs: Arc<StdMutex<HashMap<AgentSessionId, watch::Sender<bool>>>>,
    session_id: AgentSessionId,
}

impl Drop for ActiveRunGuard {
    fn drop(&mut self) {
        let mut runs = self
            .runs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        runs.remove(&self.session_id);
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
    user_asks: Option<Arc<dyn UserAskGate>>,
    style_choices: Option<Arc<dyn StyleChoiceProvider>>,
    runs: Arc<StdMutex<HashMap<AgentSessionId, watch::Sender<bool>>>>,
    events: SharedEventSink,
    error_logger: Option<ErrorLogger>,
}

type ErrorLogger = Arc<dyn Fn(&str, serde_json::Value) + Send + Sync>;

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
            user_asks: None,
            style_choices: None,
            runs: Arc::new(StdMutex::new(HashMap::new())),
            events,
            error_logger: None,
        }
    }

    /// 注入错误日志出口，避免应用层直接依赖守护进程的日志实现。
    pub fn with_error_logger(
        mut self,
        logger: impl Fn(&str, serde_json::Value) + Send + Sync + 'static,
    ) -> Self {
        self.error_logger = Some(Arc::new(logger));
        self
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

    /// 装配 `ask_user` 挂起网关，以及生成前选择风格卡的数据源。
    pub fn with_user_asks(
        mut self,
        gate: Arc<dyn UserAskGate>,
        style_choices: Arc<dyn StyleChoiceProvider>,
    ) -> Self {
        self.user_asks = Some(gate);
        self.style_choices = Some(style_choices);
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

    pub async fn pending_user_asks(&self) -> Vec<UserAsk> {
        let Some(gate) = &self.user_asks else {
            return Vec::new();
        };
        gate.pending().await
    }

    pub async fn answer_user_ask(&self, id: &str, answer: UserAskAnswer) -> Result<bool, AppError> {
        let Some(gate) = &self.user_asks else {
            return Ok(false);
        };
        let Some(ask) = gate.pending().await.into_iter().find(|ask| ask.id == id) else {
            return Ok(false);
        };
        let answer = if answer.cancelled {
            UserAskAnswer {
                selected: Vec::new(),
                cancelled: true,
            }
        } else {
            if answer.selected.is_empty() {
                return Err(AppError::Domain(sdw_domain::DomainError::validation(
                    "至少选择一个选项，或取消本次提问",
                )));
            }
            if !ask.multiple && answer.selected.len() != 1 {
                return Err(AppError::Domain(sdw_domain::DomainError::validation(
                    "这个提问只能选择一个选项",
                )));
            }
            let mut seen = std::collections::HashSet::new();
            for value in &answer.selected {
                if !ask.options.iter().any(|option| option.value == *value) {
                    return Err(AppError::Domain(sdw_domain::DomainError::validation(
                        format!("选项不存在: {value}"),
                    )));
                }
                if !seen.insert(value.as_str()) {
                    return Err(AppError::Domain(sdw_domain::DomainError::validation(
                        "不能重复选择同一个选项",
                    )));
                }
            }
            answer
        };
        Ok(gate.answer(id, answer).await)
    }

    pub fn create_session(&self, input: NewAgentSession) -> Result<AgentSession, AppError> {
        let project_id = input.project_id.ok_or_else(|| {
            AppError::Domain(sdw_domain::DomainError::validation(
                "Agent 会话必须绑定当前工作空间，请先选择",
            ))
        })?;
        self.projects
            .get(&project_id)?
            .ok_or_else(|| AppError::not_found(format!("工作空间 {project_id} 不存在")))?;
        let session = AgentSession::new(
            AgentSessionId::new(),
            Some(project_id),
            input.title.as_deref(),
        )?;
        self.sessions.insert_session(&session)?;
        self.publish(&session);
        Ok(session)
    }

    /// 修改已有会话标题；`None` 表示保持原值。
    pub fn update_session(
        &self,
        id: AgentSessionId,
        title: Option<&str>,
    ) -> Result<AgentSession, AppError> {
        let mut session = self.get_session(id)?;
        if let Some(title) = title {
            session.rename(title)?;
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
        let project_id = project_id.ok_or_else(|| {
            AppError::Domain(sdw_domain::DomainError::validation(
                "Agent 会话列表必须指定当前工作空间",
            ))
        })?;
        self.projects
            .get(&project_id)?
            .ok_or_else(|| AppError::not_found(format!("工作空间 {project_id} 不存在")))?;
        let limit = clamp_limit(limit);
        let items = self
            .sessions
            .list_visible_sessions(Some(&project_id), limit + 1, cursor)?;
        Ok(finish(items, limit, |s| s.id.to_string()))
    }

    pub fn get_session(&self, id: AgentSessionId) -> Result<AgentSession, AppError> {
        self.sessions
            .get_session(&id)?
            .ok_or_else(|| AppError::not_found(format!("会话 {id} 不存在")))
    }

    pub fn delete_session(&self, id: AgentSessionId) -> Result<(), AppError> {
        let session = self.get_session(id)?;
        if !self.sessions.delete_session(&id)? {
            return Err(AppError::not_found(format!("会话 {id} 不存在")));
        }
        self.publish(&session);
        Ok(())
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
        if let Ok(spec) = ask_user_spec() {
            specs.push(spec);
        }
        if let Ok(spec) = subagent_spec() {
            specs.push(spec);
        }
        specs
    }

    fn begin_run(
        &self,
        session_id: AgentSessionId,
    ) -> Result<(CancelSignal, ActiveRunGuard), AppError> {
        let mut runs = self
            .runs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if runs.contains_key(&session_id) {
            return Err(AppError::conflict("该会话的 Agent 正在运行，请先暂停"));
        }
        let (tx, rx) = watch::channel(false);
        runs.insert(session_id, tx);
        Ok((
            CancelSignal { rx },
            ActiveRunGuard {
                runs: self.runs.clone(),
                session_id,
            },
        ))
    }

    /// 请求暂停指定会话当前运行的 Agent。返回 `false` 表示该会话没有正在运行的轮次。
    pub fn cancel_chat(&self, session_id: AgentSessionId) -> bool {
        let runs = self
            .runs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(tx) = runs.get(&session_id) else {
            return false;
        };
        tx.send(true).is_ok()
    }

    /// 执行 Agent 输出里的受控代码块：Python 与工作区 Shell。
    /// SQL 不能直接执行，必须由 Python/Shell 修改项目数据库副本并经系统合并。
    pub fn execute_code_block(
        &self,
        session_id: AgentSessionId,
        language: &str,
        code: &str,
    ) -> Result<serde_json::Value, AppError> {
        let session = self.get_session(session_id)?;
        let project_id = session.project_id.ok_or_else(|| {
            AppError::Domain(sdw_domain::DomainError::validation(
                "当前 Agent 会话没有绑定工作空间，不能执行代码",
            ))
        })?;
        if code.trim().is_empty() {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "代码块内容为空",
            )));
        }
        let language = language.trim().to_ascii_lowercase();
        let (tool, arguments) = match language.as_str() {
            "sql" | "sqlite" => (
                "python_run",
                json!({
                    "code": sql_block_python(code),
                    "timeout_ms": 15000
                }),
            ),
            "shell" | "sh" | "bash" | "powershell" | "ps1" => (
                "workspace",
                json!({
                    "action": "shell",
                    "command": code,
                    "timeout_ms": 30000
                }),
            ),
            "python" | "py" | "python3" => (
                "python_run",
                json!({
                    "code": code,
                    "timeout_ms": 15000
                }),
            ),
            other => {
                return Err(AppError::Domain(sdw_domain::DomainError::validation(
                    format!("不支持直接执行 {other} 代码块；仅支持 shell、python 与数据库副本 SQL"),
                )));
            }
        };
        self.tools
            .execute(&project_id, tool, &arguments)
            .map_err(|error| {
                AppError::Domain(sdw_domain::DomainError::validation(format!(
                    "代码块执行失败：{error}"
                )))
            })
    }

    /// 运行一轮对话：落库用户消息 → 反复调用模型/工具 → 落库最终回答。
    pub async fn chat(
        &self,
        session_id: AgentSessionId,
        content: &str,
    ) -> Result<ChatOutcome, AppError> {
        let (cancel, _guard) = self.begin_run(session_id)?;
        let before_ids: HashSet<String> = self
            .sessions
            .messages(&session_id, HISTORY_LIMIT)?
            .into_iter()
            .map(|message| message.id.to_string())
            .collect();
        let outcome = self.chat_with_depth(session_id, content, 0, cancel).await;
        if outcome.as_ref().is_err_and(is_agent_cancelled) {
            let mut session = self.get_session(session_id)?;
            session.touch();
            self.sessions.update_session(&session)?;
            let messages = self.record_cancelled_turn(&session, &before_ids)?;
            self.publish(&session);
            return Ok(ChatOutcome { session, messages });
        }
        outcome
    }

    fn chat_with_depth<'a>(
        &'a self,
        session_id: AgentSessionId,
        content: &'a str,
        depth: usize,
        cancel: CancelSignal,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<ChatOutcome, AppError>> + Send + 'a>,
    > {
        Box::pin(async move {
            let session = self.get_session(session_id)?;
            if session.project_id.is_none() {
                return Err(AppError::Domain(sdw_domain::DomainError::validation(
                    "该会话未绑定工作空间，请先选择并新建会话",
                )));
            }
            let started = Instant::now();
            self.publish_progress(&session, "started", json!({ "step": 0 }));
            let outcome = self
                .chat_inner(session.clone(), content, depth, cancel)
                .await;
            let elapsed_ms = started.elapsed().as_millis() as u64;
            match &outcome {
                Ok(_) => self.publish_progress(
                    &session,
                    "completed",
                    json!({ "ok": true, "elapsed_ms": elapsed_ms }),
                ),
                Err(error) if is_agent_cancelled(error) => self.publish_progress(
                    &session,
                    "cancelled",
                    json!({
                        "ok": false,
                        "elapsed_ms": elapsed_ms,
                        "error": AGENT_CANCELLED_MESSAGE,
                    }),
                ),
                Err(error) => self.publish_progress(
                    &session,
                    "failed",
                    json!({
                        "ok": false,
                        "elapsed_ms": elapsed_ms,
                        "error": error.to_string().chars().take(1_000).collect::<String>(),
                    }),
                ),
            }
            outcome
        })
    }

    async fn chat_inner(
        &self,
        mut session: AgentSession,
        content: &str,
        depth: usize,
        cancel: CancelSignal,
    ) -> Result<ChatOutcome, AppError> {
        let session_id = session.id;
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

        let mut tools = self.tools.specs();
        tools.push(ask_user_spec()?);
        if depth == 0 {
            tools.push(subagent_spec()?);
        }
        let mut history = self.sessions.messages(&session_id, HISTORY_LIMIT)?;
        let mut turn = vec![user_message];
        let mut omitted = 0usize;
        let mut compacted: Option<String> = None;
        let mut compact_attempted = false;
        let mut step = 0u64;
        let mut round = 0u64;

        loop {
            if cancel.is_cancelled() {
                return Err(agent_cancelled_error());
            }
            let routes = self
                .routes
                .resolve_text_candidates(session.project_id)
                .map_err(AppError::internal)?;
            if routes.is_empty() {
                return Err(AppError::unavailable(
                    "未配置 models/text，请先在配置页启用可用的对话模型",
                ));
            }
            round += 1;
            if let Some(keep_from) = trim_plan(&history) {
                let dropped: Vec<AgentMessage> = history.drain(0..keep_from).collect();
                omitted += dropped.len();
                // 首次溢出时让模型把被丢弃的旧轮次压成摘要；失败就退回“已省略”提示。
                if !compact_attempted {
                    compact_attempted = true;
                    if let Ok(Some(text)) = self
                        .summarize_history(&session, &routes[0], &dropped, &cancel)
                        .await
                    {
                        compacted = Some(text);
                        omitted = 0;
                    }
                }
            }
            let project = match session.project_id {
                Some(project_id) => self.projects.get(&project_id)?,
                None => None,
            };
            let workspace = session
                .project_id
                .and_then(|project_id| self.tools.workspace_context(&project_id));
            let mut conversation = Vec::with_capacity(history.len() + 2);
            if let Some(text) = &compacted {
                conversation.push(AgentMessage::system(
                    session_id,
                    format!("更早对话的压缩摘要（供你理解上下文）：{text}"),
                ));
            }
            if omitted > 0 {
                conversation.push(AgentMessage::system(
                    session_id,
                    format!("更早的 {omitted} 条对话因上下文长度限制已省略。"),
                ));
            }
            conversation.extend(history.iter().cloned());

            let mut reply = None;
            let mut last_model_error = None;
            for route in &routes {
                let mut prompt = Vec::with_capacity(conversation.len() + 1);
                prompt.push(AgentMessage::system(
                    session_id,
                    system_prompt(project.as_ref(), workspace.as_deref(), route),
                ));
                prompt.extend(conversation.iter().cloned());
                let summary = format!("Agent 对话「{}」第 {} 轮模型调用", session.title, round);
                let ticket = race_cancel(
                    &cancel,
                    self.costs.authorize_text(
                        route,
                        summary,
                        text_estimate_chars(&prompt),
                        MAX_OUTPUT_TOKENS,
                        format!("agent:{session_id}"),
                        session.project_id,
                    ),
                )
                .await??;

                step += 1;
                self.publish_progress(
                    &session,
                    "thinking",
                    json!({
                        "step": step,
                        "round": round,
                        "provider": route.provider,
                        "model": route.model,
                    }),
                );
                let attempt = race_cancel(
                    &cancel,
                    self.model.chat(route, &prompt, &tools, MAX_OUTPUT_TOKENS),
                )
                .await;
                match attempt {
                    Ok(Ok(value)) => {
                        self.costs.settle(&ticket, value.usage)?;
                        reply = Some(value);
                        break;
                    }
                    Ok(Err(error)) => {
                        self.costs.release(&ticket);
                        last_model_error = Some(error);
                    }
                    Err(error) => {
                        self.costs.release(&ticket);
                        return Err(error);
                    }
                }
            }
            let reply =
                reply.ok_or_else(|| {
                    gateway_error(last_model_error.unwrap_or_else(|| {
                        GatewayError::Unavailable("文本模型候选均不可用".into())
                    }))
                })?;
            if cancel.is_cancelled() {
                return Err(agent_cancelled_error());
            }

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

            let message = AgentMessage::assistant(session_id, content, reply.tool_calls.clone())?;
            self.append(&message, &mut history, &mut turn)?;

            let mut stop_turn: Option<String> = None;
            for call in reply.tool_calls {
                step += 1;
                let tool: String = call.name.chars().take(80).collect();
                self.publish_progress(
                    &session,
                    "tool_started",
                    json!({
                        "step": step,
                        "tool": tool,
                        "arguments": call.arguments.clone(),
                    }),
                );
                let tool_started = Instant::now();
                let result = if cancel.is_cancelled() {
                    cancelled_tool_result()
                } else {
                    self.run_tool(&session, depth, &call, &cancel).await
                };
                if let Some(guide) = result.get("guide") {
                    self.publish_ui_guide(&session, guide);
                }
                let rejected = result
                    .get("rejected")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let error = result.get("error").map(|value| {
                    let text = value
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| value.to_string());
                    text.chars().take(1_000).collect::<String>()
                });
                self.publish_progress(
                    &session,
                    "tool_finished",
                    json!({
                        "step": step,
                        "tool": tool,
                        "ok": result.get("error").is_none(),
                        "rejected": rejected,
                        "elapsed_ms": tool_started.elapsed().as_millis() as u64,
                        "error": error,
                    }),
                );
                let text = serde_json::to_string(&result).unwrap_or_else(|_| "null".into());
                let message = AgentMessage::tool(session_id, call.id, text)?;
                self.append(&message, &mut history, &mut turn)?;
                if cancel.is_cancelled() {
                    continue;
                }
                if result
                    .get("stop")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false)
                {
                    stop_turn = Some(
                        result
                            .get("message")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("已取消本次生成。")
                            .to_string(),
                    );
                }
            }
            if cancel.is_cancelled() {
                return Err(agent_cancelled_error());
            }
            if let Some(content) = stop_turn {
                let message = AgentMessage::assistant(session_id, content, Vec::new())?;
                self.append(&message, &mut history, &mut turn)?;
                self.publish(&session);
                return Ok(ChatOutcome {
                    session,
                    messages: turn,
                });
            }
        }
    }

    fn record_cancelled_turn(
        &self,
        session: &AgentSession,
        before_ids: &HashSet<String>,
    ) -> Result<Vec<AgentMessage>, AppError> {
        let history = self.sessions.messages(&session.id, HISTORY_LIMIT)?;
        let mut answered: HashSet<String> = history
            .iter()
            .filter(|message| message.role == sdw_domain::agent::AgentRole::Tool)
            .filter_map(|message| message.tool_call_id.clone())
            .collect();
        for message in history.iter().filter(|message| {
            !before_ids.contains(&message.id.to_string())
                && message.role == sdw_domain::agent::AgentRole::Assistant
        }) {
            for call in &message.tool_calls {
                if !answered.insert(call.id.clone()) {
                    continue;
                }
                let result = cancelled_tool_result().to_string();
                let message = AgentMessage::tool(session.id, call.id.clone(), result)?;
                self.sessions.append_message(&message)?;
            }
        }
        let message = AgentMessage::assistant(session.id, "已暂停本次运行。", Vec::new())?;
        self.sessions.append_message(&message)?;
        let current = self.sessions.messages(&session.id, HISTORY_LIMIT)?;
        Ok(current
            .into_iter()
            .filter(|message| !before_ids.contains(&message.id.to_string()))
            .collect())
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
        cancel: &CancelSignal,
    ) -> serde_json::Value {
        if call.name == ASK_USER_TOOL {
            return self
                .run_ask_user_tool(session, &call.arguments, cancel)
                .await;
        }
        if call.name == "job"
            && call
                .arguments
                .get("action")
                .and_then(serde_json::Value::as_str)
                == Some("create")
        {
            if let Err(result) = self
                .ensure_generation_style(session, &call.arguments, cancel)
                .await
            {
                return result;
            }
        }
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
            let decision = match race_cancel(cancel, self.approvals.ask(ask)).await {
                Ok(decision) => decision,
                Err(_) => return cancelled_tool_result(),
            };
            if decision == sdw_domain::agent::ToolDecision::Reject {
                return json!({
                    "error": format!("用户拒绝了这个工具调用：{}", call.name),
                    "tool": call.name,
                    "rejected": true,
                });
            }
        }
        if call.name == SUBAGENT_TOOL {
            match self
                .run_subtask(session, depth, &call.arguments, cancel)
                .await
            {
                Ok(value) => value,
                Err(error) if is_agent_cancelled(&error) => cancelled_tool_result(),
                Err(error) => json!({ "error": error.to_string() }),
            }
        } else {
            if cancel.is_cancelled() {
                return cancelled_tool_result();
            }
            let Some(project_id) = session.project_id else {
                return json!({ "error": "该会话未绑定工作空间，无法执行工具" });
            };
            self.tools
                .execute_for_agent_session(&project_id, session.id, &call.name, &call.arguments)
                .unwrap_or_else(|error| json!({ "error": error }))
        }
    }

    async fn run_ask_user_tool(
        &self,
        session: &AgentSession,
        arguments: &serde_json::Value,
        cancel: &CancelSignal,
    ) -> serde_json::Value {
        let Some(gate) = &self.user_asks else {
            return json!({
                "error": "当前环境没有启用 ask_user，请让用户直接在界面设置中填写",
                "tool": ASK_USER_TOOL,
            });
        };
        let parsed = match parse_ask_user(arguments) {
            Ok(parsed) => parsed,
            Err(error) => return json!({ "error": error, "tool": ASK_USER_TOOL }),
        };
        let ask = UserAsk {
            id: String::new(),
            session_id: session.id,
            project_id: session.project_id,
            kind: "choice".into(),
            question: parsed.question.clone(),
            detail: parsed.detail.clone(),
            options: parsed.options.clone(),
            multiple: parsed.multiple,
            allow_cancel: parsed.allow_cancel,
            created_at: sdw_domain::time::now_ms(),
        };
        let answer = match race_cancel(cancel, gate.ask(ask)).await {
            Ok(answer) => answer,
            Err(_) => return cancelled_tool_result(),
        };
        if answer.cancelled || answer.selected.is_empty() {
            return json!({
                "question": parsed.question,
                "cancelled": true,
                "selected": [],
                "selected_values": [],
            });
        }
        let selected: Vec<serde_json::Value> = parsed
            .options
            .into_iter()
            .filter(|option| answer.selected.iter().any(|value| value == &option.value))
            .map(|option| {
                json!({
                    "value": option.value,
                    "label": option.label,
                })
            })
            .collect();
        json!({
            "question": parsed.question,
            "cancelled": false,
            "selected": selected,
            "selected_values": answer.selected,
        })
    }

    /// 图片/视频生成前如果工程从未选过画风，系统直接挂起 ask_user，
    /// 用户点选后写入当前设定，再继续执行原来的 job create。
    async fn ensure_generation_style(
        &self,
        session: &AgentSession,
        arguments: &serde_json::Value,
        cancel: &CancelSignal,
    ) -> Result<(), serde_json::Value> {
        let kind = arguments.get("kind").and_then(serde_json::Value::as_str);
        if !matches!(kind, Some("image" | "video")) {
            return Ok(());
        }
        let Some(project_id) = session.project_id else {
            return Ok(());
        };
        let project = self
            .projects
            .get(&project_id)
            .map_err(|error| {
                json!({
                    "error": format!("读取当前工作空间失败: {error}"),
                    "tool": "job",
                })
            })?
            .ok_or_else(|| {
                json!({
                    "error": "当前工作空间不存在，无法创建生成作业",
                    "tool": "job",
                })
            })?;
        if !project.creative.visual_style_id.trim().is_empty()
            || !project.creative.visual_style.trim().is_empty()
        {
            return Ok(());
        }
        let (Some(gate), Some(styles)) = (&self.user_asks, &self.style_choices) else {
            return Ok(());
        };
        let options = styles.style_options(&project_id).map_err(|error| {
            json!({
                "error": format!("读取风格卡失败: {error}"),
                "tool": "job",
                "requires_style": true,
            })
        })?;
        if options.is_empty() {
            return Err(json!({
                "error": "当前工作空间没有可选风格卡，请先在「配置 → 风格卡」创建后再生成",
                "tool": "job",
                "requires_style": true,
            }));
        }
        let answer = race_cancel(
            cancel,
            gate.ask(UserAsk {
                id: String::new(),
                session_id: session.id,
                project_id: Some(project_id),
                kind: "visual_style".into(),
                question: "开始生成前，请选择绘画风格".into(),
                detail: "当前工作空间还没有选择画风。选择后会自动保存，并继续创建这次生成作业。"
                    .into(),
                options: options.clone(),
                multiple: false,
                allow_cancel: true,
                created_at: sdw_domain::time::now_ms(),
            }),
        )
        .await
        .map_err(|_| cancelled_tool_result())?;
        let Some(style_id) = answer
            .selected
            .first()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .filter(|_| !answer.cancelled)
        else {
            return Err(json!({
                "error": "用户未选择绘画风格，生成作业未创建",
                "tool": "job",
                "cancelled": true,
                "requires_style": true,
                "stop": true,
                "message": "已取消本次生成。选择绘画风格后再继续。",
            }));
        };
        if !options.iter().any(|option| option.value == style_id) {
            return Err(json!({
                "error": format!("所选风格卡不可用: {style_id}"),
                "tool": "job",
                "requires_style": true,
            }));
        }
        let exists = styles.style_exists(&style_id).map_err(|error| {
            json!({
                "error": format!("校验风格卡失败: {error}"),
                "tool": "job",
                "requires_style": true,
            })
        })?;
        if !exists {
            return Err(json!({
                "error": format!("风格卡 {style_id} 已不存在，请重新选择"),
                "tool": "job",
                "requires_style": true,
            }));
        }

        let mut project = self
            .projects
            .get(&project_id)
            .map_err(|error| {
                json!({
                    "error": format!("读取当前工作空间失败: {error}"),
                    "tool": "job",
                })
            })?
            .ok_or_else(|| {
                json!({
                    "error": "当前工作空间不存在，无法保存绘画风格",
                    "tool": "job",
                })
            })?;
        let mut creative: ProjectCreative = project.creative.clone();
        creative.visual_style_id = style_id;
        project.update_creative(creative).map_err(|error| {
            json!({
                "error": format!("保存绘画风格失败: {error}"),
                "tool": "job",
            })
        })?;
        self.projects.update(&project).map_err(|error| {
            json!({
                "error": format!("保存绘画风格失败: {error}"),
                "tool": "job",
            })
        })?;
        self.events
            .publish(EventTopic::Projects, Some(project_id.to_string()));
        Ok(())
    }

    /// 子 Agent：新建一个子会话，用同一套模型/工具/花费网关跑一轮，返回最终回答。
    /// 子会话会出现在会话列表里，便于用户查看完整过程。
    async fn run_subtask(
        &self,
        parent: &AgentSession,
        depth: usize,
        arguments: &serde_json::Value,
        cancel: &CancelSignal,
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
        })?;
        let outcome = self
            .chat_with_depth(child.id, prompt, depth + 1, cancel.clone())
            .await?;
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
        cancel: &CancelSignal,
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
        let ticket = race_cancel(
            cancel,
            self.costs.authorize_text(
                route,
                format!("Agent 对话「{}」历史摘要", session.title),
                text_estimate_chars(&messages),
                SUMMARY_OUTPUT_TOKENS,
                format!("agent:{}:summary", session.id),
                session.project_id,
            ),
        )
        .await??;
        let reply = race_cancel(
            cancel,
            self.model
                .chat(route, &messages, &[], SUMMARY_OUTPUT_TOKENS),
        )
        .await?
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

    fn publish_progress(&self, session: &AgentSession, phase: &str, mut data: serde_json::Value) {
        if let Some(object) = data.as_object_mut() {
            object.insert("kind".into(), json!("agent_progress"));
            object.insert("session_id".into(), json!(session.id.to_string()));
            object.insert("phase".into(), json!(phase));
        }
        if let Some(logger) = &self.error_logger {
            let error = data
                .get("error")
                .and_then(serde_json::Value::as_str)
                .filter(|text| !text.trim().is_empty());
            if let Some(error) = error {
                if phase == "tool_finished" {
                    logger(
                        "agent_tool_error",
                        json!({
                            "session_id": session.id.to_string(),
                            "tool": data.get("tool").and_then(serde_json::Value::as_str),
                            "step": data.get("step").and_then(serde_json::Value::as_u64),
                            "elapsed_ms": data.get("elapsed_ms").and_then(serde_json::Value::as_u64),
                            "rejected": data.get("rejected").and_then(serde_json::Value::as_bool),
                            "error": error,
                        }),
                    );
                } else if phase == "failed" {
                    logger(
                        "agent_chat_error",
                        json!({
                            "session_id": session.id.to_string(),
                            "elapsed_ms": data.get("elapsed_ms").and_then(serde_json::Value::as_u64),
                            "error": error,
                        }),
                    );
                }
            }
        }
        self.events.publish_data(
            EventTopic::Agent,
            session.project_id.map(|p| p.to_string()),
            data,
        );
    }

    fn publish_ui_guide(&self, session: &AgentSession, guide: &serde_json::Value) {
        self.events.publish_data(
            EventTopic::Agent,
            session.project_id.map(|p| p.to_string()),
            json!({
                "kind": "ui_guide",
                "session_id": session.id.to_string(),
                "guide": guide,
            }),
        );
    }
}

/// 把 Agent 创建的异步作业终态追加回原会话，供界面展示和后续对话读取。
pub struct AgentJobNotifier {
    sessions: Arc<dyn AgentRepo>,
    events: SharedEventSink,
}

impl AgentJobNotifier {
    pub fn new(sessions: Arc<dyn AgentRepo>, events: SharedEventSink) -> Self {
        Self { sessions, events }
    }
}

impl JobTerminalHook for AgentJobNotifier {
    fn on_terminal(&self, job: &Job) {
        let Some(message) = job_terminal_message(job) else {
            return;
        };
        let Some(session_id) = job
            .input
            .get(AGENT_SESSION_ID_KEY)
            .and_then(serde_json::Value::as_str)
            .and_then(|raw| raw.parse::<AgentSessionId>().ok())
        else {
            return;
        };
        let Ok(Some(mut session)) = self.sessions.get_session(&session_id) else {
            return;
        };
        let already_logged = self
            .sessions
            .messages(&session_id, 200)
            .map(|messages| {
                messages.iter().any(|item| {
                    item.role == sdw_domain::agent::AgentRole::Assistant && item.content == message
                })
            })
            .unwrap_or(false);
        if !already_logged {
            if let Ok(message) = AgentMessage::assistant(session_id, message, Vec::new()) {
                let _ = self.sessions.append_message(&message);
            }
        }
        session.touch();
        let _ = self.sessions.update_session(&session);
        self.events.publish(
            EventTopic::Agent,
            session.project_id.map(|id| id.to_string()),
        );
    }
}

fn job_terminal_message(job: &Job) -> Option<String> {
    match job.state {
        JobState::Succeeded => {
            let output = job
                .output
                .as_ref()
                .and_then(|value| serde_json::to_string_pretty(value).ok())
                .unwrap_or_else(|| "null".to_string());
            let output = output.chars().take(4_000).collect::<String>();
            Some(format!(
                "后台作业 {}（{}）已成功完成。\n结果：{output}",
                job.id,
                job.kind.as_str()
            ))
        }
        JobState::Failed => Some(format!(
            "后台作业 {}（{}）执行失败。\n错误：{}",
            job.id,
            job.kind.as_str(),
            job.error.as_deref().unwrap_or("未提供错误信息")
        )),
        _ => None,
    }
}

fn sql_block_python(sql: &str) -> String {
    let literal = serde_json::to_string(sql).unwrap_or_else(|_| "\"\"".to_string());
    format!(
        r#"import json, os, sqlite3
sql = {literal}
connection = sqlite3.connect(os.environ["SDW_DATABASE"])
cursor = connection.cursor()
try:
    try:
        cursor.execute(sql)
        if cursor.description:
            columns = [item[0] for item in cursor.description]
            rows = cursor.fetchmany(501)
            print(json.dumps({{"columns": columns, "rows": rows[:500], "truncated": len(rows) > 500}}, ensure_ascii=False, default=str))
        else:
            connection.commit()
            print(json.dumps({{"changes": connection.total_changes}}, ensure_ascii=False))
    except sqlite3.ProgrammingError as error:
        if "one statement at a time" not in str(error):
            raise
        cursor.executescript(sql)
        connection.commit()
        print(json.dumps({{"changes": connection.total_changes}}, ensure_ascii=False))
except Exception as error:
    connection.rollback()
    print(json.dumps({{"error": str(error)}}, ensure_ascii=False))
    raise
finally:
    connection.close()
"#
    )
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

struct ParsedAskUser {
    question: String,
    detail: String,
    options: Vec<UserAskOption>,
    multiple: bool,
    allow_cancel: bool,
}

fn parse_ask_user(arguments: &serde_json::Value) -> Result<ParsedAskUser, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "ask_user 参数必须是 JSON 对象".to_string())?;
    let question = object
        .get("question")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "ask_user 缺少非空 question".to_string())?;
    if question.chars().count() > MAX_ASK_USER_TEXT_CHARS {
        return Err(format!(
            "ask_user 的 question 最多 {MAX_ASK_USER_TEXT_CHARS} 字"
        ));
    }
    let detail = object
        .get("detail")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .trim()
        .chars()
        .take(MAX_ASK_USER_TEXT_CHARS)
        .collect::<String>();
    let raw_options = object
        .get("options")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "ask_user 的 options 必须是数组".to_string())?;
    if raw_options.is_empty() {
        return Err("ask_user 至少需要 1 个可点击选项".into());
    }
    if raw_options.len() > MAX_ASK_USER_OPTIONS {
        return Err(format!("ask_user 最多支持 {MAX_ASK_USER_OPTIONS} 个选项"));
    }
    let mut options = Vec::with_capacity(raw_options.len());
    let mut seen = std::collections::HashSet::new();
    for raw in raw_options {
        let option = parse_ask_option(raw)?;
        if !seen.insert(option.value.clone()) {
            return Err(format!("ask_user 选项 value 重复: {}", option.value));
        }
        options.push(option);
    }
    Ok(ParsedAskUser {
        question: question.to_string(),
        detail,
        options,
        multiple: object
            .get("multiple")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        allow_cancel: object
            .get("allow_cancel")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true),
    })
}

fn parse_ask_option(raw: &serde_json::Value) -> Result<UserAskOption, String> {
    if let Some(text) = raw.as_str() {
        let value = text.trim();
        if value.is_empty() {
            return Err("ask_user 选项不能为空".into());
        }
        return Ok(UserAskOption {
            value: value.to_string(),
            label: value.to_string(),
            description: String::new(),
            group: None,
            preview_url: None,
        });
    }
    let object = raw
        .as_object()
        .ok_or_else(|| "ask_user 选项必须是字符串或对象".to_string())?;
    let value = object
        .get("value")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "ask_user 选项缺少非空 value".to_string())?;
    let label = object
        .get("label")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(value);
    let description = object
        .get("description")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .trim()
        .chars()
        .take(400)
        .collect::<String>();
    let group = object
        .get("group")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.chars().take(80).collect::<String>());
    let preview_url = object
        .get("preview_url")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| value.starts_with('/'))
        .map(|value| value.chars().take(500).collect::<String>());
    Ok(UserAskOption {
        value: value.to_string(),
        label: label.to_string(),
        description,
        group,
        preview_url,
    })
}

fn ask_user_spec() -> Result<ToolSpec, AppError> {
    ToolSpec::new(
        ASK_USER_TOOL,
        "暂停当前工具流程，向用户展示可点击选项并等待选择。需要用户拍板风格、方案或创作参数时使用；\
         不要用它询问内部 ID，也不要代替花费确认。",
        json!({
            "type": "object",
            "properties": {
                "question": {
                    "type": "string",
                    "description": "展示给用户的一句话问题"
                },
                "detail": {
                    "type": "string",
                    "description": "可选补充说明"
                },
                "options": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": MAX_ASK_USER_OPTIONS,
                    "items": {
                        "type": "object",
                        "properties": {
                            "value": { "type": "string" },
                            "label": { "type": "string" },
                            "description": { "type": "string" },
                            "group": { "type": "string" }
                        },
                        "required": ["value", "label"],
                        "additionalProperties": false
                    }
                },
                "multiple": {
                    "type": "boolean",
                    "default": false
                },
                "allow_cancel": {
                    "type": "boolean",
                    "default": true
                }
            },
            "required": ["question", "options"],
            "additionalProperties": false
        }),
    )
    .map_err(AppError::Domain)
}

fn subagent_spec() -> Result<ToolSpec, AppError> {
    ToolSpec::new(
        SUBAGENT_TOOL,
        "把一个相对独立的子任务交给新的子 Agent 会话执行。子 Agent 共用当前工作空间和工具；\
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

fn agent_cancelled_error() -> AppError {
    AppError::conflict(AGENT_CANCELLED_MESSAGE)
}

fn is_agent_cancelled(error: &AppError) -> bool {
    matches!(error, AppError::Conflict(message) if message == AGENT_CANCELLED_MESSAGE)
}

fn cancelled_tool_result() -> serde_json::Value {
    json!({
        "cancelled": true,
        "message": "用户已暂停 Agent 运行",
    })
}

async fn race_cancel<T>(
    cancel: &CancelSignal,
    future: impl Future<Output = T>,
) -> Result<T, AppError> {
    if cancel.is_cancelled() {
        return Err(agent_cancelled_error());
    }
    let rx = cancel.rx.clone();
    tokio::select! {
        biased;
        _ = wait_for_cancel(rx) => Err(agent_cancelled_error()),
        output = future => Ok(output),
    }
}

async fn wait_for_cancel(mut rx: watch::Receiver<bool>) {
    loop {
        if *rx.borrow() {
            return;
        }
        if rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

fn env_value(raw: &str) -> String {
    let trimmed = raw.trim();
    let mut out = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out
}

fn project_environment_prompt(project: &sdw_domain::project::Project) -> String {
    let mut out =
        String::from("当前工作空间环境变量（每轮实时读取，修改后立即生效；空值表示未设置）：\n");
    out.push_str("WORKSPACE_NAME=");
    out.push_str(&env_value(&project.name));
    out.push('\n');
    for (key, value) in project.creative.environment_variables() {
        out.push_str(key);
        out.push('=');
        out.push_str(&env_value(&value));
        out.push('\n');
    }
    out
}

fn system_prompt(
    project: Option<&sdw_domain::project::Project>,
    workspace: Option<&str>,
    route: &crate::ports::ModelRoute,
) -> String {
    let profile = default_agent_identity();
    let environment = project
        .map(project_environment_prompt)
        .unwrap_or_else(|| "当前工作空间环境变量：未绑定。".to_string());
    let workspace = workspace
        .map(|path| format!("\n当前 Agent 工作空间目录：{path}"))
        .unwrap_or_else(|| "\n当前会话未绑定工作空间，不能访问工作目录。".to_string());
    let skill = agent_skill_prompt(route)
        .map(|text| format!("\n\n{text}"))
        .unwrap_or_default();
    format!(
        "{}\n\n{SHARED_RULES}\n{WORKSPACE_RULE}\n\n{DRAMA_GUIDE}\n\n{environment}{workspace}\n工具已自动限定在用户当前打开的工作空间内；\
         环境变量只代表当前工作空间，不要索要、猜测或输出内部 ID。{skill}",
        profile.prompt
    )
}

/// 按实际调用的文本模型从 catalog 选择 Agent skill，并渲染到系统提示词。
fn agent_skill_prompt(route: &crate::ports::ModelRoute) -> Option<String> {
    let target = PromptTarget {
        kind: JobKind::Text,
        provider: route.provider.clone(),
        model: route.model.clone(),
        workflow_ref: None,
    };
    let skill = select_prompt_skill(Some(&target))?;
    let mut out = format!("【当前模型 skill：{} / {}】", skill.id, skill.title);
    if !skill.instructions.trim().is_empty() {
        out.push('\n');
        out.push_str(skill.instructions.trim());
    }
    if !skill.template.trim().is_empty() {
        out.push_str("\n【推荐结构】\n");
        out.push_str(skill.template.trim());
    }
    Some(out)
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

        fn delete_session(&self, id: &AgentSessionId) -> RepoResult<bool> {
            let removed = self.rows.lock().unwrap().remove(&id.to_string()).is_some();
            if removed {
                self.messages
                    .lock()
                    .unwrap()
                    .retain(|message| message.session_id != *id);
            }
            Ok(removed)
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

    struct HangingModel {
        started: Arc<tokio::sync::Notify>,
    }

    #[async_trait]
    impl AgentModel for HangingModel {
        async fn chat(
            &self,
            _route: &ModelRoute,
            _messages: &[AgentMessage],
            _tools: &[ToolSpec],
            _max_output_tokens: u64,
        ) -> Result<AgentReply, GatewayError> {
            self.started.notify_one();
            std::future::pending::<Result<AgentReply, GatewayError>>().await
        }
    }

    struct CandidateRoutes {
        routes: Vec<ModelRoute>,
    }

    impl AgentRouteResolver for CandidateRoutes {
        fn resolve_text(
            &self,
            _project_id: Option<ProjectId>,
        ) -> Result<Option<ModelRoute>, String> {
            Ok(self.routes.first().cloned())
        }

        fn resolve_text_candidates(
            &self,
            _project_id: Option<ProjectId>,
        ) -> Result<Vec<ModelRoute>, String> {
            Ok(self.routes.clone())
        }
    }

    struct FailFirstModel {
        calls: Mutex<Vec<String>>,
        systems: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl AgentModel for FailFirstModel {
        async fn chat(
            &self,
            route: &ModelRoute,
            messages: &[AgentMessage],
            _tools: &[ToolSpec],
            _max_output_tokens: u64,
        ) -> Result<AgentReply, GatewayError> {
            self.calls.lock().unwrap().push(route.model.clone());
            if let Some(system) = messages
                .first()
                .filter(|message| message.role == sdw_domain::agent::AgentRole::System)
            {
                self.systems.lock().unwrap().push(system.content.clone());
            }
            if route.model == "deepseek-chat" {
                Err(GatewayError::Unavailable("ModelNotOpen".into()))
            } else {
                Ok(reply(Some("已切换到可用模型"), vec![]))
            }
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

        fn execute(
            &self,
            _project_id: &ProjectId,
            name: &str,
            arguments: &Value,
        ) -> Result<Value, String> {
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
        progress: Mutex<Vec<Value>>,
    }

    impl crate::ports::EventSink for Events {
        fn publish(&self, _topic: EventTopic, _project_id: Option<String>) {
            *self.count.lock().unwrap() += 1;
        }

        fn publish_data(&self, topic: EventTopic, project_id: Option<String>, data: Value) {
            if data.get("kind").and_then(Value::as_str) == Some("agent_progress") {
                self.progress.lock().unwrap().push(data);
            } else {
                self.publish(topic, project_id);
            }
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
        projects: Arc<Projects>,
        model: Arc<ScriptedModel>,
        tools: Arc<Tools>,
        gate: Arc<Gate>,
        events: Arc<Events>,
        project_id: ProjectId,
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
        let project_id = match project_id {
            Some(id) => id,
            None => {
                let project =
                    Project::new(ProjectId::new(), "演示工作空间", "/tmp/current-workspace")
                        .unwrap();
                ProjectRepo::insert(projects.as_ref(), &project).unwrap();
                project.id
            }
        };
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
                project_id: Some(project_id),
                title: None,
            })
            .unwrap();
        assert!(sessions.get_session(&session.id).unwrap().is_some());
        Fixture {
            svc,
            sessions,
            projects,
            model,
            tools,
            gate,
            events,
            project_id,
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
        let session = f
            .svc
            .list_sessions(Some(f.project_id), 10, None)
            .unwrap()
            .items[0]
            .id;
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
        assert!(seen[0][0].content.contains("当前工作空间"));
        assert!(seen[0][0]
            .content
            .contains("当前模型 skill：agent-openai-compatible"));
        assert!(!seen[0][0].content.contains("当前工程："));
        assert!(!seen[0][0].content.contains("内部 ID:"));
        assert_eq!(
            f.tools.calls.lock().unwrap()[0],
            ("project_list".into(), json!({"limit": 10}))
        );
        assert_eq!(*f.events.count.lock().unwrap(), 2);
        let progress = f.events.progress.lock().unwrap();
        let phases: Vec<_> = progress
            .iter()
            .filter_map(|item| item.get("phase").and_then(Value::as_str))
            .collect();
        assert!(phases.contains(&"started"));
        assert!(phases.contains(&"thinking"));
        assert!(phases.contains(&"tool_started"));
        assert!(phases.contains(&"tool_finished"));
        assert!(phases.contains(&"completed"));
        assert!(progress
            .iter()
            .all(|item| !item.to_string().contains("demo")));

        // 历史消息只追加，不改写。
        let stored = f.sessions.messages.lock().unwrap();
        assert_eq!(stored.len(), 4);
    }

    #[tokio::test]
    async fn runtime_model_failure_falls_back_within_the_same_turn() {
        let sessions = Arc::new(Sessions::default());
        let projects = Arc::new(Projects::default());
        let project =
            Project::new(ProjectId::new(), "模型判活", "/tmp/model-availability").unwrap();
        ProjectRepo::insert(projects.as_ref(), &project).unwrap();
        let primary = ModelRoute {
            provider: "deepseek".into(),
            model: "deepseek-chat".into(),
            ..route()
        };
        let backup = ModelRoute {
            provider: "ark".into(),
            model: "doubao-seed-2-0-lite-260428".into(),
            ..route()
        };
        let model = Arc::new(FailFirstModel {
            calls: Mutex::new(Vec::new()),
            systems: Mutex::new(Vec::new()),
        });
        let gate = Arc::new(Gate {
            decision: Mutex::new(CostDecision::Approve),
            asks: Mutex::new(Vec::new()),
        });
        let costs = Arc::new(CostService::new(
            Arc::new(FixedEstimator {
                total: 0.0,
                threshold: 1.0,
            }),
            gate,
            empty_ledger(),
            BudgetPolicy::default(),
        ));
        let svc = AgentService::new(
            sessions,
            projects,
            Arc::new(CandidateRoutes {
                routes: vec![primary, backup],
            }),
            model.clone(),
            Arc::new(Tools::ok(json!({}))),
            costs,
            Arc::new(Events::default()),
        );
        let session = svc
            .create_session(NewAgentSession {
                project_id: Some(project.id),
                title: None,
            })
            .unwrap();
        let outcome = svc.chat(session.id, "你好").await.unwrap();
        assert_eq!(outcome.messages.last().unwrap().content, "已切换到可用模型");
        assert_eq!(
            *model.calls.lock().unwrap(),
            vec![
                "deepseek-chat".to_string(),
                "doubao-seed-2-0-lite-260428".to_string()
            ]
        );
        let systems = model.systems.lock().unwrap();
        assert_eq!(systems.len(), 2);
        assert!(systems[0].contains("当前模型 skill：agent-deepseek"));
        assert!(systems[1].contains("当前模型 skill：agent-ark"));
        assert!(!systems[1].contains("agent-deepseek"));
    }

    #[tokio::test]
    async fn existing_session_reads_updated_project_environment_each_turn() {
        let f = fixture(
            None,
            vec![reply(Some("第一轮"), vec![]), reply(Some("第二轮"), vec![])],
            Tools::ok(json!({})),
            Ok(Some(route())),
        );
        let session = f
            .svc
            .list_sessions(Some(f.project_id), 10, None)
            .unwrap()
            .items[0]
            .id;

        let mut project = f.projects.get(&f.project_id).unwrap().unwrap();
        let mut creative = project.creative.clone();
        creative.genre = "悬疑".into();
        creative.logline = "雨夜里的最后一班地铁".into();
        creative.scenes = vec!["雨夜天台".into(), "旧仓库".into()];
        project.update_creative(creative).unwrap();
        f.projects.update(&project).unwrap();

        f.svc.chat(session, "先读当前设定").await.unwrap();
        {
            let seen = f.model.seen.lock().unwrap();
            let system = &seen[0][0].content;
            assert!(system.contains("WORKSPACE_GENRE=悬疑"));
            assert!(system.contains("WORKSPACE_LOGLINE=雨夜里的最后一班地铁"));
            assert!(system.contains("WORKSPACE_SCENES=雨夜天台,旧仓库"));
            assert!(!system.contains("PROJECT_ID="));
        }

        let mut project = f.projects.get(&f.project_id).unwrap().unwrap();
        let mut creative = project.creative.clone();
        creative.genre = "科幻".into();
        creative.logline = "星港失联".into();
        creative.premise = "第一行\n第二行".into();
        creative.scenes = vec!["星港".into()];
        project.update_creative(creative).unwrap();
        f.projects.update(&project).unwrap();

        f.svc.chat(session, "再用新设定").await.unwrap();
        let seen = f.model.seen.lock().unwrap();
        let system = &seen[1][0].content;
        assert!(system.contains("WORKSPACE_GENRE=科幻"));
        assert!(system.contains("WORKSPACE_LOGLINE=星港失联"));
        assert!(system.contains("WORKSPACE_PREMISE=第一行\\n第二行"));
        assert!(system.contains("WORKSPACE_SCENES=星港"));
        assert!(!system.contains("WORKSPACE_GENRE=悬疑"));
    }

    #[tokio::test]
    async fn tool_error_is_fed_back_instead_of_aborting() {
        let call = ToolCall::new("call-1", "project_list", json!({})).unwrap();
        let Fixture {
            svc,
            sessions,
            projects: _,
            model,
            tools,
            events,
            gate: _,
            project_id,
        } = fixture(
            None,
            vec![reply(None, vec![call]), reply(Some("工具失败了。"), vec![])],
            Tools {
                calls: Mutex::new(Vec::new()),
                result: Err("数据库忙".into()),
            },
            Ok(Some(route())),
        );
        let logs = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
        let captured = logs.clone();
        let svc = svc.with_error_logger(move |event, fields| {
            captured.lock().unwrap().push((event.to_owned(), fields));
        });
        let session = svc.list_sessions(Some(project_id), 10, None).unwrap().items[0].id;
        let outcome = svc.chat(session, "x").await.unwrap();
        assert!(outcome.messages[2].content.contains("数据库忙"));
        assert_eq!(outcome.messages[3].content, "工具失败了。");
        let progress = events.progress.lock().unwrap();
        let finished = progress
            .iter()
            .find(|event| event.get("phase").and_then(Value::as_str) == Some("tool_finished"))
            .expect("tool_finished event");
        assert_eq!(finished["ok"], false);
        assert_eq!(finished["error"], "数据库忙");
        drop(progress);
        let logs = logs.lock().unwrap();
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].0, "agent_tool_error");
        assert_eq!(logs[0].1["tool"], "project_list");
        assert_eq!(logs[0].1["step"], 2);
        assert_eq!(logs[0].1["error"], "数据库忙");
        assert_eq!(sessions.messages.lock().unwrap().len(), 4);
        assert_eq!(model.seen.lock().unwrap().len(), 2);
        assert_eq!(tools.calls.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn chat_failure_is_written_to_error_logger() {
        let Fixture {
            svc,
            sessions: _,
            project_id,
            ..
        } = fixture(None, vec![], Tools::ok(json!({})), Ok(None));
        let logs = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
        let captured = logs.clone();
        let svc = svc.with_error_logger(move |event, fields| {
            captured.lock().unwrap().push((event.to_owned(), fields));
        });
        let session = svc.list_sessions(Some(project_id), 10, None).unwrap().items[0].id;
        assert!(svc.chat(session, "你好").await.is_err());
        let logs = logs.lock().unwrap();
        let (event, fields) = logs
            .iter()
            .find(|(event, _)| event == "agent_chat_error")
            .expect("agent_chat_error log");
        assert_eq!(event, "agent_chat_error");
        assert!(fields["error"]
            .as_str()
            .is_some_and(|error| error.contains("models/text")));
    }

    #[tokio::test]
    async fn blank_message_and_missing_model_are_rejected() {
        let f = fixture(None, vec![], Tools::ok(json!({})), Ok(Some(route())));
        let session = f
            .svc
            .list_sessions(Some(f.project_id), 10, None)
            .unwrap()
            .items[0]
            .id;
        assert!(matches!(
            f.svc.chat(session, "  ").await.unwrap_err(),
            AppError::Domain(_)
        ));

        let f = fixture(None, vec![], Tools::ok(json!({})), Ok(None));
        let session = f
            .svc
            .list_sessions(Some(f.project_id), 10, None)
            .unwrap()
            .items[0]
            .id;
        assert!(matches!(
            f.svc.chat(session, "hi").await.unwrap_err(),
            AppError::Unavailable(_)
        ));
    }

    #[tokio::test]
    async fn cancel_chat_interrupts_model_wait_and_records_pause() {
        let sessions = Arc::new(Sessions::default());
        let projects = Arc::new(Projects::default());
        let project = Project::new(ProjectId::new(), "暂停测试", "/tmp/pause-test").unwrap();
        ProjectRepo::insert(projects.as_ref(), &project).unwrap();
        let started = Arc::new(tokio::sync::Notify::new());
        let events = Arc::new(Events::default());
        let costs = Arc::new(CostService::new(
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
        ));
        let svc = Arc::new(AgentService::new(
            sessions.clone(),
            projects,
            Arc::new(Routes {
                route: Ok(Some(route())),
            }),
            Arc::new(HangingModel {
                started: started.clone(),
            }),
            Arc::new(Tools::ok(json!({}))),
            costs,
            events.clone(),
        ));
        let session = svc
            .create_session(NewAgentSession {
                project_id: Some(project.id),
                title: None,
            })
            .unwrap();
        let task = {
            let svc = svc.clone();
            tokio::spawn(async move { svc.chat(session.id, "先想一下").await })
        };
        tokio::time::timeout(std::time::Duration::from_secs(2), started.notified())
            .await
            .expect("model should start");
        assert!(svc.cancel_chat(session.id));

        let outcome = tokio::time::timeout(std::time::Duration::from_secs(2), task)
            .await
            .expect("chat should stop promptly")
            .unwrap()
            .unwrap();
        assert_eq!(outcome.messages.last().unwrap().content, "已暂停本次运行。");
        assert_eq!(outcome.messages[0].role.as_str(), "user");
        assert_eq!(
            sessions.messages.lock().unwrap().last().unwrap().content,
            "已暂停本次运行。"
        );
        let progress = events.progress.lock().unwrap();
        assert!(progress
            .iter()
            .any(|event| event.get("phase").and_then(Value::as_str) == Some("cancelled")));
        assert!(!progress
            .iter()
            .any(|event| event.get("phase").and_then(Value::as_str) == Some("failed")));
        assert!(!svc.cancel_chat(session.id));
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
        let session = f
            .svc
            .list_sessions(Some(f.project_id), 10, None)
            .unwrap()
            .items[0]
            .id;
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

    struct ImmediateUserAsk {
        asks: Mutex<Vec<UserAsk>>,
    }

    #[async_trait]
    impl UserAskGate for ImmediateUserAsk {
        async fn ask(&self, ask: UserAsk) -> UserAskAnswer {
            self.asks.lock().unwrap().push(ask);
            UserAskAnswer {
                selected: vec!["cyber".into()],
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

    struct NoStyleChoices;

    impl StyleChoiceProvider for NoStyleChoices {
        fn style_options(&self, _project_id: &ProjectId) -> Result<Vec<UserAskOption>, String> {
            Ok(Vec::new())
        }

        fn style_exists(&self, _style_id: &str) -> Result<bool, String> {
            Ok(false)
        }
    }

    #[tokio::test]
    async fn ask_user_returns_selected_option_to_the_model() {
        let call = ToolCall::new(
            "call-ask",
            ASK_USER_TOOL,
            json!({
                "question": "选择画面方向",
                "options": [
                    {"value": "cyber", "label": "赛博霓虹"},
                    {"value": "film", "label": "胶片写实"}
                ]
            }),
        )
        .unwrap();
        let mut f = fixture(
            None,
            vec![
                reply(None, vec![call]),
                reply(Some("已按赛博霓虹继续。"), vec![]),
            ],
            Tools::ok(json!({})),
            Ok(Some(route())),
        );
        let gate = Arc::new(ImmediateUserAsk {
            asks: Mutex::new(Vec::new()),
        });
        f.svc = f.svc.with_user_asks(gate.clone(), Arc::new(NoStyleChoices));
        let session = f
            .svc
            .list_sessions(Some(f.project_id), 10, None)
            .unwrap()
            .items[0]
            .id;

        let outcome = f.svc.chat(session, "帮我选画面").await.unwrap();
        assert_eq!(
            outcome.messages.last().unwrap().content,
            "已按赛博霓虹继续。"
        );
        let tool_message = outcome
            .messages
            .iter()
            .find(|message| message.role == sdw_domain::agent::AgentRole::Tool)
            .unwrap();
        assert!(tool_message.content.contains("\"value\":\"cyber\""));
        assert!(tool_message.content.contains("\"label\":\"赛博霓虹\""));
        assert!(f.tools.calls.lock().unwrap().is_empty());
        let asks = gate.asks.lock().unwrap();
        assert_eq!(asks.len(), 1);
        assert_eq!(asks[0].kind, "choice");
        assert_eq!(asks[0].question, "选择画面方向");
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
            let session = f
                .svc
                .list_sessions(Some(f.project_id), 10, None)
                .unwrap()
                .items[0]
                .id;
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
        let session = f
            .svc
            .list_sessions(Some(f.project_id), 10, None)
            .unwrap()
            .items[0]
            .id;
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
        let sessions = f.svc.list_sessions(Some(f.project_id), 10, None).unwrap();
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
        let session = f
            .svc
            .list_sessions(Some(f.project_id), 10, None)
            .unwrap()
            .items[0]
            .id;
        let outcome = f.svc.chat(session, "开始").await.unwrap();
        assert_eq!(outcome.messages.last().unwrap().content, "上层收尾");
        // 只创建了一个子会话，没有第二层；错误回灌在子会话里。
        let sessions = f.svc.list_sessions(Some(f.project_id), 10, None).unwrap();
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
        let session = f
            .svc
            .list_sessions(Some(f.project_id), 10, None)
            .unwrap()
            .items[0]
            .id;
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
    async fn tool_rounds_are_not_capped() {
        let call = ToolCall::new("call", "project_list", json!({})).unwrap();
        let rounds = 12;
        let mut replies = (0..rounds)
            .map(|_| reply(None, vec![call.clone()]))
            .collect::<Vec<_>>();
        replies.push(reply(Some("超过旧上限后仍已完成。"), Vec::new()));
        let f = fixture(None, replies, Tools::ok(json!({})), Ok(Some(route())));
        let session = f
            .svc
            .list_sessions(Some(f.project_id), 10, None)
            .unwrap()
            .items[0]
            .id;
        let outcome = f.svc.chat(session, "loop").await.unwrap();
        let last = outcome.messages.last().unwrap();
        assert_eq!(last.role.as_str(), "assistant");
        assert_eq!(last.content, "超过旧上限后仍已完成。");
        assert_eq!(f.tools.calls.lock().unwrap().len(), rounds);
        assert!(outcome.messages.len() > 8 * 2);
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
        let session = f
            .svc
            .list_sessions(Some(f.project_id), 10, None)
            .unwrap()
            .items[0]
            .id;
        let outcome = f.svc.chat(session, "云端问题").await.unwrap();
        assert_eq!(outcome.messages.last().unwrap().content, "云端完成");
        {
            let asks = f.gate.asks.lock().unwrap();
            assert_eq!(asks.len(), 1);
            assert_eq!(asks[0].estimate.total, 2.0);
            assert!(asks[0].summary.contains("第 1 轮"));
            assert!(!asks[0].local_available);
        }

        let f = fixture_with_cost(
            None,
            vec![reply(Some("不应该执行"), vec![])],
            Tools::ok(json!({})),
            Ok(Some(cloud.clone())),
            2.0,
            CostDecision::Cancel,
        );
        let session = f
            .svc
            .list_sessions(Some(f.project_id), 10, None)
            .unwrap()
            .items[0]
            .id;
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
        let session = f
            .svc
            .list_sessions(Some(f.project_id), 10, None)
            .unwrap()
            .items[0]
            .id;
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
            })
            .unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)));

        let err = svc
            .create_session(NewAgentSession {
                project_id: None,
                title: None,
            })
            .unwrap_err();
        assert!(matches!(err, AppError::Domain(_)));
        assert!(matches!(
            svc.list_sessions(None, 10, None).unwrap_err(),
            AppError::Domain(_)
        ));
    }
}
