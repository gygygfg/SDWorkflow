//! 统一配置聚合。
//!
//! 配置有两个作用域：全局、工程。读取优先级由应用层负责（默认 → 全局 → 工程），
//! 这一层只保证 key 合法、值不是 null、每次写入递增 revision 并保留历史。

use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ids::ProjectId;
use crate::time::now_ms;

const MAX_KEY_LEN: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum ConfigScope {
    Global,
    Project,
}

impl ConfigScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Project => "project",
        }
    }

    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s {
            "global" => Ok(Self::Global),
            "project" => Ok(Self::Project),
            other => Err(DomainError::validation(format!("未知配置作用域: {other}"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConfigKey {
    pub kind: String,
    pub name: String,
    pub scope: ConfigScope,
    pub project_id: Option<ProjectId>,
}

impl ConfigKey {
    pub fn new(
        kind: impl Into<String>,
        name: impl Into<String>,
        scope: ConfigScope,
        project_id: Option<ProjectId>,
    ) -> Result<Self, DomainError> {
        let kind = normalize_key("kind", kind.into())?;
        let name = normalize_key("name", name.into())?;
        match (scope, project_id) {
            (ConfigScope::Global, None) => {}
            (ConfigScope::Global, Some(_)) => {
                return Err(DomainError::validation("全局配置不能带 project_id"));
            }
            (ConfigScope::Project, None) => {
                return Err(DomainError::validation("工程配置必须带 project_id"));
            }
            (ConfigScope::Project, Some(_)) => {}
        }
        Ok(Self {
            kind,
            name,
            scope,
            project_id,
        })
    }

    pub fn global(kind: impl Into<String>, name: impl Into<String>) -> Result<Self, DomainError> {
        Self::new(kind, name, ConfigScope::Global, None)
    }

    pub fn project(
        kind: impl Into<String>,
        name: impl Into<String>,
        project_id: ProjectId,
    ) -> Result<Self, DomainError> {
        Self::new(kind, name, ConfigScope::Project, Some(project_id))
    }
}

fn normalize_key(label: &str, raw: String) -> Result<String, DomainError> {
    let value = raw.trim().to_string();
    if value.is_empty() {
        return Err(DomainError::validation(format!("配置 {label} 不能为空")));
    }
    if value.chars().count() > MAX_KEY_LEN {
        return Err(DomainError::validation(format!(
            "配置 {label} 不能超过 {MAX_KEY_LEN} 个字符"
        )));
    }
    if !value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return Err(DomainError::validation(format!(
            "配置 {label} 只能包含字母、数字、下划线、点和短横线"
        )));
    }
    Ok(value)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConfigItem {
    pub key: ConfigKey,
    pub value: serde_json::Value,
    pub revision: u64,
    pub created_at: i64,
    pub updated_at: i64,
}

impl ConfigItem {
    pub fn new(key: ConfigKey, value: serde_json::Value) -> Result<Self, DomainError> {
        validate_value(&value)?;
        let now = now_ms();
        Ok(Self {
            key,
            value,
            revision: 1,
            created_at: now,
            updated_at: now,
        })
    }

    pub fn update(&mut self, value: serde_json::Value) -> Result<(), DomainError> {
        validate_value(&value)?;
        self.value = value;
        self.revision = self.revision.saturating_add(1);
        self.updated_at = now_ms();
        Ok(())
    }
}

fn validate_value(value: &serde_json::Value) -> Result<(), DomainError> {
    if value.is_null() {
        return Err(DomainError::validation("配置值不能是 null"));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConfigVersion {
    pub key: ConfigKey,
    pub revision: u64,
    pub value: serde_json::Value,
    pub created_at: i64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use uuid::Uuid;

    fn pid() -> ProjectId {
        ProjectId::from_uuid(Uuid::nil())
    }

    #[test]
    fn key_validates_scope_and_project_consistency() {
        assert!(ConfigKey::global("models", "default").is_ok());
        assert!(ConfigKey::project("models", "default", pid()).is_ok());
        assert!(ConfigKey::new("models", "default", ConfigScope::Global, Some(pid())).is_err());
        assert!(ConfigKey::new("models", "default", ConfigScope::Project, None).is_err());
    }

    #[test]
    fn key_rejects_empty_and_illegal_chars() {
        assert!(ConfigKey::global(" ", "x").is_err());
        assert!(ConfigKey::global("models", "").is_err());
        assert!(ConfigKey::global("models", "a/b").is_err());
        assert!(ConfigKey::global("models", "a b").is_err());
        assert!(ConfigKey::global("模", "x").is_err());
    }

    #[test]
    fn item_starts_at_revision_one_and_update_increments() {
        let key = ConfigKey::global("routing", "default").unwrap();
        let mut item = ConfigItem::new(key, json!({"mode": "local"})).unwrap();
        assert_eq!(item.revision, 1);
        item.update(json!({"mode": "cloud"})).unwrap();
        assert_eq!(item.revision, 2);
        assert_eq!(item.value["mode"], "cloud");
    }

    #[test]
    fn null_value_is_rejected() {
        let key = ConfigKey::global("x", "y").unwrap();
        assert!(ConfigItem::new(key, serde_json::Value::Null).is_err());
    }

    #[test]
    fn scope_roundtrips() {
        for scope in [ConfigScope::Global, ConfigScope::Project] {
            assert_eq!(ConfigScope::parse(scope.as_str()).unwrap(), scope);
        }
        assert!(ConfigScope::parse("nope").is_err());
    }
}
