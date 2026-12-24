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

/// 固定通用助手身份：开箱即用，不提供身份切换。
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
/// 内部提示词子会话的固定身份；这些会话不应出现在用户的 Agent 会话列表里。
pub const PROMPT_REFINER_IDENTITY: &str = "prompt_refiner";
/// 自动检查审阅素材的内部会话身份；不进入用户可见的 Agent 会话列表。
pub const REVIEW_CHECKER_IDENTITY: &str = "review_checker";

pub const ASSISTANT_IDENTITY: AgentIdentity = AgentIdentity {
    id: "assistant",
    name: "通用助手",
    summary: "查素材、作业和时间轴，处理当前工作空间的日常制作事务",
    greeting: "我是通用助手，可以整理当前素材、创建作业或检查时间轴。",
    suggestions: &[
        "列出当前素材",
        "帮我建一个图像作业",
        "读一下时间轴并告诉我还缺什么",
    ],
    prompt: "你是 SDWorkflow 的本地 AI 短剧制作助手，负责当前工作空间的日常制作事务。\
可以读取和修改隔离数据副本、用 Python 与 Shell 处理素材和脚本，也可以创建作业与提示词。\
数据库修改会先经过系统校验再合并；不要索要或输出内部作用域 ID。",
};

pub fn default_agent_identity() -> &'static AgentIdentity {
    &ASSISTANT_IDENTITY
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
        let title = title.map(str::trim).filter(|s| !s.is_empty());
        let now = now_ms();
        Ok(Self {
            id,
            project_id,
            title: title.unwrap_or(DEFAULT_SESSION_TITLE).to_string(),
            identity: DEFAULT_IDENTITY.to_string(),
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
