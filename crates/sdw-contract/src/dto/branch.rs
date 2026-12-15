use serde::{Deserialize, Serialize};

use sdw_domain::branch::Branch;
use sdw_domain::ids::{AssetId, BranchId, ProjectId};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BranchResponse {
    pub id: BranchId,
    pub project_id: ProjectId,
    pub name: String,
    pub is_current: bool,
    #[serde(default)]
    pub parent_branch_id: Option<BranchId>,
    #[serde(default)]
    pub color: Option<String>,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

impl From<&Branch> for BranchResponse {
    fn from(branch: &Branch) -> Self {
        Self {
            id: branch.id,
            project_id: branch.project_id,
            name: branch.name.clone(),
            is_current: branch.is_current,
            parent_branch_id: branch.parent_branch_id,
            color: branch.color.clone(),
            revision: branch.revision,
            created_at: branch.created_at,
            updated_at: branch.updated_at,
        }
    }
}

impl From<Branch> for BranchResponse {
    fn from(branch: Branch) -> Self {
        BranchResponse::from(&branch)
    }
}

/// 素材库的分支范围：当前分支用过的素材，以及只在其它分支用过的素材。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BranchAssetsResponse {
    pub branch_id: BranchId,
    pub current: Vec<AssetId>,
    pub others: Vec<AssetId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CreateBranchRequest {
    pub name: String,
    #[serde(default)]
    pub parent_branch_id: Option<BranchId>,
    #[serde(default)]
    pub color: Option<String>,
    /// 默认复制父/当前分支的时间轴；显式 false 则从空时间轴开始。
    #[serde(default)]
    pub copy_timeline: Option<bool>,
}

impl CreateBranchRequest {
    pub fn copy_timeline(&self) -> bool {
        self.copy_timeline.unwrap_or(true)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SetCurrentBranchRequest {
    pub branch_id: BranchId,
}

/// 时间轴/导出接口的可选分支查询参数。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct BranchQuery {
    #[serde(default)]
    pub branch_id: Option<BranchId>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn create_branch_defaults_to_copying_timeline() {
        let request: CreateBranchRequest = serde_json::from_str(r#"{"name":"alt"}"#).unwrap();
        assert!(request.copy_timeline());
        let request: CreateBranchRequest =
            serde_json::from_str(r#"{"name":"alt","copy_timeline":false}"#).unwrap();
        assert!(!request.copy_timeline());
    }

    #[test]
    fn branch_response_is_flat_and_ids_are_strings_on_wire() {
        let project = ProjectId::from_uuid(Uuid::nil());
        let branch = Branch::main(project).unwrap();
        let json = serde_json::to_value(BranchResponse::from(branch)).unwrap();
        assert_eq!(json["project_id"], Uuid::nil().to_string());
        assert_eq!(json["name"], "main");
        assert_eq!(json["is_current"], true);
        assert!(json["parent_branch_id"].is_null());
    }
}
