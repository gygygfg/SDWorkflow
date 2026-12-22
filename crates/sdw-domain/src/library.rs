//! 全局/工程共享资源的作用域与特效模板。

use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ids::ProjectId;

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
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub negative: String,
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

impl EffectTemplate {
    pub fn validate(&self) -> Result<(), DomainError> {
        let id = self.id.trim();
        if id.is_empty() || id.chars().count() > 80 {
            return Err(DomainError::validation(
                "特效模板 id 不能为空且不超过 80 字",
            ));
        }
        if !id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
        {
            return Err(DomainError::validation(
                "特效模板 id 只能包含字母数字、点、下划线和短横线",
            ));
        }
        let name = self.name.trim();
        if name.is_empty() {
            return Err(DomainError::validation("特效模板名称不能为空"));
        }
        if name.chars().count() > 80 {
            return Err(DomainError::validation("特效模板名称最多 80 字"));
        }
        if self.prompt.chars().count() > 8000 || self.negative.chars().count() > 2000 {
            return Err(DomainError::validation("特效模板提示词过长"));
        }
        if !self.params.is_object() {
            return Err(DomainError::validation("特效模板 params 必须是 JSON 对象"));
        }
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
            prompt: "淡入淡出".into(),
            negative: String::new(),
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
    }
}
