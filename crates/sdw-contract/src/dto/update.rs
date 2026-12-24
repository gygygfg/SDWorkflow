use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// 当前更新状态。`configured=false` 表示显式把 `SDW_UPDATE_URL` 设为空。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpdateStatusResponse {
    pub current_version: String,
    pub configured: bool,
    pub available: bool,
    pub latest_version: Option<String>,
    /// 更新清单里的 Android 安装包；手机端可独立选择更新。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mobile: Option<UpdateMobilePackageResponse>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked_at_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpdateMobilePackageResponse {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpdateApplyResponse {
    pub started: bool,
    pub dry_run: bool,
    pub version: String,
    /// 安装包 Authenticode 状态：valid / unsigned / not_checked。
    pub signature: String,
}
