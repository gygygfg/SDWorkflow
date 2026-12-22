use serde::{Deserialize, Serialize};

use sdw_domain::ids::{ProjectId, WorkflowId, WorkflowRunId};
use sdw_domain::library::ResourceScope;
use sdw_domain::workflow::{Workflow, WorkflowDoc, WorkflowRun, WorkflowRunState};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CreateWorkflowRequest {
    pub name: String,
    pub doc: WorkflowDoc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CreateLibraryWorkflowRequest {
    #[serde(default)]
    pub scope: ResourceScope,
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    pub name: String,
    pub doc: WorkflowDoc,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ListWorkflowsQuery {
    #[serde(default)]
    pub scope: Option<ResourceScope>,
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub cursor: Option<String>,
}

impl ListWorkflowsQuery {
    pub fn page(&self) -> crate::pagination::PageQuery {
        crate::pagination::PageQuery {
            limit: self.limit,
            cursor: self.cursor.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct UpdateWorkflowRequest {
    pub expected_revision: i64,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub doc: Option<WorkflowDoc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct WorkflowResponse {
    pub id: WorkflowId,
    pub scope: ResourceScope,
    pub project_id: Option<ProjectId>,
    pub name: String,
    pub doc: WorkflowDoc,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub builtin: bool,
    pub readonly: bool,
}

impl From<Workflow> for WorkflowResponse {
    fn from(workflow: Workflow) -> Self {
        Self::from_with_builtin(workflow, false)
    }
}

impl WorkflowResponse {
    pub fn from_with_builtin(workflow: Workflow, builtin: bool) -> Self {
        Self {
            id: workflow.id,
            scope: workflow.scope,
            project_id: workflow.project_id,
            name: workflow.name,
            doc: workflow.doc,
            revision: workflow.revision,
            created_at: workflow.created_at,
            updated_at: workflow.updated_at,
            builtin,
            readonly: builtin,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
pub struct StartWorkflowRunRequest {
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    #[serde(default)]
    #[schema(value_type = Object)]
    pub input: serde_json::Value,
}

impl StartWorkflowRunRequest {
    pub fn input(&self) -> serde_json::Value {
        if self.input.is_null() {
            serde_json::json!({})
        } else {
            self.input.clone()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct WorkflowRunResponse {
    pub id: WorkflowRunId,
    pub workflow_id: WorkflowId,
    pub project_id: ProjectId,
    pub state: WorkflowRunState,
    #[schema(value_type = Object)]
    pub input: serde_json::Value,
    #[schema(value_type = Object)]
    pub output: serde_json::Value,
    pub error: Option<String>,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
}

impl From<WorkflowRun> for WorkflowRunResponse {
    fn from(run: WorkflowRun) -> Self {
        Self {
            id: run.id,
            workflow_id: run.workflow_id,
            project_id: run.project_id,
            state: run.state,
            input: run.input,
            output: run.output,
            error: run.error,
            created_at: run.created_at,
            started_at: run.started_at,
            finished_at: run.finished_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_request_defaults_to_empty_object() {
        let request: StartWorkflowRunRequest =
            serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(request.input(), serde_json::json!({}));
        let request: StartWorkflowRunRequest =
            serde_json::from_value(serde_json::json!({"input": {"topic": "猫"}})).unwrap();
        assert_eq!(request.input()["topic"], "猫");
    }

    #[test]
    fn update_request_keeps_optional_fields() {
        let request: UpdateWorkflowRequest = serde_json::from_value(serde_json::json!({
            "expected_revision": 2
        }))
        .unwrap();
        assert_eq!(request.expected_revision, 2);
        assert!(request.name.is_none());
        assert!(request.doc.is_none());
    }
}

/// 导出的工作流包（可直接再导入）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct WorkflowExportBundle {
    pub schema_version: u64,
    pub name: String,
    pub doc: WorkflowDoc,
    pub source: WorkflowExportSource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct WorkflowExportSource {
    pub workflow_id: WorkflowId,
    pub project_id: Option<ProjectId>,
    pub revision: i64,
    pub exported_at: i64,
}

/// 导入的工作流；`name` 留空时自动编号。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct WorkflowImportItem {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "serde_json::Value::is_null")]
    #[schema(value_type = Object)]
    pub doc: serde_json::Value,
}

/// 导入请求：既能直接发导出包（`name` + `doc`），也能发 `items` 批量。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
pub struct WorkflowImportRequest {
    #[serde(default)]
    pub schema_version: Option<u64>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    #[schema(value_type = Object)]
    pub doc: Option<serde_json::Value>,
    #[serde(default)]
    pub items: Vec<WorkflowImportItem>,
    /// 来源说明，只回显不落库。
    #[serde(default)]
    pub source_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct WorkflowImportSkipResponse {
    pub index: usize,
    pub name: String,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct WorkflowImportResponse {
    pub imported: Vec<WorkflowResponse>,
    pub skipped: Vec<WorkflowImportSkipResponse>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_ref: Option<String>,
}

/// 内置 ComfyUI 工作流摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ComfyWorkflowSummaryResponse {
    pub id: String,
    pub size_bytes: usize,
    /// `file` = 运行时目录；`embedded` = 编译期内置。
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ComfyWorkflowListResponse {
    pub workflows: Vec<ComfyWorkflowSummaryResponse>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ComfyWorkflowResponse {
    pub id: String,
    pub source: String,
    #[schema(value_type = Object)]
    pub workflow: serde_json::Value,
}
