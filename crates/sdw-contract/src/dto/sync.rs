use serde::{Deserialize, Serialize};

use sdw_domain::ids::{JobId, ProjectId};
use sdw_domain::job::{JobKind, JobState};

/// 客户端冷启动/重连快照：一次拿到事件位置、计数和活动作业。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SyncSnapshotResponse {
    pub epoch: String,
    pub seq: u64,
    pub server: SyncServerInfo,
    pub counts: SyncCounts,
    pub active_jobs: Vec<SyncActiveJob>,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SyncServerInfo {
    pub version: String,
    pub schema_version: i64,
    pub uptime_ms: u64,
    pub started_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SyncCounts {
    pub projects: usize,
    pub assets: u64,
    pub jobs: SyncJobCounts,
    /// 等待用户确认的花费请求。
    pub pending_costs: usize,
    /// 等待用户确认的 Agent 工具调用。
    pub pending_tool_approvals: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SyncJobCounts {
    pub queued: usize,
    pub running: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub cancelled: usize,
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SyncActiveJob {
    pub id: JobId,
    pub project_id: ProjectId,
    pub kind: JobKind,
    pub state: JobState,
    pub attempt: u32,
    pub created_at: i64,
}
