//! 卡片修改后的缩略图自动重绘：只入队标准图片作业，实际云端调用仍走花费确认。

use serde_json::json;

use sdw_app::character;
use sdw_app::job::NewJob;
use sdw_app::style_assets;
use sdw_app::styles::StyleCard;
use sdw_domain::character::CharacterCard;
use sdw_domain::ids::ProjectId;
use sdw_domain::job::JobKind;

use crate::state::AppState;
use sdw_app::error::AppError;

pub fn style_has_thumbnail(state: &AppState, card: &StyleCard) -> bool {
    card.thumbnail_asset_id.is_some()
        || style_assets::frame_path(state.styles.assets(), &state.home, card).is_some()
}

pub fn character_has_thumbnail(card: &CharacterCard) -> bool {
    card.thumbnail_asset_id.is_some()
        || !card.turnaround_asset_ids.is_empty()
        || !card.ref_asset_ids.is_empty()
}

pub fn request_style_redraw(
    state: &AppState,
    card: &StyleCard,
    fallback_project: Option<ProjectId>,
) -> Result<bool, AppError> {
    if !style_has_thumbnail(state, card) {
        return Ok(false);
    }
    let Some(project_id) = card.project_id.or(fallback_project) else {
        return Ok(false);
    };
    if state.projects.get(project_id).is_err() {
        return Ok(false);
    }
    let (width, height) = parse_size(style_assets::frame_size(card));
    state.jobs.create(NewJob {
        project_id,
        kind: JobKind::Image,
        input: json!({
            "prompt": style_assets::frame_prompt(card),
            "ai_refine": false,
            "n": 1,
            "width": width,
            "height": height,
            "source": "card-redraw",
            "redraw_card": {
                "kind": "style",
                "id": card.id,
            }
        }),
    })?;
    Ok(true)
}

pub fn request_character_redraw(state: &AppState, card: &CharacterCard) -> Result<bool, AppError> {
    if !character_has_thumbnail(card) {
        return Ok(false);
    }
    let Some(project_id) = card.project_id else {
        return Ok(false);
    };
    if state.projects.get(project_id).is_err() {
        return Ok(false);
    }
    state.jobs.create(NewJob {
        project_id,
        kind: JobKind::Image,
        input: json!({
            "prompt": character::redraw_prompt(card),
            "ai_refine": false,
            "n": 1,
            "width": 1152,
            "height": 2048,
            "source": "card-redraw",
            "redraw_card": {
                "kind": "character",
                "id": card.id.to_string(),
            }
        }),
    })?;
    Ok(true)
}

fn parse_size(raw: &str) -> (u32, u32) {
    let mut parts = raw.split('x');
    let width = parts
        .next()
        .and_then(|value| value.parse().ok())
        .unwrap_or(1024);
    let height = parts
        .next()
        .and_then(|value| value.parse().ok())
        .unwrap_or(1024);
    (width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_style_frame_sizes() {
        assert_eq!(parse_size("2048x1152"), (2048, 1152));
        assert_eq!(parse_size("1152x2048"), (1152, 2048));
        assert_eq!(parse_size("bad"), (1024, 1024));
    }
}
