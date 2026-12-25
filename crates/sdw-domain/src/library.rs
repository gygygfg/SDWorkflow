//! 全局/工程共享资源的作用域与特效模板。

use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ids::ProjectId;
use crate::timeline::{validate_effect_params, validate_effect_template_id};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ResourceScope {
    Global,
    #[default]
    Project,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ResourceKind {
    Style,
    Effect,
}

impl ResourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Style => "style",
            Self::Effect => "effect",
        }
    }

    pub fn parse(value: &str) -> Result<Self, DomainError> {
        match value {
            "style" => Ok(Self::Style),
            "effect" => Ok(Self::Effect),
            other => Err(DomainError::validation(format!("未知资源类型: {other}"))),
        }
    }
}

impl ResourceScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Project => "project",
        }
    }

    pub fn parse(value: &str) -> Result<Self, DomainError> {
        match value {
            "global" => Ok(Self::Global),
            "project" => Ok(Self::Project),
            other => Err(DomainError::validation(format!("未知资源作用域: {other}"))),
        }
    }

    pub fn validate_project(self, project_id: Option<ProjectId>) -> Result<(), DomainError> {
        match (self, project_id) {
            (Self::Global, None) | (Self::Project, Some(_)) => Ok(()),
            (Self::Global, Some(_)) => Err(DomainError::validation("全局资源不能绑定工程")),
            (Self::Project, None) => Err(DomainError::validation("工程资源必须指定工程")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct EffectTemplate {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default = "default_effect_renderer")]
    pub renderer: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(value_type = Object))]
    pub params: serde_json::Value,
    #[serde(default)]
    pub scope: ResourceScope,
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

fn default_effect_renderer() -> String {
    "fade".into()
}

impl EffectTemplate {
    pub fn validate(&self) -> Result<(), DomainError> {
        validate_effect_template_id(&self.id)?;
        let name = self.name.trim();
        if name.is_empty() {
            return Err(DomainError::validation("特效模板名称不能为空"));
        }
        if name.chars().count() > 80 {
            return Err(DomainError::validation("特效模板名称最多 80 字"));
        }
        validate_effect_params(self.renderer.trim(), &self.params)?;
        self.scope.validate_project(self.project_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_requires_matching_project() {
        assert!(ResourceScope::Global.validate_project(None).is_ok());
        assert!(ResourceScope::Project.validate_project(None).is_err());
        assert!(ResourceScope::Global
            .validate_project(Some(ProjectId::new()))
            .is_err());
        assert!(ResourceScope::Project
            .validate_project(Some(ProjectId::new()))
            .is_ok());
    }

    #[test]
    fn effect_validates_id_and_params() {
        let template = EffectTemplate {
            id: "fade-clean".into(),
            name: "干净淡入淡出".into(),
            category: "transition".into(),
            summary: String::new(),
            renderer: "fade".into(),
            tags: vec!["transition".into()],
            params: serde_json::json!({"duration_ms": 400}),
            scope: ResourceScope::Global,
            project_id: None,
            created_at: 1,
            updated_at: 1,
        };
        template.validate().unwrap();
        let mut bad = template;
        bad.id = "../bad".into();
        assert!(bad.validate().is_err());
        let mut bad_renderer = bad;
        bad_renderer.id = "fade-clean".into();
        bad_renderer.renderer = "ask_ai".into();
        assert!(bad_renderer.validate().is_err());
    }
}
