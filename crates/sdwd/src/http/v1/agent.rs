use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;

use sdw_contract::dto::{
    AgentCancelResponse, AgentChatRequest, AgentChatResponse, AgentExecuteRequest,
    AgentExecuteResponse, AgentMessageResponse, AgentSessionDetailResponse, AgentSessionResponse,
    AgentToolResponse, AgentUserAskAnswerRequest, AgentUserAskAnswerResponse,
    AgentUserAskOptionResponse, AgentUserAskResponse, CreateAgentSessionRequest,
    ListAgentMessagesQuery, ListAgentSessionsQuery, ToolAskResponse, ToolDecisionRequest,
    ToolDecisionResponse, UpdateAgentSessionRequest,
};
use sdw_contract::envelope::{Data, List};
use sdw_domain::ids::AgentSessionId;

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, ApiQuery, IdPath, ReqId};
use crate::state::AppState;

const MESSAGE_PAGE: usize = 200;

pub async fn list_sessions(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<ListAgentSessionsQuery>,
    req: ReqId,
) -> Result<Json<List<AgentSessionResponse>>, HttpError> {
    let page = state
        .agent
        .list_sessions(
            query.project_id,
            query.page().limit() as usize,
            query.page().cursor(),
        )
        .map_err(|e| from_app(e, &req.0))?;
    let items = page
        .items
        .into_iter()
        .map(AgentSessionResponse::from)
        .collect();
    Ok(Json(
        List::new(items, page.next_cursor).with_request_id(req.0),
    ))
}

pub async fn create_session(
    State(state): State<Arc<AppState>>,
    req: ReqId,
    ApiJson(body): ApiJson<CreateAgentSessionRequest>,
) -> Result<(StatusCode, Json<Data<AgentSessionResponse>>), HttpError> {
    let session = state
        .agent
        .create_session(sdw_app::agent::NewAgentSession {
            project_id: body.project_id,
            title: body.title,
        })
        .map_err(|e| from_app(e, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            AgentSessionResponse::from(session),
            req.0,
        )),
    ))
}

pub async fn update_session(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AgentSessionId>,
    req: ReqId,
    ApiJson(body): ApiJson<UpdateAgentSessionRequest>,
) -> Result<Json<Data<AgentSessionResponse>>, HttpError> {
    let session = state
        .agent
        .update_session(id, body.title.as_deref())
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        AgentSessionResponse::from(session),
        req.0,
    )))
}

pub async fn get_session(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AgentSessionId>,
    req: ReqId,
) -> Result<Json<Data<AgentSessionDetailResponse>>, HttpError> {
    let session = state
        .agent
        .get_session(id)
        .map_err(|e| from_app(e, &req.0))?;
    let messages = state
        .agent
        .messages(id, MESSAGE_PAGE)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        AgentSessionDetailResponse {
            session: AgentSessionResponse::from(session),
            messages: messages.iter().map(AgentMessageResponse::from).collect(),
        },
        req.0,
    )))
}

pub async fn delete_session(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AgentSessionId>,
    req: ReqId,
) -> Result<StatusCode, HttpError> {
    state
        .agent
        .delete_session(id)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn messages(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AgentSessionId>,
    ApiQuery(query): ApiQuery<ListAgentMessagesQuery>,
    req: ReqId,
) -> Result<Json<List<AgentMessageResponse>>, HttpError> {
    let limit = query.limit.unwrap_or(MESSAGE_PAGE as u32) as usize;
    let messages = state
        .agent
        .messages(id, limit)
        .map_err(|e| from_app(e, &req.0))?;
    let items = messages.iter().map(AgentMessageResponse::from).collect();
    Ok(Json(List::new(items, None).with_request_id(req.0)))
}

pub async fn chat(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AgentSessionId>,
    req: ReqId,
    ApiJson(body): ApiJson<AgentChatRequest>,
) -> Result<Json<Data<AgentChatResponse>>, HttpError> {
    let outcome = state
        .agent
        .chat(id, &body.content)
        .await
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        AgentChatResponse {
            session: AgentSessionResponse::from(outcome.session),
            messages: outcome
                .messages
                .iter()
                .map(AgentMessageResponse::from)
                .collect(),
        },
        req.0,
    )))
}

pub async fn cancel_chat(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AgentSessionId>,
    req: ReqId,
) -> Json<Data<AgentCancelResponse>> {
    let accepted = state.agent.cancel_chat(id);
    Json(Data::with_request_id(
        AgentCancelResponse { accepted },
        req.0,
    ))
}

pub async fn execute_code_block(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<AgentSessionId>,
    req: ReqId,
    ApiJson(body): ApiJson<AgentExecuteRequest>,
) -> Result<Json<Data<AgentExecuteResponse>>, HttpError> {
    let result = state
        .agent
        .execute_code_block(id, &body.language, &body.code)
        .map_err(|error| from_app(error, &req.0))?;
    Ok(Json(Data::with_request_id(
        AgentExecuteResponse {
            language: body.language.trim().to_ascii_lowercase(),
            result,
        },
        req.0,
    )))
}

pub async fn tool_approvals_pending(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Json<List<ToolAskResponse>> {
    let items = state
        .agent
        .pending_tool_approval()
        .await
        .into_iter()
        .map(|ask| ToolAskResponse {
            id: ask.id,
            session_id: ask.session_id,
            project_id: ask.project_id,
            tool: ask.tool,
            arguments: ask.arguments,
            created_at: ask.created_at,
        })
        .collect();
    Json(List::new(items, None).with_request_id(req.0))
}

pub async fn decide_tool_approval(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<String>,
    req: ReqId,
    ApiJson(body): ApiJson<ToolDecisionRequest>,
) -> Json<Data<ToolDecisionResponse>> {
    let accepted = state.agent.answer_tool_approval(&id, body.decision).await;
    Json(Data::with_request_id(
        ToolDecisionResponse { accepted },
        req.0,
    ))
}

pub async fn user_asks_pending(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Json<List<AgentUserAskResponse>> {
    let items = state
        .agent
        .pending_user_asks()
        .await
        .into_iter()
        .map(|ask| AgentUserAskResponse {
            id: ask.id,
            session_id: ask.session_id,
            project_id: ask.project_id,
            kind: ask.kind,
            question: ask.question,
            detail: ask.detail,
            options: ask
                .options
                .into_iter()
                .map(|option| AgentUserAskOptionResponse {
                    value: option.value,
                    label: option.label,
                    description: option.description,
                    group: option.group,
                    preview_url: option.preview_url,
                })
                .collect(),
            multiple: ask.multiple,
            allow_cancel: ask.allow_cancel,
            created_at: ask.created_at,
        })
        .collect();
    Json(List::new(items, None).with_request_id(req.0))
}

pub async fn answer_user_ask(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<String>,
    req: ReqId,
    ApiJson(body): ApiJson<AgentUserAskAnswerRequest>,
) -> Result<Json<Data<AgentUserAskAnswerResponse>>, HttpError> {
    let accepted = state
        .agent
        .answer_user_ask(
            &id,
            sdw_app::ports::UserAskAnswer {
                selected: body.selected,
                cancelled: body.cancelled,
            },
        )
        .await
        .map_err(|error| from_app(error, &req.0))?;
    Ok(Json(Data::with_request_id(
        AgentUserAskAnswerResponse { accepted },
        req.0,
    )))
}

pub async fn tools(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Result<Json<List<AgentToolResponse>>, HttpError> {
    let items = state
        .agent
        .tool_specs()
        .iter()
        .map(AgentToolResponse::from)
        .collect();
    Ok(Json(List::new(items, None).with_request_id(req.0)))
}
