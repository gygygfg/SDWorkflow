use serde::{Deserialize, Serialize};

use sdw_domain::ids::{BranchId, ProjectId};
use sdw_domain::timeline::TimelineDoc;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct TimelineResponse {
    pub project_id: ProjectId,
    pub branch_id: BranchId,
    pub doc: TimelineDoc,
    pub revision: u64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ApplyAsrRequest {
    pub expected_revision: u64,
    /// `replace`（默认）或 `append`。
    #[serde(default)]
    pub mode: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SaveTimelineRequest {
    pub doc: TimelineDoc,
    pub expected_revision: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn timeline_response_embeds_doc() {
        let v = TimelineResponse {
            project_id: ProjectId::from_uuid(Uuid::nil()),
            branch_id: BranchId::from_uuid(Uuid::nil()),
            doc: TimelineDoc::empty(),
            revision: 3,
            updated_at: 1,
        };
        let json = serde_json::to_value(v).unwrap();
        assert_eq!(json["doc"]["fps"], 30);
        assert_eq!(json["revision"], 3);
        assert_eq!(json["branch_id"], Uuid::nil().to_string());
        assert_eq!(json["doc"]["tracks"][0]["kind"], "video");
    }

    #[test]
    fn save_request_requires_expected_revision() {
        let json = serde_json::json!({"doc": {"fps":30,"width":1920,"height":1080,"tracks":[]}});
        assert!(serde_json::from_value::<SaveTimelineRequest>(json).is_err());
    }
}
