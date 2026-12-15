use std::sync::Arc;

use axum::extract::State;
use axum::Json;

use sdw_contract::dto::{CompilePromptRequest, PromptPlanResponse};
use sdw_contract::envelope::Data;
use sdw_domain::prompt::PromptCharacter;

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, ReqId};
use crate::state::AppState;

pub async fn compile(
    State(state): State<Arc<AppState>>,
    req: ReqId,
    ApiJson(mut body): ApiJson<CompilePromptRequest>,
) -> Result<Json<Data<PromptPlanResponse>>, HttpError> {
    if !body.character_ids.is_empty() {
        let project_id = body.project_id.ok_or_else(|| {
            HttpError::validation("使用 character_ids 时必须提供 project_id")
                .with_request_id(&req.0)
        })?;
        for id in &body.character_ids {
            let card = state.characters.get(*id).map_err(|e| from_app(e, &req.0))?;
            if card.project_id != project_id {
                return Err(HttpError::validation("角色卡不属于该工程").with_request_id(&req.0));
            }
            if !body.characters.iter().any(|item| item.name == card.name) {
                body.characters.push(PromptCharacter {
                    name: card.name,
                    appearance: card.appearance,
                    wardrobe: card.wardrobe,
                    consistency: card.consistency,
                });
            }
        }
    }
    if let Some(id) = body.style_id.as_deref() {
        let card = state.styles.get(id).ok_or_else(|| {
            HttpError::validation(format!("风格卡 {id} 不存在")).with_request_id(&req.0)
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
    let plan = state
        .prompts
        .compile(&body.into())
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        PromptPlanResponse::from(plan),
        req.0,
    )))
}
