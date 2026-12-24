use serde::{Deserialize, Serialize};

use sdw_domain::review::{ReviewAction, ReviewNote};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ReviewRequest {
    pub action: ReviewAction,
    #[serde(default)]
    pub note: String,
    /// 修改素材时提交的详细生成参数；留空沿用原素材参数。
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    pub parameters: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ReviewNoteResponse {
    pub action: ReviewAction,
    pub note: String,
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    pub parameters: Option<serde_json::Value>,
    pub created_at: i64,
}

impl From<&ReviewNote> for ReviewNoteResponse {
    fn from(note: &ReviewNote) -> Self {
        Self {
            action: note.action,
            note: note.note.clone(),
            parameters: note.parameters.clone(),
            created_at: note.created_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BatchReviewRequest {
    /// 1–100 个不重复素材。
    pub asset_ids: Vec<sdw_domain::ids::AssetId>,
    pub action: ReviewAction,
    #[serde(default)]
    pub note: String,
    /// 批量修改时应用到每个素材的详细生成参数。
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    pub parameters: Option<serde_json::Value>,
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
