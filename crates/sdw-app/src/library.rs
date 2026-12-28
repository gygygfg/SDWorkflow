//! 内置资源库与风格卡 / 特效模板的自定义资源服务。
//!
//! 内置项来自嵌入的 `config/library/*.json` 与 `config/styles.yaml`，只读；
//! 用户创建的全局/工程项保存到 `resource_card`。

use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use sdw_domain::character::{CharacterCard, CharacterInput};
use sdw_domain::events::EventTopic;
use sdw_domain::ids::{CharacterId, ProjectId, WorkflowId};
use sdw_domain::library::{EffectTemplate, ResourceKind, ResourceScope};
use sdw_domain::time::now_ms;
use sdw_domain::workflow::{Workflow, WorkflowDoc};

use crate::error::AppError;
use crate::ports::{
    AssetRepo, ProjectRepo, ResourceCardRecord, ResourceCardRepo, SharedEventSink,
    StyleChoiceProvider, UserAskOption,
};
use crate::styles::{
    derive_style_tags, fill_style_model_orders, validate_style_card, StyleCard, StyleCatalog,
    StyleFamily,
};

const EMBEDDED_WORKFLOWS: &str = include_str!("../../../config/library/workflows.json");
const EMBEDDED_CHARACTERS: &str = include_str!("../../../config/library/characters.json");
const EMBEDDED_EFFECTS: &str = include_str!("../../../config/library/effects.json");

#[derive(Debug, Deserialize)]
struct WorkflowFile {
    version: u32,
    #[serde(default)]
    workflows: Vec<BuiltinWorkflow>,
}

#[derive(Debug, Deserialize)]
struct BuiltinWorkflow {
    id: WorkflowId,
    name: String,
    doc: WorkflowDoc,
}

#[derive(Debug, Deserialize)]
struct CharacterFile {
    version: u32,
    #[serde(default)]
    characters: Vec<BuiltinCharacter>,
}

#[derive(Debug, Deserialize)]
struct BuiltinCharacter {
    id: CharacterId,
    #[serde(default)]
    name: String,
    #[serde(default)]
    appearance: String,
    #[serde(default)]
    wardrobe: String,
    #[serde(default)]
    consistency: String,
    #[serde(default)]
    negative: String,
}

#[derive(Debug, Deserialize)]
struct EffectFile {
    version: u32,
    #[serde(default)]
    effects: Vec<BuiltinEffect>,
}

#[derive(Debug, Deserialize)]
struct BuiltinEffect {
    id: String,
    name: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    summary: String,
    #[serde(default = "default_builtin_renderer")]
    renderer: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    params: serde_json::Value,
}

fn default_builtin_renderer() -> String {
    "fade".into()
}

#[derive(Debug, Clone, Default)]
pub struct BuiltinLibrary {
    workflows: Vec<Workflow>,
    characters: Vec<CharacterCard>,
    effects: Vec<EffectTemplate>,
}

impl BuiltinLibrary {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn load() -> Result<Self, String> {
        let now = now_ms();
        let production = crate::playbooks::parse_embedded_catalog()?;
        let workflow_file: WorkflowFile = serde_json::from_str(EMBEDDED_WORKFLOWS)
            .map_err(|error| format!("内置工作流库解析失败: {error}"))?;
        if workflow_file.version != 1 {
            return Err(format!(
                "不支持的内置工作流库版本 {}",
                workflow_file.version
            ));
        }
        let mut workflows = Vec::with_capacity(workflow_file.workflows.len());
        for item in workflow_file.workflows {
            workflows.push(
                Workflow::new_scoped(item.id, ResourceScope::Global, None, item.name, item.doc)
                    .map_err(|error| format!("内置工作流无效: {error}"))?,
            );
        }
        for playbook in &production.playbooks {
            let Some(workflow_id) = &playbook.workflow_id else {
                continue;
            };
            let workflow_id = workflow_id
                .parse::<WorkflowId>()
                .map_err(|error| format!("生产配方 {} 的工作流 id 无效: {error}", playbook.id))?;
            if !workflows.iter().any(|workflow| workflow.id == workflow_id) {
                return Err(format!(
                    "生产配方 {} 绑定了不存在的内置工作流 {workflow_id}",
                    playbook.id
                ));
            }
        }

        let character_file: CharacterFile = serde_json::from_str(EMBEDDED_CHARACTERS)
            .map_err(|error| format!("内置角色卡库解析失败: {error}"))?;
        if character_file.version != 1 {
            return Err(format!(
                "不支持的内置角色卡库版本 {}",
                character_file.version
            ));
        }
        let mut characters = Vec::with_capacity(character_file.characters.len());
        for item in character_file.characters {
            characters.push(
                CharacterCard::new_scoped(
                    item.id,
                    ResourceScope::Global,
                    None,
                    CharacterInput {
                        name: item.name,
                        appearance: item.appearance,
                        wardrobe: item.wardrobe,
                        consistency: item.consistency,
                        negative: item.negative,
                        ref_asset_ids: Vec::new(),
                        turnaround_asset_ids: Vec::new(),
                        thumbnail_asset_id: None,
                    },
                    now,
                )
                .map_err(|error| format!("内置角色卡无效: {error}"))?,
            );
        }

        let effect_file: EffectFile = serde_json::from_str(EMBEDDED_EFFECTS)
            .map_err(|error| format!("内置特效模板库解析失败: {error}"))?;
        if effect_file.version != 1 {
            return Err(format!(
                "不支持的内置特效模板库版本 {}",
                effect_file.version
            ));
        }
        let mut effects = Vec::with_capacity(effect_file.effects.len());
        for item in effect_file.effects {
            let template = EffectTemplate {
                id: item.id,
                name: item.name,
                category: item.category,
                summary: item.summary,
                renderer: item.renderer,
                tags: item.tags,
                params: if item.params.is_null() {
                    serde_json::json!({})
                } else {
                    item.params
                },
                scope: ResourceScope::Global,
                project_id: None,
                created_at: now,
                updated_at: now,
            };
            template
                .validate()
                .map_err(|error| format!("内置特效模板无效: {error}"))?;
            effects.push(template);
        }

        Ok(Self {
            workflows,
            characters,
            effects,
        })
    }

    pub fn workflows(&self) -> &[Workflow] {
        &self.workflows
    }

    pub fn characters(&self) -> &[CharacterCard] {
        &self.characters
    }

    pub fn effects(&self) -> &[EffectTemplate] {
        &self.effects
    }

    pub fn find_workflow(&self, id: WorkflowId) -> Option<&Workflow> {
        self.workflows.iter().find(|workflow| workflow.id == id)
    }

    pub fn find_character(&self, id: CharacterId) -> Option<&CharacterCard> {
        self.characters.iter().find(|card| card.id == id)
    }

    pub fn find_effect(&self, id: &str) -> Option<&EffectTemplate> {
        self.effects.iter().find(|effect| effect.id == id)
    }
}

pub struct ResourceCardService {
    repo: Arc<dyn ResourceCardRepo>,
    projects: Arc<dyn ProjectRepo>,
    assets: Arc<dyn AssetRepo>,
    styles: Arc<StyleCatalog>,
    builtins: Arc<BuiltinLibrary>,
    events: SharedEventSink,
}

impl ResourceCardService {
    pub fn new(
        repo: Arc<dyn ResourceCardRepo>,
        projects: Arc<dyn ProjectRepo>,
        assets: Arc<dyn AssetRepo>,
        styles: Arc<StyleCatalog>,
        builtins: Arc<BuiltinLibrary>,
        events: SharedEventSink,
    ) -> Self {
        Self {
            repo,
            projects,
            assets,
            styles,
            builtins,
            events,
        }
    }

    pub fn list_styles(
        &self,
        scope: Option<ResourceScope>,
        project_id: Option<ProjectId>,
    ) -> Result<Vec<(StyleCard, bool)>, AppError> {
        let mut out = Vec::new();
        // 全局（内置 + 自定义）始终对工程可见，工程无需复制即可直接使用。
        out.extend(
            self.styles
                .styles()
                .iter()
                .cloned()
                .map(|card| (card, true)),
        );
        let records = self.query_records(ResourceKind::Style, scope, project_id)?;
        for record in records {
            let mut card: StyleCard = parse_doc(&record)?;
            card.scope = record.scope;
            card.project_id = record.project_id;
            fill_style_model_orders(&mut card);
            card.tags = derive_style_tags(&card);
            out.push((card, false));
        }
        Ok(out)
    }

    pub fn get_style(&self, id: &str) -> Result<Option<(StyleCard, bool)>, AppError> {
        if let Some(card) = self.styles.get(id) {
            return Ok(Some((card.clone(), true)));
        }
        let Some(record) = self.repo.get(id)? else {
            return Ok(None);
        };
        if record.kind != ResourceKind::Style {
            return Ok(None);
        }
        let mut card: StyleCard = parse_doc(&record)?;
        card.scope = record.scope;
        card.project_id = record.project_id;
        fill_style_model_orders(&mut card);
        card.tags = derive_style_tags(&card);
        Ok(Some((card, false)))
    }

    pub fn create_style(
        &self,
        scope: ResourceScope,
        project_id: Option<ProjectId>,
        mut card: StyleCard,
    ) -> Result<StyleCard, AppError> {
        scope.validate_project(project_id)?;
        self.ensure_project(scope, project_id)?;
        if card.id.trim().is_empty() {
            card.id = format!("style-{}", short_id());
        }
        card.id = card.id.trim().to_string();
        card.scope = scope;
        card.project_id = project_id;
        let now = now_ms();
        card.created_at = now;
        card.updated_at = now;
        fill_style_model_orders(&mut card);
        card.tags = derive_style_tags(&card);
        self.ensure_style_id_free(&card.id)?;
        validate_style_card(&card).map_err(validation)?;
        self.check_style_thumbnail(project_id, &card)?;
        self.insert_record(ResourceKind::Style, &card)?;
        self.publish(project_id);
        Ok(card)
    }

    pub fn update_style(&self, id: &str, mut card: StyleCard) -> Result<StyleCard, AppError> {
        if self.styles.get(id).is_some() {
            return Err(AppError::conflict(
                "内置风格卡只读；请修改后保存为自定义全局或工程风格卡",
            ));
        }
        let record = self
            .repo
            .get(id)?
            .filter(|record| record.kind == ResourceKind::Style)
            .ok_or_else(|| AppError::not_found(format!("风格卡 {id} 不存在")))?;
        card.id = id.to_string();
        card.scope = record.scope;
        card.project_id = record.project_id;
        card.created_at = record.created_at;
        card.updated_at = now_ms();
        fill_style_model_orders(&mut card);
        card.tags = derive_style_tags(&card);
        validate_style_card(&card).map_err(validation)?;
        self.check_style_thumbnail(card.project_id, &card)?;
        let updated = ResourceCardRecord {
            doc: serde_json::to_value(&card)
                .map_err(|error| AppError::internal(error.to_string()))?,
            updated_at: card.updated_at,
            ..record
        };
        if !self.repo.update(&updated)? {
            return Err(AppError::not_found(format!("风格卡 {id} 不存在")));
        }
        self.publish(card.project_id);
        Ok(card)
    }

    pub fn delete_style(&self, id: &str) -> Result<bool, AppError> {
        if self.styles.get(id).is_some() {
            return Err(AppError::conflict("内置风格卡只读，不能删除"));
        }
        let record = self.repo.get(id)?;
        if record
            .as_ref()
            .is_some_and(|record| record.kind != ResourceKind::Style)
        {
            return Ok(false);
        }
        let deleted = self.repo.delete(id)?;
        if deleted {
            self.publish(record.and_then(|record| record.project_id));
        }
        Ok(deleted)
    }

    pub fn copy_style_to_project(
        &self,
        id: &str,
        project_id: ProjectId,
        name: Option<String>,
    ) -> Result<StyleCard, AppError> {
        self.ensure_project(ResourceScope::Project, Some(project_id))?;
        let (source, _) = self
            .get_style(id)?
            .ok_or_else(|| AppError::not_found(format!("风格卡 {id} 不存在")))?;
        let mut copy = source;
        copy.id = format!("{}-{}", copy.id, short_id());
        copy.name = name
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| format!("{} 副本", copy.name));
        copy.scope = ResourceScope::Project;
        copy.project_id = Some(project_id);
        copy.thumbnail_asset_id = None;
        let now = now_ms();
        copy.created_at = now;
        copy.updated_at = now;
        fill_style_model_orders(&mut copy);
        copy.tags = derive_style_tags(&copy);
        validate_style_card(&copy).map_err(validation)?;
        self.insert_record(ResourceKind::Style, &copy)?;
        self.publish(Some(project_id));
        Ok(copy)
    }

    pub fn list_effects(
        &self,
        scope: Option<ResourceScope>,
        project_id: Option<ProjectId>,
    ) -> Result<Vec<(EffectTemplate, bool)>, AppError> {
        let mut out = Vec::new();
        // 全局（内置 + 自定义）始终对工程可见，工程无需复制即可直接使用。
        out.extend(
            self.builtins
                .effects()
                .iter()
                .cloned()
                .map(|effect| (effect, true)),
        );
        let records = self.query_records(ResourceKind::Effect, scope, project_id)?;
        for record in records {
            let mut effect: EffectTemplate = parse_doc(&record)?;
            effect.scope = record.scope;
            effect.project_id = record.project_id;
            out.push((effect, false));
        }
        Ok(out)
    }

    pub fn get_effect(&self, id: &str) -> Result<Option<(EffectTemplate, bool)>, AppError> {
        if let Some(effect) = self.builtins.find_effect(id) {
            return Ok(Some((effect.clone(), true)));
        }
        let Some(record) = self.repo.get(id)? else {
            return Ok(None);
        };
        if record.kind != ResourceKind::Effect {
            return Ok(None);
        }
        let mut effect: EffectTemplate = parse_doc(&record)?;
        effect.scope = record.scope;
        effect.project_id = record.project_id;
        Ok(Some((effect, false)))
    }

    pub fn create_effect(
        &self,
        scope: ResourceScope,
        project_id: Option<ProjectId>,
        mut effect: EffectTemplate,
    ) -> Result<EffectTemplate, AppError> {
        scope.validate_project(project_id)?;
        self.ensure_project(scope, project_id)?;
        if effect.id.trim().is_empty() {
            effect.id = format!("effect-{}", short_id());
        }
        effect.id = effect.id.trim().to_string();
        effect.scope = scope;
        effect.project_id = project_id;
        let now = now_ms();
        effect.created_at = now;
        effect.updated_at = now;
        if self.builtins.find_effect(&effect.id).is_some() || self.repo.get(&effect.id)?.is_some() {
            return Err(AppError::conflict(format!("特效模板 {} 已存在", effect.id)));
        }
        effect.validate()?;
        self.insert_record(ResourceKind::Effect, &effect)?;
        self.publish(project_id);
        Ok(effect)
    }

    pub fn update_effect(
        &self,
        id: &str,
        mut effect: EffectTemplate,
    ) -> Result<EffectTemplate, AppError> {
        if self.builtins.find_effect(id).is_some() {
            return Err(AppError::conflict(
                "内置特效模板只读；请修改后保存为自定义全局或工程特效模板",
            ));
        }
        let record = self
            .repo
            .get(id)?
            .filter(|record| record.kind == ResourceKind::Effect)
            .ok_or_else(|| AppError::not_found(format!("特效模板 {id} 不存在")))?;
        effect.id = id.to_string();
        effect.scope = record.scope;
        effect.project_id = record.project_id;
        effect.created_at = record.created_at;
        effect.updated_at = now_ms();
        effect.validate()?;
        let updated = ResourceCardRecord {
            doc: serde_json::to_value(&effect)
                .map_err(|error| AppError::internal(error.to_string()))?,
            updated_at: effect.updated_at,
            ..record
        };
        if !self.repo.update(&updated)? {
            return Err(AppError::not_found(format!("特效模板 {id} 不存在")));
        }
        self.publish(effect.project_id);
        Ok(effect)
    }

    pub fn delete_effect(&self, id: &str) -> Result<bool, AppError> {
        if self.builtins.find_effect(id).is_some() {
            return Err(AppError::conflict("内置特效模板只读，不能删除"));
        }
        let record = self.repo.get(id)?;
        if record
            .as_ref()
            .is_some_and(|record| record.kind != ResourceKind::Effect)
        {
            return Ok(false);
        }
        let deleted = self.repo.delete(id)?;
        if deleted {
            self.publish(record.and_then(|record| record.project_id));
        }
        Ok(deleted)
    }

    pub fn copy_effect_to_project(
        &self,
        id: &str,
        project_id: ProjectId,
        name: Option<String>,
    ) -> Result<EffectTemplate, AppError> {
        self.ensure_project(ResourceScope::Project, Some(project_id))?;
        let (source, _) = self
            .get_effect(id)?
            .ok_or_else(|| AppError::not_found(format!("特效模板 {id} 不存在")))?;
        let mut copy = source;
        copy.id = format!("{}-{}", copy.id, short_id());
        copy.name = name
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| format!("{} 副本", copy.name));
        copy.scope = ResourceScope::Project;
        copy.project_id = Some(project_id);
        let now = now_ms();
        copy.created_at = now;
        copy.updated_at = now;
        copy.validate()?;
        self.insert_record(ResourceKind::Effect, &copy)?;
        self.publish(Some(project_id));
        Ok(copy)
    }

    fn query_records(
        &self,
        kind: ResourceKind,
        scope: Option<ResourceScope>,
        project_id: Option<ProjectId>,
    ) -> Result<Vec<ResourceCardRecord>, AppError> {
        if scope == Some(ResourceScope::Project) && project_id.is_none() {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "工程资源必须指定工程",
            )));
        }
        if scope != Some(ResourceScope::Global) {
            if let Some(project_id) = project_id {
                self.ensure_project(ResourceScope::Project, Some(project_id))?;
            }
        }
        let mut records = self.repo.list(kind, None, 1000, None)?;
        if scope != Some(ResourceScope::Global) {
            if let Some(project_id) = project_id {
                records.extend(self.repo.list(kind, Some(&project_id), 1000, None)?);
            }
        }
        Ok(records)
    }

    fn ensure_style_id_free(&self, id: &str) -> Result<(), AppError> {
        if self.styles.get(id).is_some() || self.repo.get(id)?.is_some() {
            return Err(AppError::conflict(format!("风格卡 {id} 已存在")));
        }
        Ok(())
    }

    fn check_style_thumbnail(
        &self,
        project_id: Option<ProjectId>,
        card: &StyleCard,
    ) -> Result<(), AppError> {
        let Some(asset_id) = card.thumbnail_asset_id else {
            return Ok(());
        };
        let project_id = project_id.ok_or_else(|| {
            AppError::Domain(sdw_domain::DomainError::validation(
                "全局风格卡不能绑定工程素材",
            ))
        })?;
        let asset = self
            .assets
            .get(&asset_id)?
            .ok_or_else(|| AppError::not_found(format!("缩略图素材 {asset_id} 不存在")))?;
        if asset.project_id != project_id {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "缩略图素材不属于该工程",
            )));
        }
        if asset.kind != sdw_domain::asset::AssetKind::Image {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "缩略图素材必须是图片",
            )));
        }
        Ok(())
    }

    fn ensure_project(
        &self,
        scope: ResourceScope,
        project_id: Option<ProjectId>,
    ) -> Result<(), AppError> {
        if scope == ResourceScope::Project {
            let project_id = project_id.ok_or_else(|| {
                AppError::Domain(sdw_domain::DomainError::validation("工程资源必须指定工程"))
            })?;
            self.projects
                .get(&project_id)?
                .ok_or_else(|| AppError::not_found(format!("工程 {project_id} 不存在")))?;
        }
        Ok(())
    }

    fn insert_record<T: Serialize>(&self, kind: ResourceKind, doc: &T) -> Result<(), AppError> {
        let id = record_id(doc)?;
        let (scope, project_id, created_at, updated_at) = record_meta(doc)?;
        let record = ResourceCardRecord {
            id,
            kind,
            scope,
            project_id,
            doc: serde_json::to_value(doc)
                .map_err(|error| AppError::internal(error.to_string()))?,
            created_at,
            updated_at,
        };
        self.repo.insert(&record)?;
        Ok(())
    }

    fn publish(&self, project_id: Option<ProjectId>) {
        self.events
            .publish(EventTopic::Config, project_id.map(|id| id.to_string()));
    }
}

impl StyleChoiceProvider for ResourceCardService {
    fn style_options(&self, project_id: &ProjectId) -> Result<Vec<UserAskOption>, String> {
        let rows = self
            .list_styles(None, Some(*project_id))
            .map_err(|error| error.to_string())?;
        Ok(rows
            .into_iter()
            .map(|(card, _)| {
                let preview_url = card
                    .thumbnail_asset_id
                    .map(|id| format!("/api/v1/assets/{id}/thumb?w=320"))
                    .or_else(|| {
                        crate::builtin_assets::style_frame_path(&card.id)
                            .map(|_| format!("/api/v1/styles/{}/frame", card.id))
                    });
                let description = if card.summary.trim().is_empty() {
                    card.en.clone()
                } else {
                    card.summary.clone()
                };
                UserAskOption {
                    label: if card.name.trim().is_empty() {
                        card.id.clone()
                    } else {
                        card.name.clone()
                    },
                    value: card.id.clone(),
                    description,
                    group: StyleFamily::parse(&card.family)
                        .map(|family| family.label().to_string()),
                    preview_url,
                }
            })
            .collect())
    }

    fn style_exists(&self, style_id: &str) -> Result<bool, String> {
        self.get_style(style_id)
            .map(|style| style.is_some())
            .map_err(|error| error.to_string())
    }
}

fn parse_doc<T: DeserializeOwned>(record: &ResourceCardRecord) -> Result<T, AppError> {
    serde_json::from_value(record.doc.clone())
        .map_err(|error| AppError::internal(format!("资源 {} 数据损坏: {error}", record.id)))
}

fn record_id<T: Serialize>(doc: &T) -> Result<String, AppError> {
    let value = serde_json::to_value(doc).map_err(|error| AppError::internal(error.to_string()))?;
    value
        .get("id")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| AppError::internal("资源缺少 id"))
}

fn record_meta<T: Serialize>(
    doc: &T,
) -> Result<(ResourceScope, Option<ProjectId>, i64, i64), AppError> {
    let value = serde_json::to_value(doc).map_err(|error| AppError::internal(error.to_string()))?;
    let scope = value
        .get("scope")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|error| AppError::internal(error.to_string()))?
        .unwrap_or(ResourceScope::Project);
    let project_id = value
        .get("project_id")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|error| AppError::internal(error.to_string()))?
        .flatten();
    let created_at = value
        .get("created_at")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or_else(now_ms);
    let updated_at = value
        .get("updated_at")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(created_at);
    Ok((scope, project_id, created_at, updated_at))
}

fn validation(message: String) -> AppError {
    AppError::Domain(sdw_domain::DomainError::validation(message))
}

fn short_id() -> String {
    let raw = uuid::Uuid::new_v4().simple().to_string();
    raw[..12].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_library_loads_real_resources() {
        let library = BuiltinLibrary::load().unwrap();
        assert_eq!(library.workflows().len(), 8);
        assert_eq!(library.characters().len(), 3);
        assert_eq!(library.effects().len(), 4);
        assert!(library
            .workflows()
            .iter()
            .all(|workflow| workflow.scope == ResourceScope::Global));
        assert!(library.effects().iter().all(|effect| {
            sdw_domain::timeline::EffectKind::parse(&effect.renderer).is_some()
                && effect.params.is_object()
        }));
        let production = crate::playbooks::production_catalog();
        let mut bound_workflows = std::collections::BTreeSet::new();
        for playbook in &production.playbooks {
            let Some(workflow_id) = &playbook.workflow_id else {
                continue;
            };
            let workflow_id = workflow_id.parse::<WorkflowId>().unwrap();
            assert!(
                bound_workflows.insert(workflow_id),
                "生产配方的工作流绑定不能重复"
            );
            assert!(
                library.find_workflow(workflow_id).is_some(),
                "配方 {} 的内置工作流必须存在",
                playbook.id
            );
        }
    }

    #[test]
    fn generated_resource_ids_do_not_repeat() {
        let ids: std::collections::HashSet<_> = (0..16).map(|_| short_id()).collect();
        assert_eq!(ids.len(), 16);
    }
}
