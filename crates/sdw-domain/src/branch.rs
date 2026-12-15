//! 工程分支。分支是工程级实体，时间轴按 `(project_id, branch_id)` 存储；
//! 素材仍然只属于工程，不按分支复制。

use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ids::{BranchId, ProjectId};
use crate::time::now_ms;

pub const MAIN_BRANCH: &str = "main";
pub const MAX_BRANCH_NAME_LEN: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Branch {
    pub id: BranchId,
    pub project_id: ProjectId,
    pub name: String,
    pub is_current: bool,
    pub parent_branch_id: Option<BranchId>,
    pub color: Option<String>,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

impl Branch {
    pub fn new(
        project_id: ProjectId,
        name: impl Into<String>,
        is_current: bool,
        parent_branch_id: Option<BranchId>,
        color: Option<String>,
    ) -> Result<Self, DomainError> {
        let now = now_ms();
        Ok(Self {
            id: BranchId::new(),
            project_id,
            name: normalize_name(name.into())?,
            is_current,
            parent_branch_id,
            color: normalize_color(color)?,
            revision: 1,
            created_at: now,
            updated_at: now,
        })
    }

    /// 每个工程创建时自动拥有的默认分支。
    pub fn main(project_id: ProjectId) -> Result<Self, DomainError> {
        Self::new(project_id, MAIN_BRANCH, true, None, None)
    }

    pub fn rename(&mut self, name: impl Into<String>) -> Result<(), DomainError> {
        self.name = normalize_name(name.into())?;
        self.revision = self.revision.saturating_add(1);
        self.updated_at = now_ms();
        Ok(())
    }
}

fn normalize_name(raw: String) -> Result<String, DomainError> {
    let name = raw.trim().to_string();
    if name.is_empty() {
        return Err(DomainError::validation("分支名不能为空"));
    }
    if name.chars().count() > MAX_BRANCH_NAME_LEN {
        return Err(DomainError::validation(format!(
            "分支名不能超过 {MAX_BRANCH_NAME_LEN} 个字符"
        )));
    }
    if name.chars().any(|c| c.is_control()) {
        return Err(DomainError::validation("分支名不能包含控制字符"));
    }
    Ok(name)
}

fn normalize_color(raw: Option<String>) -> Result<Option<String>, DomainError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let color = raw.trim().to_ascii_lowercase();
    if color.is_empty() {
        return Ok(None);
    }
    let valid = color.len() == 7
        && color.starts_with('#')
        && color[1..].chars().all(|c| c.is_ascii_hexdigit());
    if !valid {
        return Err(DomainError::validation("分支颜色必须是 #RRGGBB"));
    }
    Ok(Some(color))
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn project() -> ProjectId {
        ProjectId::from_uuid(Uuid::nil())
    }

    #[test]
    fn main_branch_is_current_and_named_main() {
        let branch = Branch::main(project()).unwrap();
        assert_eq!(branch.name, MAIN_BRANCH);
        assert!(branch.is_current);
        assert_eq!(branch.revision, 1);
        assert!(branch.parent_branch_id.is_none());
        assert!(branch.color.is_none());
    }

    #[test]
    fn new_branch_trims_name_and_normalizes_color() {
        let parent = BranchId::new();
        let branch = Branch::new(
            project(),
            "  实验  ",
            false,
            Some(parent),
            Some(" #AABBCC ".into()),
        )
        .unwrap();
        assert_eq!(branch.name, "实验");
        assert!(!branch.is_current);
        assert_eq!(branch.parent_branch_id, Some(parent));
        assert_eq!(branch.color.as_deref(), Some("#aabbcc"));
    }

    #[test]
    fn blank_or_control_names_are_rejected() {
        assert!(Branch::new(project(), "  ", false, None, None).is_err());
        assert!(Branch::new(project(), "a\nb", false, None, None).is_err());
        assert!(Branch::new(
            project(),
            "长".repeat(MAX_BRANCH_NAME_LEN + 1),
            false,
            None,
            None
        )
        .is_err());
    }

    #[test]
    fn invalid_colors_are_rejected() {
        assert!(Branch::new(project(), "b", false, None, Some("red".into())).is_err());
        assert!(Branch::new(project(), "b", false, None, Some("#12345".into())).is_err());
        assert!(Branch::new(project(), "b", false, None, Some("#GGGGGG".into())).is_err());
    }

    #[test]
    fn rename_bumps_revision() {
        let mut branch = Branch::main(project()).unwrap();
        let before = branch.revision;
        branch.rename("alt").unwrap();
        assert_eq!(branch.name, "alt");
        assert_eq!(branch.revision, before + 1);
    }
}
