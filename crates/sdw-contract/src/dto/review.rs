use serde::{Deserialize, Serialize};

use sdw_domain::review::{ReviewAction, ReviewNote};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ReviewRequest {
    pub action: ReviewAction,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ReviewNoteResponse {
    pub action: ReviewAction,
    pub note: String,
    pub created_at: i64,
}

impl From<&ReviewNote> for ReviewNoteResponse {
    fn from(note: &ReviewNote) -> Self {
        Self {
            action: note.action,
            note: note.note.clone(),
            created_at: note.created_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BatchReviewRequest {
    /// 1–100 个不重复素材。
    pub asset_ids: Vec<sdw_domain::ids::AssetId>,
    pub action: ReviewAction,
    #[serde(default)]
    pub note: String,
    /// 传了就校验素材都属于该工程。
    #[serde(default)]
    pub project_id: Option<sdw_domain::ids::ProjectId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BatchReviewItemResponse {
    pub asset_id: sdw_domain::ids::AssetId,
    pub ok: bool,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BatchReviewResponse {
    pub items: Vec<BatchReviewItemResponse>,
    pub ok_count: usize,
    pub failed_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ReviewSummaryResponse {
    pub pending: usize,
    pub approved: usize,
    pub rejected: usize,
    pub rework: usize,
    pub total: usize,
}
