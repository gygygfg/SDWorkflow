//! 工程集数服务：当前工程内增删改查，不创建独立时间轴。

use std::sync::Arc;

use sdw_domain::episode::{Episode, EpisodeStatus};
use sdw_domain::events::EventTopic;
use sdw_domain::ids::{EpisodeId, ProjectId};

use crate::error::AppError;
use crate::ports::{EpisodeRepo, ProjectRepo, SharedEventSink};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEpisode {
    pub project_id: ProjectId,
    pub number: Option<u32>,
    pub title: String,
    pub summary: String,
    pub status: EpisodeStatus,
}

pub const DEFAULT_FIRST_EPISODE_TITLE: &str = "第 1 集";

pub fn default_first_episode(project_id: ProjectId) -> Result<Episode, AppError> {
    Ok(Episode::new(
        EpisodeId::new(),
        project_id,
        1,
        DEFAULT_FIRST_EPISODE_TITLE,
        "",
        EpisodeStatus::Planned,
    )?)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EpisodePatch {
    pub number: Option<u32>,
    pub title: Option<String>,
    pub summary: Option<String>,
    pub status: Option<EpisodeStatus>,
}

pub struct EpisodeService {
    repo: Arc<dyn EpisodeRepo>,
    projects: Arc<dyn ProjectRepo>,
    events: SharedEventSink,
}

impl EpisodeService {
    pub fn new(
        repo: Arc<dyn EpisodeRepo>,
        projects: Arc<dyn ProjectRepo>,
        events: SharedEventSink,
    ) -> Self {
        Self {
            repo,
            projects,
            events,
        }
    }

    pub fn list(&self, project_id: ProjectId) -> Result<Vec<Episode>, AppError> {
        self.ensure_project(project_id)?;
        Ok(self.repo.list(&project_id)?)
    }

    pub fn create(&self, input: NewEpisode) -> Result<Episode, AppError> {
        self.ensure_project(input.project_id)?;
        let number = match input.number {
            Some(number) => number,
            None => self.repo.next_number(&input.project_id)?,
        };
        let episode = Episode::new(
            EpisodeId::new(),
            input.project_id,
            number,
            input.title,
            input.summary,
            input.status,
        )?;
        self.repo.insert(&episode).map_err(|error| match error {
            crate::ports::RepoError::Conflict(_) => {
                AppError::conflict(format!("第 {} 集已存在", episode.number))
            }
            other => other.into(),
        })?;
        self.publish(episode.project_id);
        Ok(episode)
    }

    pub fn update(&self, id: EpisodeId, patch: EpisodePatch) -> Result<Episode, AppError> {
        if patch.number.is_none()
            && patch.title.is_none()
            && patch.summary.is_none()
            && patch.status.is_none()
        {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "没有可更新的集数字段",
            )));
        }
        let mut episode = self
            .repo
            .get(&id)?
            .ok_or_else(|| AppError::not_found(format!("集数 {id} 不存在")))?;
        episode.apply(patch.number, patch.title, patch.summary, patch.status)?;
        self.repo.update(&episode).map_err(|error| match error {
            crate::ports::RepoError::Conflict(_) => {
                AppError::conflict(format!("第 {} 集已存在", episode.number))
            }
            other => other.into(),
        })?;
        self.publish(episode.project_id);
        Ok(episode)
    }

    pub fn delete(&self, id: EpisodeId) -> Result<(), AppError> {
        let episode = self
            .repo
            .get(&id)?
            .ok_or_else(|| AppError::not_found(format!("集数 {id} 不存在")))?;
        if !self.repo.delete(&id)? {
            return Err(AppError::not_found(format!("集数 {id} 不存在")));
        }
        self.publish(episode.project_id);
        Ok(())
    }

    fn ensure_project(&self, project_id: ProjectId) -> Result<(), AppError> {
        self.projects
            .get(&project_id)?
            .map(|_| ())
            .ok_or_else(|| AppError::not_found(format!("工程 {project_id} 不存在")))
    }

    fn publish(&self, project_id: ProjectId) {
        self.events
            .publish(EventTopic::Projects, Some(project_id.to_string()));
    }
}
