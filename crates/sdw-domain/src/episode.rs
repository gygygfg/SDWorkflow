//! 工程集数元数据：用于组织创作进度，不绑定独立时间轴。

use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ids::{EpisodeId, ProjectId};
use crate::time::now_ms;

pub const MAX_EPISODE_TITLE_CHARS: usize = 200;
pub const MAX_EPISODE_SUMMARY_CHARS: usize = 4_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum EpisodeStatus {
    #[default]
    Planned,
    Active,
    Done,
}

impl EpisodeStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::Active => "active",
            Self::Done => "done",
        }
    }

    pub fn parse(value: &str) -> Result<Self, DomainError> {
        match value {
            "planned" => Ok(Self::Planned),
            "active" => Ok(Self::Active),
            "done" => Ok(Self::Done),
            other => Err(DomainError::validation(format!("未知集数状态: {other}"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Episode {
    pub id: EpisodeId,
    pub project_id: ProjectId,
    pub number: u32,
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub status: EpisodeStatus,
    pub created_at: i64,
    pub updated_at: i64,
}

impl Episode {
    pub fn new(
        id: EpisodeId,
        project_id: ProjectId,
        number: u32,
        title: impl Into<String>,
        summary: impl Into<String>,
        status: EpisodeStatus,
    ) -> Result<Self, DomainError> {
        let now = now_ms();
        let mut episode = Self {
            id,
            project_id,
            number,
            title: title.into(),
            summary: summary.into(),
            status,
            created_at: now,
            updated_at: now,
        };
        episode.normalize_and_validate()?;
        Ok(episode)
    }

    pub fn apply(
        &mut self,
        number: Option<u32>,
        title: Option<String>,
        summary: Option<String>,
        status: Option<EpisodeStatus>,
    ) -> Result<(), DomainError> {
        if let Some(number) = number {
            self.number = number;
        }
        if let Some(title) = title {
            self.title = title;
        }
        if let Some(summary) = summary {
            self.summary = summary;
        }
        if let Some(status) = status {
            self.status = status;
        }
        self.normalize_and_validate()?;
        self.updated_at = now_ms();
        Ok(())
    }

    fn normalize_and_validate(&mut self) -> Result<(), DomainError> {
        self.title = self.title.trim().to_string();
        self.summary = self.summary.trim().to_string();
        if self.number == 0 {
            return Err(DomainError::validation("集数序号必须大于 0"));
        }
        if self.title.is_empty() {
            return Err(DomainError::validation("集数标题不能为空"));
        }
        if self.title.chars().count() > MAX_EPISODE_TITLE_CHARS {
            return Err(DomainError::validation(format!(
                "集数标题最多 {MAX_EPISODE_TITLE_CHARS} 字"
            )));
        }
        if self.summary.chars().count() > MAX_EPISODE_SUMMARY_CHARS {
            return Err(DomainError::validation(format!(
                "集数摘要最多 {MAX_EPISODE_SUMMARY_CHARS} 字"
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn episode_normalizes_and_applies_patch() {
        let mut episode = Episode::new(
            EpisodeId::new(),
            ProjectId::new(),
            1,
            "  第一集  ",
            "  开场  ",
            EpisodeStatus::Planned,
        )
        .unwrap();
        assert_eq!(episode.title, "第一集");
        assert_eq!(episode.summary, "开场");
        episode
            .apply(
                Some(2),
                Some("第二集".into()),
                None,
                Some(EpisodeStatus::Done),
            )
            .unwrap();
        assert_eq!(episode.number, 2);
        assert_eq!(episode.status, EpisodeStatus::Done);
        assert!(episode.apply(Some(0), None, None, None).is_err());
    }
}
