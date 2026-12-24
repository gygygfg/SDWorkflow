use sdw_domain::ids::{JobId, ProjectId};
use sdw_domain::job::{Job, JobKind, JobState};
use serde::{Deserialize, Serialize};

use crate::pagination::PageQuery;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CreateJobRequest {
    pub project_id: ProjectId,
    pub kind: JobKind,
    #[serde(default)]
    #[schema(value_type = Object)]
    pub input: serde_json::Value,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ListJobsQuery {
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub cursor: Option<String>,
}

impl ListJobsQuery {
    pub fn page(&self) -> PageQuery {
        PageQuery {
            limit: self.limit,
            cursor: self.cursor.clone(),
        }
    }
}

/// 删除作业记录必须显式二次确认；运行中的作业要先取消。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct DeleteJobQuery {
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct JobResponse {
    pub id: JobId,
    pub project_id: ProjectId,
    pub kind: JobKind,
    pub state: JobState,
    #[schema(value_type = Object)]
    pub input: serde_json::Value,
    #[schema(value_type = Option<Object>)]
    pub output: Option<serde_json::Value>,
    pub error: Option<String>,
    pub attempt: u32,
    pub created_at: i64,
    pub updated_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
}

impl From<&Job> for JobResponse {
    fn from(j: &Job) -> Self {
        Self {
            id: j.id,
            project_id: j.project_id,
            kind: j.kind,
            state: j.state,
            input: j.input.clone(),
            output: j.output.clone(),
            error: j.error.clone(),
            attempt: j.attempt,
            created_at: j.created_at,
            updated_at: j.updated_at,
            started_at: j.started_at,
            finished_at: j.finished_at,
        }
    }
}

impl From<Job> for JobResponse {
    fn from(j: Job) -> Self {
        JobResponse::from(&j)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CompleteJobRequest {
    #[serde(default)]
    #[schema(value_type = Object)]
    pub output: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct FailJobRequest {
    pub error: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct RetryJobRequest {
    /// 修改后的完整输入；留空时沿用原失败作业的输入。
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    pub input: Option<serde_json::Value>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use uuid::Uuid;

    #[test]
    fn job_response_keeps_input_and_state() {
        let j = Job::new(
            JobId::from_uuid(Uuid::nil()),
            ProjectId::from_uuid(Uuid::nil()),
            JobKind::Image,
            json!({"prompt": "cat"}),
        )
        .unwrap();
        let json = serde_json::to_value(JobResponse::from(&j)).unwrap();
        assert_eq!(json["state"], "queued");
        assert_eq!(json["kind"], "image");
        assert_eq!(json["input"]["prompt"], "cat");
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BatchCancelJobsRequest {
    /// 1–100 个不重复作业。
    pub job_ids: Vec<JobId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BatchCancelJobItemResponse {
    pub job_id: JobId,
    pub ok: bool,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BatchCancelJobsResponse {
    pub items: Vec<BatchCancelJobItemResponse>,
    pub ok_count: usize,
    pub failed_count: usize,
}
