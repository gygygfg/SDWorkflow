//! 工程聚合。工程是素材、分支、时间轴的根。

use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ids::ProjectId;
use crate::time::now_ms;

pub const MAX_PROJECT_NAME_LEN: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum ProjectStatus {
    Active,
    Archived,
}

impl ProjectStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Archived => "archived",
        }
    }

    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s {
            "active" => Ok(Self::Active),
            "archived" => Ok(Self::Archived),
            other => Err(DomainError::validation(format!("未知工程状态: {other}"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
    pub status: ProjectStatus,
    pub root_path: String,
    pub revision: u64,
    pub created_at: i64,
    pub updated_at: i64,
}

impl Project {
    pub fn new(
        id: ProjectId,
        name: impl Into<String>,
        root_path: impl Into<String>,
    ) -> Result<Self, DomainError> {
        let now = now_ms();
        let name = normalize_name(name.into())?;
        let root_path = normalize_root_path(root_path.into())?;
        Ok(Self {
            id,
            name,
            status: ProjectStatus::Active,
            root_path,
            revision: 1,
            created_at: now,
            updated_at: now,
        })
    }

    pub fn rename(&mut self, name: impl Into<String>) -> Result<(), DomainError> {
        self.name = normalize_name(name.into())?;
        self.touch();
        Ok(())
    }

    pub fn archive(&mut self) -> Result<(), DomainError> {
        if self.status == ProjectStatus::Archived {
            return Err(DomainError::conflict("工程已经归档"));
        }
        self.status = ProjectStatus::Archived;
        self.touch();
        Ok(())
    }

    pub fn restore(&mut self) -> Result<(), DomainError> {
        if self.status == ProjectStatus::Active {
            return Err(DomainError::conflict("工程没有归档"));
        }
        self.status = ProjectStatus::Active;
        self.touch();
        Ok(())
    }

    fn touch(&mut self) {
        self.revision = self.revision.saturating_add(1);
        self.updated_at = now_ms();
    }
}

fn normalize_name(raw: String) -> Result<String, DomainError> {
    let name = raw.trim().to_string();
    if name.is_empty() {
        return Err(DomainError::validation("工程名不能为空"));
    }
    if name.chars().count() > MAX_PROJECT_NAME_LEN {
        return Err(DomainError::validation(format!(
            "工程名不能超过 {MAX_PROJECT_NAME_LEN} 个字符"
        )));
    }
    if name.chars().any(|c| c.is_control()) {
        return Err(DomainError::validation("工程名不能包含控制字符"));
    }
    Ok(name)
}

fn normalize_root_path(raw: String) -> Result<String, DomainError> {
    let path = raw.trim().to_string();
    if path.is_empty() {
        return Err(DomainError::validation("工程目录不能为空"));
    }
    if path.chars().any(|c| c.is_control()) {
        return Err(DomainError::validation("工程目录不能包含控制字符"));
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn project() -> Project {
        Project::new(
            ProjectId::from_uuid(Uuid::nil()),
            "  测试工程  ",
            "/tmp/sdw",
        )
        .unwrap()
    }

    #[test]
    fn new_project_trims_and_sets_defaults() {
        let p = project();
        assert_eq!(p.name, "测试工程");
        assert_eq!(p.status, ProjectStatus::Active);
        assert_eq!(p.revision, 1);
        assert!(p.created_at > 0);
    }

    #[test]
    fn empty_or_whitespace_name_is_rejected() {
        let id = ProjectId::from_uuid(Uuid::nil());
        assert!(Project::new(id, "   ", "/tmp").is_err());
        assert!(Project::new(id, "ok", "   ").is_err());
    }

    #[test]
    fn too_long_name_is_rejected_without_allocation_surprises() {
        let id = ProjectId::from_uuid(Uuid::nil());
        let long = "角".repeat(MAX_PROJECT_NAME_LEN + 1);
        assert!(Project::new(id, long, "/tmp").is_err());
    }

    #[test]
    fn rename_bumps_revision() {
        let mut p = project();
        let before = p.revision;
        p.rename("新名字").unwrap();
        assert_eq!(p.name, "新名字");
        assert_eq!(p.revision, before + 1);
    }

    #[test]
    fn archive_and_restore_are_not_idempotent() {
        let mut p = project();
        p.archive().unwrap();
        assert_eq!(p.status, ProjectStatus::Archived);
        assert!(p.archive().is_err());
        p.restore().unwrap();
        assert_eq!(p.status, ProjectStatus::Active);
        assert!(p.restore().is_err());
    }

    #[test]
    fn status_roundtrips() {
        for status in [ProjectStatus::Active, ProjectStatus::Archived] {
            assert_eq!(ProjectStatus::parse(status.as_str()).unwrap(), status);
        }
        assert!(ProjectStatus::parse("wat").is_err());
    }
}
