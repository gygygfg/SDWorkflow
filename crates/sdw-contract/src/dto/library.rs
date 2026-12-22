//! 资源库通用 DTO：复制到工程、特效模板。

use serde::{Deserialize, Serialize};

use sdw_domain::ids::ProjectId;
use sdw_domain::library::{EffectTemplate, ResourceScope};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CopyResourceRequest {
    pub project_id: ProjectId,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ListResourcesQuery {
    #[serde(default)]
    pub scope: Option<ResourceScope>,
    #[serde(default)]
    pub project_id: Option<ProjectId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct EffectTemplateResponse {
    pub id: String,
    pub name: String,
    pub category: String,
    pub summary: String,
    pub prompt: String,
    pub negative: String,
    pub tags: Vec<String>,
    #[schema(value_type = Object)]
    pub params: serde_json::Value,
    pub scope: ResourceScope,
    pub project_id: Option<ProjectId>,
    pub created_at: i64,
    pub updated_at: i64,
    pub builtin: bool,
    pub readonly: bool,
}

impl EffectTemplateResponse {
    pub fn from_with_builtin(effect: EffectTemplate, builtin: bool) -> Self {
        Self {
            id: effect.id,
            name: effect.name,
            category: effect.category,
            summary: effect.summary,
            prompt: effect.prompt,
            negative: effect.negative,
            tags: effect.tags,
            params: effect.params,
            scope: effect.scope,
            project_id: effect.project_id,
            created_at: effect.created_at,
            updated_at: effect.updated_at,
            builtin,
            readonly: builtin,
        }
    }
}

impl From<EffectTemplate> for EffectTemplateResponse {
    fn from(effect: EffectTemplate) -> Self {
        Self::from_with_builtin(effect, false)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct EffectTemplateInput {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub negative: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    #[schema(value_type = Object)]
    pub params: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CreateEffectTemplateRequest {
    #[serde(default)]
    pub scope: ResourceScope,
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    pub card: EffectTemplateInput,
}
