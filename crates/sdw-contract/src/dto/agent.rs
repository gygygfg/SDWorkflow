use serde::{Deserialize, Serialize};

use sdw_domain::agent::{AgentMessage, AgentRole, AgentSession, ToolCall, ToolSpec};
use sdw_domain::ids::{AgentMessageId, AgentSessionId, ProjectId};

use crate::pagination::PageQuery;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CreateAgentSessionRequest {
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    #[serde(default)]
    pub title: Option<String>,
    /// 内置身份 ID；省略时使用默认身份 assistant。
    #[serde(default)]
    pub identity: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct UpdateAgentSessionRequest {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub identity: Option<String>,
}

/// 内置 Agent 身份（开箱即用，无需用户配置）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AgentIdentityResponse {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub greeting: String,
    pub suggestions: Vec<String>,
    pub system_prompt: String,
}

impl From<&sdw_domain::agent::AgentIdentity> for AgentIdentityResponse {
    fn from(identity: &sdw_domain::agent::AgentIdentity) -> Self {
        Self {
            id: identity.id.to_string(),
            name: identity.name.to_string(),
            summary: identity.summary.to_string(),
            greeting: identity.greeting.to_string(),
            suggestions: identity
                .suggestions
                .iter()
                .map(|item| (*item).to_string())
                .collect(),
            system_prompt: identity.prompt.to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ListAgentSessionsQuery {
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub cursor: Option<String>,
}

impl ListAgentSessionsQuery {
    pub fn page(&self) -> PageQuery {
        PageQuery {
            limit: self.limit,
            cursor: self.cursor.clone(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ListAgentMessagesQuery {
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AgentSessionResponse {
    pub id: AgentSessionId,
    pub project_id: Option<ProjectId>,
    pub title: String,
    pub identity: String,
    pub created_at: i64,
    pub updated_at: i64,
}

impl From<&AgentSession> for AgentSessionResponse {
    fn from(session: &AgentSession) -> Self {
        Self {
            id: session.id,
            project_id: session.project_id,
            title: session.title.clone(),
            identity: session.identity.clone(),
            created_at: session.created_at,
            updated_at: session.updated_at,
        }
    }
}

impl From<AgentSession> for AgentSessionResponse {
    fn from(session: AgentSession) -> Self {
        Self::from(&session)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AgentToolCallResponse {
    pub id: String,
    pub name: String,
    #[schema(value_type = Object)]
    pub arguments: serde_json::Value,
}

impl From<&ToolCall> for AgentToolCallResponse {
    fn from(call: &ToolCall) -> Self {
        Self {
            id: call.id.clone(),
            name: call.name.clone(),
            arguments: call.arguments.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AgentMessageResponse {
    pub id: AgentMessageId,
    pub session_id: AgentSessionId,
    pub role: AgentRole,
    pub content: String,
    pub tool_calls: Vec<AgentToolCallResponse>,
    pub tool_call_id: Option<String>,
    pub created_at: i64,
}

impl From<&AgentMessage> for AgentMessageResponse {
    fn from(message: &AgentMessage) -> Self {
        Self {
            id: message.id,
            session_id: message.session_id,
            role: message.role,
            content: message.content.clone(),
            tool_calls: message
                .tool_calls
                .iter()
                .map(AgentToolCallResponse::from)
                .collect(),
            tool_call_id: message.tool_call_id.clone(),
            created_at: message.created_at,
        }
    }
}

impl From<AgentMessage> for AgentMessageResponse {
    fn from(message: AgentMessage) -> Self {
        Self::from(&message)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AgentChatRequest {
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AgentSessionDetailResponse {
    pub session: AgentSessionResponse,
    pub messages: Vec<AgentMessageResponse>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AgentChatResponse {
    pub session: AgentSessionResponse,
    /// 本轮新增的消息。
    pub messages: Vec<AgentMessageResponse>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ToolAskResponse {
    pub id: String,
    pub session_id: AgentSessionId,
    pub project_id: Option<ProjectId>,
    pub tool: String,
    #[schema(value_type = Object)]
    pub arguments: serde_json::Value,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ToolDecisionRequest {
    pub decision: sdw_domain::agent::ToolDecision,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ToolDecisionResponse {
    pub accepted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AgentToolResponse {
    pub name: String,
    pub description: String,
    #[schema(value_type = Object)]
    pub parameters: serde_json::Value,
}

impl From<&ToolSpec> for AgentToolResponse {
    fn from(spec: &ToolSpec) -> Self {
        Self {
            name: spec.name.clone(),
            description: spec.description.clone(),
            parameters: spec.parameters.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use uuid::Uuid;

    #[test]
    fn message_response_keeps_tool_calls_and_role() {
        let session_id = AgentSessionId::from_uuid(Uuid::nil());
        let call = ToolCall::new("c1", "project_list", json!({"limit": 5})).unwrap();
        let message = AgentMessage::assistant(session_id, "查一下", vec![call]).unwrap();
        let response = AgentMessageResponse::from(&message);
        assert_eq!(response.role, AgentRole::Assistant);
        assert_eq!(response.tool_calls[0].name, "project_list");
        assert_eq!(response.tool_calls[0].arguments["limit"], 5);

        let json = serde_json::to_value(&response).unwrap();
        assert_eq!(json["role"], "assistant");
        assert_eq!(json["tool_calls"][0]["arguments"]["limit"], 5);
    }

    #[test]
    fn session_response_serializes_optional_project() {
        let session =
            AgentSession::new(AgentSessionId::from_uuid(Uuid::nil()), None, None).unwrap();
        let json = serde_json::to_value(AgentSessionResponse::from(&session)).unwrap();
        assert_eq!(json["project_id"], serde_json::Value::Null);
        assert_eq!(json["title"], "新对话");
    }
}
