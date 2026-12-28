use std::sync::Arc;

use axum::extract::State;
use axum::Json;

use sdw_app::error::AppError;
use sdw_app::prompt::{project_context_for_refine, MAX_PROMPT_REFINE_ROUNDS};
use sdw_contract::dto::{
    CompilePromptRequest, PromptPlanResponse, PromptRefineResponse, PromptRefineRoundResponse,
    RefinePromptRequest,
};
use sdw_contract::envelope::Data;
use sdw_domain::ids::ProjectId;
use sdw_domain::prompt::{PromptCharacter, PromptRequest};
use sdw_domain::DomainError;

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, ReqId};
use crate::state::AppState;

pub async fn compile(
    State(state): State<Arc<AppState>>,
    req: ReqId,
    ApiJson(body): ApiJson<CompilePromptRequest>,
) -> Result<Json<Data<PromptPlanResponse>>, HttpError> {
    let request = prepare_request(&state, body).map_err(|e| from_app(e, &req.0))?;
    let plan = state
        .prompts
        .compile(&request)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        PromptPlanResponse::from(plan),
        req.0,
    )))
}

pub async fn refine(
    State(state): State<Arc<AppState>>,
    req: ReqId,
    ApiJson(body): ApiJson<RefinePromptRequest>,
) -> Result<Json<Data<PromptRefineResponse>>, HttpError> {
    let project_id = body.request.project_id.ok_or_else(|| {
        HttpError::validation("AI 细化提示词需要先选择工程").with_request_id(&req.0)
    })?;
    let request = prepare_request(&state, body.request).map_err(|e| from_app(e, &req.0))?;
    let creative = request.project.clone();
    let plan = state
        .prompts
        .compile(&request)
        .map_err(|e| from_app(e, &req.0))?;
    let context = creative
        .as_ref()
        .map(project_context_for_refine)
        .filter(|text| !text.trim().is_empty());
    let rounds = body.rounds.min(MAX_PROMPT_REFINE_ROUNDS);
    let outcome = state
        .prompt_refiner
        .refine(
            project_id,
            &plan.positive,
            context.as_deref(),
            rounds,
            &format!("prompt_refine:{project_id}"),
        )
        .await
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        PromptRefineResponse {
            plan: PromptPlanResponse::from(&plan),
            prompt: outcome.prompt,
            rounds: outcome
                .rounds
                .into_iter()
                .map(|round| PromptRefineRoundResponse {
                    round: round.round,
                    focus: round.focus,
                    output: round.output,
                })
                .collect(),
            model: outcome.model,
            prompt_tokens: outcome.usage.prompt_tokens,
            completion_tokens: outcome.usage.completion_tokens,
        },
        req.0,
    )))
}

fn prepare_request(
    state: &AppState,
    mut body: CompilePromptRequest,
) -> Result<PromptRequest, AppError> {
    body.style_id = body
        .style_id
        .take()
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty());
    let mut project_creative = None;
    if let Some(project_id) = body.project_id {
        let project = state.projects.get(project_id)?;
        let creative = project.creative;
        if body.style_id.is_none() && !creative.visual_style_id.trim().is_empty() {
            body.style_id = Some(creative.visual_style_id.trim().to_string());
        }
        for id in &creative.character_ids {
            if !body.character_ids.contains(id) {
                body.character_ids.push(*id);
            }
        }
        if body.aspect_ratio.trim().is_empty() && !creative.aspect_ratio.trim().is_empty() {
            body.aspect_ratio = creative.aspect_ratio.trim().to_string();
        }
        project_creative = Some(creative);
    }
    if !body.character_ids.is_empty() {
        let project_id: ProjectId = body.project_id.ok_or_else(|| {
            AppError::Domain(DomainError::validation(
                "使用 character_ids 时必须提供 project_id",
            ))
        })?;
        for id in &body.character_ids {
            let card = state.characters.get(*id)?;
            if let Some(card_project) = card.project_id {
                if card_project != project_id {
                    return Err(AppError::Domain(DomainError::validation(
                        "角色卡不属于该工程",
                    )));
                }
            }
            if !body.characters.iter().any(|item| item.name == card.name) {
                body.characters.push(PromptCharacter {
                    name: card.name,
                    appearance: card.appearance,
                    wardrobe: card.wardrobe,
                    consistency: card.consistency,
                    negative: card.negative,
                    reference_labels: Vec::new(),
                    turnaround_asset_ids: card.turnaround_asset_ids,
                });
            }
        }
    }
    if let Some(id) = body.style_id.as_deref() {
        let (card, _) = state.cards.get_style(id)?.ok_or_else(|| {
            AppError::Domain(DomainError::validation(format!("风格卡 {id} 不存在")))
        })?;
        let prompt = if !card.image_prompt.trim().is_empty() {
            card.image_prompt.trim()
        } else {
            card.video_prompt.trim()
        };
        if !prompt.is_empty() {
            body.style = if body.style.trim().is_empty() {
                prompt.to_string()
            } else {
                format!("{}；{}", body.style.trim(), prompt)
            };
        }
        if !card.negative.trim().is_empty() {
            body.negative.push(card.negative.clone());
        }
    }
    let mut request: PromptRequest = body.into();
    request.project = project_creative;
    Ok(request)
}
