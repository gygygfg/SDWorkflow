//! 素材来源目录 DTO。

use serde::{Deserialize, Serialize};

/// bench 产出的实测分数。没跑过 bench 时整个 `score` 为 null。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SourceScoreResponse {
    pub total: f64,
    pub grade: String,
    pub samples: usize,
    pub p95_ms: u64,
    pub items: usize,
    #[serde(default)]
    pub why: Vec<String>,
    #[serde(default)]
    pub ruler: String,
    #[serde(default)]
    pub checked_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SourceSiteResponse {
    pub id: String,
    pub name: String,
    pub kinds: Vec<String>,
    pub access: String,
    pub homepage: String,
    pub api_docs: Option<String>,
    pub apply_url: Option<String>,
    /// 需要用户自己粘贴的 key 所在环境变量名；绝不返回 key 值。
    pub auth_env: Option<String>,
    pub license: String,
    pub license_url: Option<String>,
    pub commercial_ok: bool,
    pub license_risk: String,
    pub notes: String,
    /// 未实测：不排名，界面只显示灰色标记。
    pub unverified: bool,
    pub rank: Option<usize>,
    pub score: Option<SourceScoreResponse>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SourcesResponse {
    pub sites: Vec<SourceSiteResponse>,
    pub ranked_count: usize,
    pub unverified_count: usize,
}

fn default_limit() -> usize {
    20
}

/// 搜索请求：`q` 必填；`kind` 可选 image/video/audio；`site` 可选单站。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SourceSearchRequest {
    pub q: String,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub site: Option<String>,
    #[serde(default = "default_limit")]
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SourceSearchHitResponse {
    pub site: String,
    pub id: String,
    pub title: String,
    pub kind: String,
    pub page_url: String,
    pub download_url: String,
    pub preview_url: Option<String>,
    pub license: String,
    pub author: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub commercial_ok: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SourceSearchSiteResponse {
    pub site: String,
    /// ok / empty / missing_key / unmapped / unsupported / error
    pub status: String,
    pub reason: Option<String>,
    pub count: usize,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SourceSearchResponse {
    pub results: Vec<SourceSearchHitResponse>,
    pub sites: Vec<SourceSearchSiteResponse>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SourceImportRequest {
    pub project_id: sdw_domain::ids::ProjectId,
    pub hit: SourceSearchHitResponse,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SourceImportResponse {
    pub asset: crate::dto::AssetResponse,
    #[serde(default)]
    pub labels: Vec<crate::dto::AssetLabelResponse>,
}
