use serde::{Deserialize, Serialize};

use sdw_domain::config::{ConfigItem, ConfigScope, ConfigVersion};
use sdw_domain::ids::ProjectId;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ConfigQuery {
    #[serde(default)]
    pub scope: Option<ConfigScope>,
    #[serde(default)]
    pub project_id: Option<ProjectId>,
}

impl ConfigQuery {
    pub fn resolved_scope(&self) -> ConfigScope {
        self.scope.unwrap_or(ConfigScope::Global)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SetConfigRequest {
    #[schema(value_type = Object)]
    pub value: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ConfigResponse {
    pub kind: String,
    pub name: String,
    pub scope: ConfigScope,
    pub project_id: Option<ProjectId>,
    #[schema(value_type = Object)]
    pub value: serde_json::Value,
    pub revision: u64,
    pub created_at: i64,
    pub updated_at: i64,
}

impl From<&ConfigItem> for ConfigResponse {
    fn from(item: &ConfigItem) -> Self {
        Self {
            kind: item.key.kind.clone(),
            name: item.key.name.clone(),
            scope: item.key.scope,
            project_id: item.key.project_id,
            value: item.value.clone(),
            revision: item.revision,
            created_at: item.created_at,
            updated_at: item.updated_at,
        }
    }
}

impl From<ConfigItem> for ConfigResponse {
    fn from(item: ConfigItem) -> Self {
        ConfigResponse::from(&item)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ConfigVersionResponse {
    pub kind: String,
    pub name: String,
    pub scope: ConfigScope,
    pub project_id: Option<ProjectId>,
    pub revision: u64,
    #[schema(value_type = Object)]
    pub value: serde_json::Value,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ResolvedConfigResponse {
    #[schema(value_type = Object)]
    pub value: serde_json::Value,
    pub sources: Vec<String>,
}

impl From<&ConfigVersion> for ConfigVersionResponse {
    fn from(v: &ConfigVersion) -> Self {
        Self {
            kind: v.key.kind.clone(),
            name: v.key.name.clone(),
            scope: v.key.scope,
            project_id: v.key.project_id,
            revision: v.revision,
            value: v.value.clone(),
            created_at: v.created_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdw_domain::config::ConfigKey;
    use uuid::Uuid;

    #[test]
    fn query_defaults_to_global() {
        assert_eq!(ConfigQuery::default().resolved_scope(), ConfigScope::Global);
        assert_eq!(
            ConfigQuery {
                scope: Some(ConfigScope::Project),
                project_id: Some(ProjectId::from_uuid(Uuid::nil())),
            }
            .resolved_scope(),
            ConfigScope::Project
        );
    }

    #[test]
    fn response_is_flat_and_keeps_scope() {
        let key =
            ConfigKey::project("models", "default", ProjectId::from_uuid(Uuid::nil())).unwrap();
        let item = ConfigItem::new(key, serde_json::json!({"a": 1})).unwrap();
        let json = serde_json::to_value(ConfigResponse::from(&item)).unwrap();
        assert_eq!(json["kind"], "models");
        assert_eq!(json["scope"], "project");
        assert_eq!(json["value"]["a"], 1);
        assert_eq!(json["revision"], 1);
    }
}

/// 单个模型角色的供应商状态（只读；key 只给是否有 + 打码前缀）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ProviderStatus {
    pub role: String,
    pub enabled: bool,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    pub model: String,
    /// 是否 loopback（本地模型直接执行）。
    pub local: bool,
    /// 需要读取的环境变量名（不是 key 本身）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_env: Option<String>,
    pub key_present: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
    /// ComfyUI 工作流是否已配置。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_ready: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ProviderStatusResponse {
    pub providers: Vec<ProviderStatus>,
    pub local_count: usize,
    pub cloud_count: usize,
}
