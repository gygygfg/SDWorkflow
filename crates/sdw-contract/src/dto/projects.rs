use sdw_domain::ids::ProjectId;
use sdw_domain::project::{Project, ProjectCreative, ProjectStatus};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CreateProjectRequest {
    pub name: String,
    /// 留空时由桌面端保存到 `$SDW_HOME/projects/<工程 ID>`。
    #[serde(default)]
    pub root_path: Option<String>,
    #[serde(default)]
    pub creative: ProjectCreative,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct UpdateProjectRequest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub status: Option<ProjectStatus>,
    #[serde(default)]
    pub creative: Option<ProjectCreative>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ProjectResponse {
    pub id: ProjectId,
    pub name: String,
    pub status: ProjectStatus,
    pub root_path: String,
    pub creative: ProjectCreative,
    pub revision: u64,
    pub created_at: i64,
    pub updated_at: i64,
}

impl From<&Project> for ProjectResponse {
    fn from(p: &Project) -> Self {
        Self {
            id: p.id,
            name: p.name.clone(),
            status: p.status,
            root_path: p.root_path.clone(),
            creative: p.creative.clone(),
            revision: p.revision,
            created_at: p.created_at,
            updated_at: p.updated_at,
        }
    }
}

impl From<Project> for ProjectResponse {
    fn from(p: Project) -> Self {
        ProjectResponse::from(&p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdw_domain::ids::ProjectId;
    use uuid::Uuid;

    #[test]
    fn response_is_flat_and_id_is_string_on_wire() {
        let p = Project::new(ProjectId::from_uuid(Uuid::nil()), "工程", "/tmp/p").unwrap();
        let json = serde_json::to_value(ProjectResponse::from(&p)).unwrap();
        assert_eq!(json["id"], Uuid::nil().to_string());
        assert_eq!(json["status"], "active");
        assert!(json.get("root_path").is_some());
    }

    #[test]
    fn create_request_allows_default_data_directory() {
        let ok: CreateProjectRequest =
            serde_json::from_str(r#"{"name":"a","root_path":"/tmp/a"}"#).unwrap();
        assert_eq!(ok.name, "a");
        assert_eq!(ok.root_path.as_deref(), Some("/tmp/a"));
        assert!(ok.creative.is_empty());
        let defaulted: CreateProjectRequest = serde_json::from_str(r#"{"name":"a"}"#).unwrap();
        assert!(defaulted.root_path.is_none());
    }
}
