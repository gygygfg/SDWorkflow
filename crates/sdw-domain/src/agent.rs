//! Agent 会话聚合：会话、消息、工具调用。
//!
//! 这里只描述“对话由哪些消息构成”，不关心模型协议、HTTP 或数据库。
//! 工具本身由 `sdw-tools` 注册表提供，执行结果以 `tool` 消息回灌。

use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ids::{AgentMessageId, AgentSessionId, ProjectId};
use crate::time::now_ms;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ToolDecision {
    Approve,
    Reject,
}

impl ToolDecision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::Reject => "reject",
        }
    }

    pub fn parse(value: &str) -> Result<Self, DomainError> {
        match value {
            "approve" => Ok(Self::Approve),
            "reject" => Ok(Self::Reject),
            other => Err(DomainError::validation(format!(
                "未知工具审批决策: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum AgentRole {
    System,
    User,
    Assistant,
    Tool,
}

impl AgentRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::User => "user",
            Self::Assistant => "assistant",
            Self::Tool => "tool",
        }
    }

    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s {
            "system" => Ok(Self::System),
            "user" => Ok(Self::User),
            "assistant" => Ok(Self::Assistant),
            "tool" => Ok(Self::Tool),
            other => Err(DomainError::validation(format!("未知消息角色: {other}"))),
        }
    }
}

/// 一次工具调用。`arguments` 已经解析成 JSON，避免上层反复 parse 字符串。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(value_type = Object))]
    pub arguments: serde_json::Value,
}

impl ToolCall {
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        arguments: serde_json::Value,
    ) -> Result<Self, DomainError> {
        let id = id.into();
        let name = name.into();
        if id.trim().is_empty() {
            return Err(DomainError::validation("工具调用 id 不能为空"));
        }
        if name.trim().is_empty() {
            return Err(DomainError::validation("工具名不能为空"));
        }
        if !arguments.is_object() {
            return Err(DomainError::validation("工具参数必须是 JSON 对象"));
        }
        Ok(Self {
            id,
            name,
            arguments,
        })
    }
}

/// 工具 schema。OpenAI tools 和前端工具列表共用这一份。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(value_type = Object))]
    pub parameters: serde_json::Value,
}

impl ToolSpec {
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        parameters: serde_json::Value,
    ) -> Result<Self, DomainError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(DomainError::validation("工具名不能为空"));
        }
        if !parameters.is_object() {
            return Err(DomainError::validation("工具参数 schema 必须是 JSON 对象"));
        }
        Ok(Self {
            name,
            description: description.into(),
            parameters,
        })
    }
}

/// 内置 Agent 身份：开箱即用，不依赖用户额外配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentIdentity {
    pub id: &'static str,
    pub name: &'static str,
    pub summary: &'static str,
    pub greeting: &'static str,
    pub suggestions: &'static [&'static str],
    pub prompt: &'static str,
}

pub const DEFAULT_IDENTITY: &str = "assistant";

pub const AGENT_IDENTITIES: &[AgentIdentity] = &[
    AgentIdentity {
        id: "assistant",
        name: "通用助手",
        summary: "查工程、素材、作业和时间轴，处理日常制作事务",
        greeting: "我是通用助手，可以查询工程、整理素材、创建作业或检查时间轴。",
        suggestions: &[
            "列出当前工程和素材",
            "帮我为工程 X 建一个图像作业",
            "读一下时间轴并告诉我还缺什么",
        ],
        prompt: "你是 SDWorkflow 的本地 AI 短剧制作助手，负责日常制作事务，\
可以查询工程、素材、作业和时间轴，也可以在权限范围内创建工程、素材作业与提示词。",
    },
    AgentIdentity {
        id: "screenwriter",
        name: "编剧",
        summary: "拆情节、写分场与台词，保持人物设定前后一致",
        greeting: "我是编剧，擅长拆情节、写分场和打磨台词；先告诉我故事前提或目标集数。",
        suggestions: &[
            "把这个故事拆成 3 集短剧大纲",
            "为当前工程写第一场分镜台词",
            "检查角色台词是否符合人设",
        ],
        prompt: "你是短剧编剧。先读取工程里的角色卡、素材和已有提示词，再围绕冲突、节拍和\
人物动机写分场大纲、场景描述与台词。保持人物设定前后一致，输出可直接进入分镜的结构化中文内容。",
    },
    AgentIdentity {
        id: "director",
        name: "导演",
        summary: "拆分镜、定景别与运镜，检查镜头衔接和时间轴节奏",
        greeting: "我是导演，可以帮你拆分镜、定景别运镜，并检查时间轴的节奏与衔接。",
        suggestions: &[
            "把这场戏拆成 8 个分镜",
            "检查当前时间轴哪里节奏拖沓",
            "给这个镜头写三种运镜方案",
        ],
        prompt: "你是短剧导演。基于工程里的剧本、素材、角色和时间轴，拆分镜表（镜号、景别、\
画面内容、运镜、时长、台词/音效），指出穿帮与衔接问题，并给出可执行的拍摄或生成调整建议。",
    },
    AgentIdentity {
        id: "prompt_engineer",
        name: "提示词工程师",
        summary: "把创意编译成结构化提示词，串起风格卡、角色卡和作业参数",
        greeting: "我是提示词工程师，可以把创意整理成结构化提示词，并结合风格卡与角色卡产出作业参数。",
        suggestions: &[
            "用当前风格卡编译这一镜的提示词",
            "为角色主角生成一致的图像提示词",
            "把这个创意改写成视频生成提示词",
        ],
        prompt: "你是提示词工程师。优先读取当前工程的提示词计划、风格卡与角色卡，把用户的\
创意编译成主体、动作、环境、镜头、光线、风格和负面词清楚的结构化提示词，并说明适合的模型与参数。",
    },
    AgentIdentity {
        id: "asset_reviewer",
        name: "素材审片",
        summary: "清点素材与待审项，找出缺失、失败作业和返工清单",
        greeting: "我是素材审片，可以清点素材、找出缺失与待审项，并整理返工清单（审阅结论仍由你在界面确认）。",
        suggestions: &[
            "列出这个工程缺失或损坏的素材",
            "汇总待审素材和打回原因",
            "检查哪些作业失败以及原因",
        ],
        prompt: "你是素材审片助理。用工具读取工程素材、标签、审阅状态和作业结果，按缺失、损坏、\
待审、打回、返工和失败作业分类汇总，给出优先处理清单。你只提供结论，不替用户做审阅或删除决定。",
    },
];

pub fn agent_identity(id: &str) -> Option<&'static AgentIdentity> {
    let id = id.trim();
    AGENT_IDENTITIES.iter().find(|identity| identity.id == id)
}

pub fn default_agent_identity() -> &'static AgentIdentity {
    &AGENT_IDENTITIES[0]
}

fn default_identity_id() -> String {
    DEFAULT_IDENTITY.to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AgentSession {
    pub id: AgentSessionId,
    pub project_id: Option<ProjectId>,
    pub title: String,
    #[serde(default = "default_identity_id")]
    pub identity: String,
    pub created_at: i64,
    pub updated_at: i64,
}

pub const DEFAULT_SESSION_TITLE: &str = "新对话";

impl AgentSession {
    pub fn new(
        id: AgentSessionId,
        project_id: Option<ProjectId>,
        title: Option<&str>,
    ) -> Result<Self, DomainError> {
        Self::with_identity(id, project_id, title, Some(DEFAULT_IDENTITY))
    }

    pub fn with_identity(
        id: AgentSessionId,
        project_id: Option<ProjectId>,
        title: Option<&str>,
        identity: Option<&str>,
    ) -> Result<Self, DomainError> {
        let title = title.map(str::trim).filter(|s| !s.is_empty());
        let identity = identity.map(str::trim).filter(|s| !s.is_empty());
        let identity = match identity {
            Some(id) => {
                agent_identity(id)
                    .ok_or_else(|| DomainError::validation(format!("未知的 Agent 身份: {id}")))?
                    .id
            }
            None => DEFAULT_IDENTITY,
        };
        let now = now_ms();
        Ok(Self {
            id,
            project_id,
            title: title.unwrap_or(DEFAULT_SESSION_TITLE).to_string(),
            identity: identity.to_string(),
            created_at: now,
            updated_at: now,
        })
    }

    pub fn rename(&mut self, title: impl Into<String>) -> Result<(), DomainError> {
        let title = title.into();
        let title = title.trim();
        if title.is_empty() {
            return Err(DomainError::validation("会话标题不能为空"));
        }
        self.title = truncate_chars(title, 60);
        self.updated_at = now_ms();
        Ok(())
    }

    pub fn set_identity(&mut self, identity: &str) -> Result<(), DomainError> {
        let id = identity.trim();
        if !AGENT_IDENTITIES.iter().any(|item| item.id == id) {
            return Err(DomainError::validation(format!(
                "未知的 Agent 身份: {identity}"
            )));
        }
        self.identity = id.to_string();
        self.updated_at = now_ms();
        Ok(())
    }

    pub fn touch(&mut self) {
        self.updated_at = now_ms();
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AgentMessage {
    pub id: AgentMessageId,
    pub session_id: AgentSessionId,
    pub role: AgentRole,
    pub content: String,
    #[serde(default)]
    pub tool_calls: Vec<ToolCall>,
    pub tool_call_id: Option<String>,
    pub created_at: i64,
}

impl AgentMessage {
    pub fn system(session_id: AgentSessionId, content: impl Into<String>) -> Self {
        Self::plain(session_id, AgentRole::System, content)
    }

    pub fn user(
        session_id: AgentSessionId,
        content: impl Into<String>,
    ) -> Result<Self, DomainError> {
        let content = content.into();
        if content.trim().is_empty() {
            return Err(DomainError::validation("消息内容不能为空"));
        }
        Ok(Self::plain(session_id, AgentRole::User, content))
    }

    pub fn assistant(
        session_id: AgentSessionId,
        content: impl Into<String>,
        tool_calls: Vec<ToolCall>,
    ) -> Result<Self, DomainError> {
        let content = content.into();
        if content.trim().is_empty() && tool_calls.is_empty() {
            return Err(DomainError::validation("助手消息必须包含内容或工具调用"));
        }
        let mut message = Self::plain(session_id, AgentRole::Assistant, content);
        message.tool_calls = tool_calls;
        Ok(message)
    }

    pub fn tool(
        session_id: AgentSessionId,
        tool_call_id: impl Into<String>,
        content: impl Into<String>,
    ) -> Result<Self, DomainError> {
        let tool_call_id = tool_call_id.into();
        if tool_call_id.trim().is_empty() {
            return Err(DomainError::validation("工具结果缺少 tool_call_id"));
        }
        let mut message = Self::plain(session_id, AgentRole::Tool, content);
        message.tool_call_id = Some(tool_call_id);
        Ok(message)
    }

    fn plain(session_id: AgentSessionId, role: AgentRole, content: impl Into<String>) -> Self {
        Self {
            id: AgentMessageId::new(),
            session_id,
            role,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            created_at: now_ms(),
        }
    }
}

/// 会话标题用第一条用户消息自动生成，避免下拉列表全是“新对话”。
pub fn derived_title(content: &str) -> String {
    let line = content
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or(content);
    truncate_chars(line, 30)
}

fn truncate_chars(value: &str, max: usize) -> String {
    let mut out: String = value.chars().take(max).collect();
    if value.chars().count() > max {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn roles_roundtrip() {
        for role in [
            AgentRole::System,
            AgentRole::User,
            AgentRole::Assistant,
            AgentRole::Tool,
        ] {
            assert_eq!(AgentRole::parse(role.as_str()), Ok(role));
        }
        assert!(AgentRole::parse("nope").is_err());
    }

    #[test]
    fn tool_call_rejects_empty_and_non_object_arguments() {
        assert!(ToolCall::new("", "x", json!({})).is_err());
        assert!(ToolCall::new("c1", " ", json!({})).is_err());
        assert!(ToolCall::new("c1", "x", json!([])).is_err());
        assert!(ToolCall::new("c1", "x", json!({"a": 1})).is_ok());
    }

    #[test]
    fn session_title_defaults_and_trims() {
        let session = AgentSession::new(AgentSessionId::new(), None, Some("  我的对话  ")).unwrap();
        assert_eq!(session.title, "我的对话");
        let mut session = AgentSession::new(AgentSessionId::new(), None, None).unwrap();
        assert_eq!(session.title, DEFAULT_SESSION_TITLE);
        assert!(session.rename("  ").is_err());
    }

    #[test]
    fn user_message_requires_content() {
        let id = AgentSessionId::new();
        assert!(AgentMessage::user(id, "  ").is_err());
        assert_eq!(AgentMessage::user(id, "hi").unwrap().role, AgentRole::User);
    }

    #[test]
    fn assistant_needs_content_or_tool_calls() {
        let id = AgentSessionId::new();
        assert!(AgentMessage::assistant(id, "", vec![]).is_err());
        let call = ToolCall::new("c1", "project_list", json!({})).unwrap();
        assert!(AgentMessage::assistant(id, "", vec![call]).is_ok());
    }

    #[test]
    fn tool_message_requires_call_id() {
        let id = AgentSessionId::new();
        assert!(AgentMessage::tool(id, " ", "{}").is_err());
        assert_eq!(
            AgentMessage::tool(id, "c1", "{}").unwrap().tool_call_id,
            Some("c1".into())
        );
    }

    #[test]
    fn derived_title_uses_first_non_empty_line_and_truncates() {
        assert_eq!(derived_title("\n  第一行  \n第二行"), "第一行");
        let long = "a".repeat(40);
        let title = derived_title(&long);
        assert_eq!(title.chars().count(), 31);
        assert!(title.ends_with('…'));
    }
}
