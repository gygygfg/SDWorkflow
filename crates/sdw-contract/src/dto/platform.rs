//! 平台登录 / 发布 / 作品指标 DTO。
//!
//! 未登录、未同步时返回空列表 + null，不返回占位作品或编造指标。

use serde::{Deserialize, Serialize};

use sdw_domain::ids::{AssetId, ProjectId};
use sdw_domain::platform::{
    AccountStatus, LoginStatus, PlatformWork, PublishRecord, PublishStatus, WorkMetrics,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PlatformAccountResponse {
    pub platform: String,
    pub display_name: String,
    pub profile_dir: String,
    pub cookie_count: i64,
    pub last_login_at: Option<i64>,
    pub status: AccountStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PlatformResponse {
    pub id: String,
    pub label: String,
    pub login_methods: Vec<String>,
    pub login_url: String,
    pub data_url: String,
    pub publish_url: String,
    pub publish_enabled: bool,
    /// true = 没有对真实账号验收；界面必须显示灰标。
    pub unverified: bool,
    /// 配置来源，便于排查“数据从哪来”。
    pub data_source: String,
    pub connected: bool,
    pub account: Option<PlatformAccountResponse>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PlatformsResponse {
    pub platforms: Vec<PlatformResponse>,
    /// 整个平台目录是否对真实账号验收过（当前为 false）。
    pub verified: bool,
    pub config_source: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PlatformLoginRequest {
    /// 登录脚本写入这个工程的 Agent 工作区；旧客户端省略时仍按平台 profile 登录。
    #[serde(default)]
    pub project_id: Option<ProjectId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct LoginStartResponse {
    pub session_id: String,
    pub status: LoginStatus,
    pub login_url: String,
    pub headed: bool,
    pub reused: bool,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct LoginStatusResponse {
    pub session_id: String,
    pub platform: String,
    pub status: LoginStatus,
    pub started_at: i64,
    pub expires_at: i64,
    pub account_id: Option<String>,
    pub message: String,
    pub url: String,
    pub cookie_count: i64,
    pub matched_cookies: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PublishRequest {
    pub asset_id: AssetId,
    pub title: String,
    #[serde(default)]
    pub desc: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub cover_asset_id: Option<AssetId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PublishRecordResponse {
    pub id: String,
    pub platform: String,
    pub asset_id: AssetId,
    pub title: String,
    pub desc: String,
    pub tags: Vec<String>,
    pub status: PublishStatus,
    pub remote_id: Option<String>,
    pub url: Option<String>,
    pub error: Option<String>,
    pub job_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl From<PublishRecord> for PublishRecordResponse {
    fn from(record: PublishRecord) -> Self {
        Self {
            id: record.id.to_string(),
            platform: record.platform,
            asset_id: record.asset_id,
            title: record.title,
            desc: record.desc,
            tags: record.tags,
            status: record.status,
            remote_id: record.remote_id,
            url: record.url,
            error: record.error,
            job_id: record.job_id,
            created_at: record.created_at,
            updated_at: record.updated_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PublishStartResponse {
    pub job_id: String,
    pub record: PublishRecordResponse,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PlatformWorkResponse {
    pub id: String,
    pub platform: String,
    pub platform_work_id: String,
    pub title: String,
    pub cover_url: String,
    pub url: String,
    pub published_at: Option<i64>,
    pub metrics: WorkMetrics,
    pub synced_at: i64,
}

impl From<PlatformWork> for PlatformWorkResponse {
    fn from(work: PlatformWork) -> Self {
        Self {
            id: work.id.to_string(),
            platform: work.platform,
            platform_work_id: work.platform_work_id,
            title: work.title,
            cover_url: work.cover_url,
            url: work.url,
            published_at: work.published_at,
            metrics: work.metrics,
            synced_at: work.synced_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PlatformWorksResponse {
    pub works: Vec<PlatformWorkResponse>,
    /// 没同步过就是 null；同步成功但确实没有作品时是时间戳 + 空数组。
    pub last_synced_at: Option<i64>,
    pub unverified: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PlatformSyncResponse {
    pub works: Vec<PlatformWorkResponse>,
    pub last_synced_at: Option<i64>,
    pub source: String,
    pub note: String,
    pub response_count: usize,
    pub unverified: bool,
}
