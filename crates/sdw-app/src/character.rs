//! 角色卡服务：项目级 CRUD + 参考素材校验。
//!
//! 删除角色卡是用户操作；Agent 不暴露这个入口。

use std::sync::Arc;

use sdw_domain::character::{CharacterCard, CharacterInput};
use sdw_domain::events::EventTopic;
use sdw_domain::ids::{AssetId, CharacterId, ProjectId};

use crate::error::AppError;
use crate::ports::{AssetRepo, CharacterRepo, ProjectRepo, SharedEventSink};

pub struct CharacterService {
    repo: Arc<dyn CharacterRepo>,
    projects: Arc<dyn ProjectRepo>,
    assets: Arc<dyn AssetRepo>,
    events: SharedEventSink,
}

impl CharacterService {
    pub fn new(
        repo: Arc<dyn CharacterRepo>,
        projects: Arc<dyn ProjectRepo>,
        assets: Arc<dyn AssetRepo>,
        events: SharedEventSink,
    ) -> Self {
        Self {
            repo,
            projects,
            assets,
            events,
        }
    }

    pub fn list(&self, project_id: ProjectId) -> Result<Vec<CharacterCard>, AppError> {
        self.ensure_project(&project_id)?;
        Ok(self.repo.list(&project_id)?)
    }

    pub fn get(&self, id: CharacterId) -> Result<CharacterCard, AppError> {
        self.repo
            .get(&id)?
            .ok_or_else(|| AppError::not_found(format!("角色 {id} 不存在")))
    }

    pub fn create(
        &self,
        project_id: ProjectId,
        input: CharacterInput,
    ) -> Result<CharacterCard, AppError> {
        self.ensure_project(&project_id)?;
        let card = CharacterCard::new(CharacterId::new(), project_id, input, now())?;
        self.check_refs(project_id, &card.ref_asset_ids)?;
        self.repo.insert(&card)?;
        self.events
            .publish(EventTopic::Characters, Some(project_id.to_string()));
        Ok(card)
    }

    pub fn update(
        &self,
        id: CharacterId,
        input: CharacterInput,
    ) -> Result<CharacterCard, AppError> {
        let mut card = self.get(id)?;
        card.apply(input, now())?;
        self.check_refs(card.project_id, &card.ref_asset_ids)?;
        self.repo.update(&card).map_err(|error| match error {
            crate::ports::RepoError::Conflict(_) => {
                AppError::conflict(format!("角色名 {} 已存在", card.name))
            }
            other => other.into(),
        })?;
        self.events
            .publish(EventTopic::Characters, Some(card.project_id.to_string()));
        Ok(card)
    }

    pub fn delete(&self, id: CharacterId) -> Result<(), AppError> {
        let card = self.get(id)?;
        self.repo.delete(&id)?;
        self.events
            .publish(EventTopic::Characters, Some(card.project_id.to_string()));
        Ok(())
    }

    fn check_refs(&self, project_id: ProjectId, refs: &[AssetId]) -> Result<(), AppError> {
        for id in refs {
            let asset = self
                .assets
                .get(id)?
                .ok_or_else(|| AppError::not_found(format!("参考素材 {id} 不存在")))?;
            if asset.project_id != project_id {
                return Err(AppError::Domain(sdw_domain::DomainError::validation(
                    "参考素材不属于该工程",
                )));
            }
            if asset.kind != sdw_domain::asset::AssetKind::Image {
                return Err(AppError::Domain(sdw_domain::DomainError::validation(
                    "参考素材必须是图片",
                )));
            }
        }
        Ok(())
    }

    fn ensure_project(&self, project_id: &ProjectId) -> Result<(), AppError> {
        self.projects
            .get(project_id)?
            .map(|_| ())
            .ok_or_else(|| AppError::not_found(format!("工程 {project_id} 不存在")))
    }
}

fn now() -> i64 {
    sdw_domain::time::now_ms()
}
