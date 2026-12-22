//! 角色卡服务：项目级 CRUD + 参考素材校验。
//!
//! 删除角色卡是用户操作；Agent 不暴露这个入口。

use std::sync::Arc;

use sdw_domain::character::{CharacterCard, CharacterInput};
use sdw_domain::events::EventTopic;
use sdw_domain::ids::{CharacterId, ProjectId};
use sdw_domain::library::ResourceScope;

use crate::error::AppError;
use crate::library::BuiltinLibrary;
use crate::ports::{AssetRepo, CharacterRepo, ProjectRepo, SharedEventSink};

/// 角色卡缩略图重绘提示词：只使用卡片本身的人物设定，避免串入其他工程上下文。
pub fn redraw_prompt(card: &CharacterCard) -> String {
    let mut parts = vec![
        "角色设定参考图，人物主体清晰，真实摄影质感，完整展示发型、服装与标志性细节".to_string(),
    ];
    for (label, value) in [
        ("角色", card.name.as_str()),
        ("外貌", card.appearance.as_str()),
        ("服装", card.wardrobe.as_str()),
        ("一致性", card.consistency.as_str()),
    ] {
        let value = value.trim();
        if !value.is_empty() {
            parts.push(format!("{label}：{value}"));
        }
    }
    parts.push("构图干净，不要文字、字幕、水印、UI 或分镜边框".into());
    if !card.negative.trim().is_empty() {
        parts.push(format!("避免：{}", card.negative.trim()));
    }
    parts.join("\n")
}

pub struct CharacterService {
    repo: Arc<dyn CharacterRepo>,
    projects: Arc<dyn ProjectRepo>,
    assets: Arc<dyn AssetRepo>,
    events: SharedEventSink,
    builtins: Arc<BuiltinLibrary>,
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
            builtins: Arc::new(BuiltinLibrary::empty()),
        }
    }

    pub fn with_builtins(mut self, builtins: Arc<BuiltinLibrary>) -> Self {
        self.builtins = builtins;
        self
    }

    pub fn is_builtin(&self, id: CharacterId) -> bool {
        self.builtins.find_character(id).is_some()
    }

    pub fn list(&self, project_id: ProjectId) -> Result<Vec<CharacterCard>, AppError> {
        self.ensure_project(&project_id)?;
        Ok(self.repo.list(Some(&project_id))?)
    }

    /// 列出全局/工程角色卡（包含内置全局角色卡）。
    pub fn list_library(
        &self,
        scope: Option<ResourceScope>,
        project_id: Option<ProjectId>,
    ) -> Result<Vec<CharacterCard>, AppError> {
        if let Some(project_id) = project_id {
            self.ensure_project(&project_id)?;
        }
        if scope == Some(ResourceScope::Project) && project_id.is_none() {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "工程资源必须指定工程",
            )));
        }
        let mut cards = Vec::new();
        // 全局（内置 + 自定义）始终对工程可见，工程无需复制即可直接使用。
        cards.extend(self.builtins.characters().iter().cloned());
        cards.extend(self.repo.list(None)?);
        if scope != Some(ResourceScope::Global) {
            if let Some(project_id) = project_id {
                cards.extend(self.repo.list(Some(&project_id))?);
            }
        }
        Ok(cards)
    }

    pub fn get(&self, id: CharacterId) -> Result<CharacterCard, AppError> {
        if let Some(card) = self.builtins.find_character(id) {
            return Ok(card.clone());
        }
        self.repo
            .get(&id)?
            .ok_or_else(|| AppError::not_found(format!("角色 {id} 不存在")))
    }

    pub fn create(
        &self,
        project_id: ProjectId,
        input: CharacterInput,
    ) -> Result<CharacterCard, AppError> {
        self.create_scoped(ResourceScope::Project, Some(project_id), input)
    }

    pub fn create_scoped(
        &self,
        scope: ResourceScope,
        project_id: Option<ProjectId>,
        input: CharacterInput,
    ) -> Result<CharacterCard, AppError> {
        scope.validate_project(project_id)?;
        if let Some(project_id) = project_id {
            self.ensure_project(&project_id)?;
        }
        let card = CharacterCard::new_scoped(CharacterId::new(), scope, project_id, input, now())?;
        self.check_refs(project_id, &card)?;
        self.repo.insert(&card)?;
        self.publish(project_id);
        Ok(card)
    }

    pub fn update(
        &self,
        id: CharacterId,
        input: CharacterInput,
    ) -> Result<CharacterCard, AppError> {
        if self.builtins.find_character(id).is_some() {
            return Err(AppError::conflict(
                "内置角色卡只读；请修改后保存为自定义全局或工程角色卡",
            ));
        }
        let mut card = self.get(id)?;
        card.apply(input, now())?;
        self.check_refs(card.project_id, &card)?;
        self.repo.update(&card).map_err(|error| match error {
            crate::ports::RepoError::Conflict(_) => {
                AppError::conflict(format!("角色名 {} 已存在", card.name))
            }
            other => other.into(),
        })?;
        self.publish(card.project_id);
        Ok(card)
    }

    pub fn delete(&self, id: CharacterId) -> Result<(), AppError> {
        if self.builtins.find_character(id).is_some() {
            return Err(AppError::conflict("内置角色卡只读，不能删除"));
        }
        let card = self.get(id)?;
        self.repo.delete(&id)?;
        self.publish(card.project_id);
        Ok(())
    }

    pub fn copy_to_project(
        &self,
        id: CharacterId,
        project_id: ProjectId,
        name: Option<String>,
    ) -> Result<CharacterCard, AppError> {
        self.ensure_project(&project_id)?;
        let source = self.get(id)?;
        let card = CharacterCard::new(
            CharacterId::new(),
            project_id,
            CharacterInput {
                name: name
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| format!("{} 副本", source.name)),
                appearance: source.appearance,
                wardrobe: source.wardrobe,
                consistency: source.consistency,
                negative: source.negative,
                ref_asset_ids: Vec::new(),
                turnaround_asset_ids: Vec::new(),
                thumbnail_asset_id: None,
            },
            now(),
        )?;
        self.repo.insert(&card)?;
        self.publish(Some(project_id));
        Ok(card)
    }

    fn check_refs(
        &self,
        project_id: Option<ProjectId>,
        card: &CharacterCard,
    ) -> Result<(), AppError> {
        let refs = card
            .ref_asset_ids
            .iter()
            .chain(card.turnaround_asset_ids.iter())
            .copied()
            .chain(card.thumbnail_asset_id)
            .collect::<Vec<_>>();
        if refs.is_empty() {
            return Ok(());
        }
        let project_id = project_id.ok_or_else(|| {
            AppError::Domain(sdw_domain::DomainError::validation(
                "全局角色卡不能绑定工程素材",
            ))
        })?;
        let mut seen = std::collections::HashSet::new();
        for id in refs {
            if !seen.insert(id) {
                continue;
            }
            let asset = self
                .assets
                .get(&id)?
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

    fn publish(&self, project_id: Option<ProjectId>) {
        self.events
            .publish(EventTopic::Characters, project_id.map(|id| id.to_string()));
    }
}

fn now() -> i64 {
    sdw_domain::time::now_ms()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdw_domain::ids::AssetId;

    #[test]
    fn redraw_prompt_uses_card_fields_and_negative() {
        let card = CharacterCard::new(
            CharacterId::new(),
            ProjectId::new(),
            CharacterInput {
                name: "林昭".into(),
                appearance: "黑色风衣".into(),
                wardrobe: "湿发贴脸".into(),
                consistency: "左眉有疤".into(),
                negative: "不要笑".into(),
                ref_asset_ids: vec![AssetId::new()],
                turnaround_asset_ids: Vec::new(),
                thumbnail_asset_id: None,
            },
            now(),
        )
        .unwrap();
        let prompt = redraw_prompt(&card);
        assert!(prompt.contains("林昭"));
        assert!(prompt.contains("黑色风衣"));
        assert!(prompt.contains("避免：不要笑"));
        assert!(prompt.contains("不要文字"));
    }
}
