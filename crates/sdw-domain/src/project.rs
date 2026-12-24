//! 工程聚合。工程是素材、分支、时间轴的根。

use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ids::{CharacterId, ProjectId};
use crate::time::now_ms;

pub const MAX_PROJECT_NAME_LEN: usize = 200;
pub const MAX_CREATIVE_FIELD_CHARS: usize = 4_000;
pub const MAX_CREATIVE_LIST_ITEMS: usize = 32;
pub const MAX_CREATIVE_JSON_BYTES: usize = 64 * 1024;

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

/// 项目创作脚手架：创建项目时一次搭好题材、世界、人物、场景、画风、镜头、
/// 声音与限制条件，后续图片/视频提示词会自动引用这些信息。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProjectCreative {
    #[serde(default)]
    pub genre: String,
    #[serde(default)]
    pub logline: String,
    #[serde(default)]
    pub premise: String,
    #[serde(default)]
    pub theme: String,
    #[serde(default)]
    pub tone: String,
    #[serde(default)]
    pub audience: String,
    #[serde(default)]
    pub era: String,
    #[serde(default)]
    pub region: String,
    #[serde(default)]
    pub world_rules: String,
    #[serde(default)]
    pub visual_style_id: String,
    #[serde(default)]
    pub visual_style: String,
    #[serde(default)]
    pub color_palette: String,
    #[serde(default)]
    pub lighting: String,
    #[serde(default)]
    pub camera_language: String,
    #[serde(default)]
    pub composition: String,
    #[serde(default)]
    pub texture: String,
    #[serde(default)]
    pub aspect_ratio: String,
    #[serde(default)]
    pub pacing: String,
    #[serde(default)]
    pub target_duration: String,
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub structure: String,
    #[serde(default)]
    pub mood_curve: String,
    #[serde(default)]
    pub conflict: String,
    #[serde(default)]
    pub character_ids: Vec<CharacterId>,
    #[serde(default)]
    pub cast: String,
    #[serde(default)]
    pub scenes: Vec<String>,
    #[serde(default)]
    pub props: String,
    #[serde(default)]
    pub costume: String,
    #[serde(default)]
    pub sound: String,
    #[serde(default)]
    pub dialogue_style: String,
    #[serde(default)]
    pub references: String,
    #[serde(default)]
    pub constraints: String,
    #[serde(default)]
    pub negative: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub keywords: Vec<String>,
}

impl ProjectCreative {
    pub fn normalized(mut self) -> Self {
        for field in [
            &mut self.genre,
            &mut self.logline,
            &mut self.premise,
            &mut self.theme,
            &mut self.tone,
            &mut self.audience,
            &mut self.era,
            &mut self.region,
            &mut self.world_rules,
            &mut self.visual_style_id,
            &mut self.visual_style,
            &mut self.color_palette,
            &mut self.lighting,
            &mut self.camera_language,
            &mut self.composition,
            &mut self.texture,
            &mut self.aspect_ratio,
            &mut self.pacing,
            &mut self.target_duration,
            &mut self.language,
            &mut self.structure,
            &mut self.mood_curve,
            &mut self.conflict,
            &mut self.cast,
            &mut self.props,
            &mut self.costume,
            &mut self.sound,
            &mut self.dialogue_style,
            &mut self.references,
            &mut self.constraints,
            &mut self.negative,
            &mut self.notes,
        ] {
            *field = field.trim().to_string();
        }
        self.visual_style_id = self.visual_style_id.trim().to_string();
        self.scenes = self
            .scenes
            .into_iter()
            .map(|item| item.trim().to_string())
            .filter(|item| !item.is_empty())
            .collect();
        self.keywords = self
            .keywords
            .into_iter()
            .map(|item| item.trim().trim_matches(',').to_string())
            .filter(|item| !item.is_empty())
            .collect();
        let mut seen = std::collections::HashSet::new();
        self.character_ids.retain(|id| seen.insert(*id));
        self
    }

    /// Agent 系统提示词使用的工作空间环境变量。列表值用 `,` 连接，空值保留为空字符串，
    /// 方便模型明确知道该设定当前未填写。
    pub fn environment_variables(&self) -> Vec<(&'static str, String)> {
        vec![
            ("WORKSPACE_GENRE", self.genre.clone()),
            ("WORKSPACE_LOGLINE", self.logline.clone()),
            ("WORKSPACE_PREMISE", self.premise.clone()),
            ("WORKSPACE_THEME", self.theme.clone()),
            ("WORKSPACE_TONE", self.tone.clone()),
            ("WORKSPACE_AUDIENCE", self.audience.clone()),
            ("WORKSPACE_ERA", self.era.clone()),
            ("WORKSPACE_REGION", self.region.clone()),
            ("WORKSPACE_WORLD_RULES", self.world_rules.clone()),
            ("WORKSPACE_VISUAL_STYLE_ID", self.visual_style_id.clone()),
            ("WORKSPACE_VISUAL_STYLE", self.visual_style.clone()),
            ("WORKSPACE_COLOR_PALETTE", self.color_palette.clone()),
            ("WORKSPACE_LIGHTING", self.lighting.clone()),
            ("WORKSPACE_CAMERA_LANGUAGE", self.camera_language.clone()),
            ("WORKSPACE_COMPOSITION", self.composition.clone()),
            ("WORKSPACE_TEXTURE", self.texture.clone()),
            ("WORKSPACE_ASPECT_RATIO", self.aspect_ratio.clone()),
            ("WORKSPACE_PACING", self.pacing.clone()),
            ("WORKSPACE_TARGET_DURATION", self.target_duration.clone()),
            ("WORKSPACE_LANGUAGE", self.language.clone()),
            ("WORKSPACE_STRUCTURE", self.structure.clone()),
            ("WORKSPACE_MOOD_CURVE", self.mood_curve.clone()),
            ("WORKSPACE_CONFLICT", self.conflict.clone()),
            (
                "WORKSPACE_CHARACTER_IDS",
                self.character_ids
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
            ),
            ("WORKSPACE_CAST", self.cast.clone()),
            ("WORKSPACE_SCENES", self.scenes.join(",")),
            ("WORKSPACE_PROPS", self.props.clone()),
            ("WORKSPACE_COSTUME", self.costume.clone()),
            ("WORKSPACE_SOUND", self.sound.clone()),
            ("WORKSPACE_DIALOGUE_STYLE", self.dialogue_style.clone()),
            ("WORKSPACE_REFERENCES", self.references.clone()),
            ("WORKSPACE_CONSTRAINTS", self.constraints.clone()),
            ("WORKSPACE_NEGATIVE", self.negative.clone()),
            ("WORKSPACE_NOTES", self.notes.clone()),
            ("WORKSPACE_KEYWORDS", self.keywords.join(",")),
        ]
    }

    pub fn validate(&self) -> Result<(), DomainError> {
        for (label, value) in self.fields() {
            if value.chars().count() > MAX_CREATIVE_FIELD_CHARS {
                return Err(DomainError::validation(format!(
                    "{label}不能超过 {MAX_CREATIVE_FIELD_CHARS} 个字符"
                )));
            }
        }
        if self.character_ids.len() > MAX_CREATIVE_LIST_ITEMS {
            return Err(DomainError::validation(format!(
                "主要人物最多选择 {MAX_CREATIVE_LIST_ITEMS} 个"
            )));
        }
        if self.scenes.len() > MAX_CREATIVE_LIST_ITEMS {
            return Err(DomainError::validation(format!(
                "场景最多 {MAX_CREATIVE_LIST_ITEMS} 个"
            )));
        }
        if self.keywords.len() > MAX_CREATIVE_LIST_ITEMS {
            return Err(DomainError::validation(format!(
                "关键词最多 {MAX_CREATIVE_LIST_ITEMS} 个"
            )));
        }
        if !self.aspect_ratio.trim().is_empty() && !valid_aspect_ratio(&self.aspect_ratio) {
            return Err(DomainError::validation("默认画幅格式应为 16:9 这类 W:H"));
        }
        let bytes = serde_json::to_vec(self)
            .map_err(|_| DomainError::validation("项目创作设定无法序列化"))?
            .len();
        if bytes > MAX_CREATIVE_JSON_BYTES {
            return Err(DomainError::validation(format!(
                "项目创作设定过大（最多 {} KB）",
                MAX_CREATIVE_JSON_BYTES / 1024
            )));
        }
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.fields().all(|(_, value)| value.trim().is_empty())
            && self.character_ids.is_empty()
            && self.scenes.is_empty()
            && self.keywords.is_empty()
    }

    fn fields(&self) -> impl Iterator<Item = (&'static str, &str)> {
        [
            ("题材", self.genre.as_str()),
            ("一句话故事", self.logline.as_str()),
            ("故事前提", self.premise.as_str()),
            ("主题", self.theme.as_str()),
            ("情绪基调", self.tone.as_str()),
            ("目标受众", self.audience.as_str()),
            ("时代", self.era.as_str()),
            ("地域/文化", self.region.as_str()),
            ("世界观规则", self.world_rules.as_str()),
            ("风格卡", self.visual_style_id.as_str()),
            ("画风", self.visual_style.as_str()),
            ("色彩基调", self.color_palette.as_str()),
            ("光线氛围", self.lighting.as_str()),
            ("镜头语言", self.camera_language.as_str()),
            ("构图偏好", self.composition.as_str()),
            ("材质质感", self.texture.as_str()),
            ("默认画幅", self.aspect_ratio.as_str()),
            ("叙事节奏", self.pacing.as_str()),
            ("目标时长", self.target_duration.as_str()),
            ("语言", self.language.as_str()),
            ("叙事结构", self.structure.as_str()),
            ("情绪曲线", self.mood_curve.as_str()),
            ("核心冲突", self.conflict.as_str()),
            ("人物关系与弧光", self.cast.as_str()),
            ("关键道具", self.props.as_str()),
            ("服装造型", self.costume.as_str()),
            ("声音与配乐", self.sound.as_str()),
            ("台词风格", self.dialogue_style.as_str()),
            ("参考作品", self.references.as_str()),
            ("必须遵守", self.constraints.as_str()),
            ("避免/禁止", self.negative.as_str()),
            ("补充说明", self.notes.as_str()),
        ]
        .into_iter()
    }
}

fn valid_aspect_ratio(raw: &str) -> bool {
    let Some((w, h)) = raw.trim().split_once(':') else {
        return false;
    };
    let (Ok(w), Ok(h)) = (w.trim().parse::<u32>(), h.trim().parse::<u32>()) else {
        return false;
    };
    w > 0 && h > 0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
    pub status: ProjectStatus,
    pub root_path: String,
    #[serde(default)]
    pub creative: ProjectCreative,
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
        Self::new_with_creative(id, name, root_path, ProjectCreative::default())
    }

    pub fn new_with_creative(
        id: ProjectId,
        name: impl Into<String>,
        root_path: impl Into<String>,
        creative: ProjectCreative,
    ) -> Result<Self, DomainError> {
        let now = now_ms();
        let name = normalize_name(name.into())?;
        let root_path = normalize_root_path(root_path.into())?;
        let creative = creative.normalized();
        creative.validate()?;
        Ok(Self {
            id,
            name,
            status: ProjectStatus::Active,
            root_path,
            creative,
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

    pub fn update_creative(&mut self, creative: ProjectCreative) -> Result<(), DomainError> {
        let creative = creative.normalized();
        creative.validate()?;
        self.creative = creative;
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

    #[test]
    fn creative_is_normalized_validated_and_bumps_revision() {
        let mut p = project();
        let before = p.revision;
        p.update_creative(ProjectCreative {
            genre: "  赛博悬疑  ".into(),
            aspect_ratio: " 16:9 ".into(),
            character_ids: vec![CharacterId::new(), CharacterId::new()],
            scenes: vec!["  雨夜天台  ".into(), " ".into()],
            ..Default::default()
        })
        .unwrap();
        assert_eq!(p.creative.genre, "赛博悬疑");
        assert_eq!(p.creative.scenes, vec!["雨夜天台"]);
        assert_eq!(p.revision, before + 1);

        let bad = ProjectCreative {
            aspect_ratio: "wide".into(),
            ..Default::default()
        };
        assert!(p.update_creative(bad).is_err());
    }

    #[test]
    fn missing_creative_deserializes_as_default() {
        let p = project();
        let mut value = serde_json::to_value(&p).unwrap();
        value.as_object_mut().unwrap().remove("creative");
        let back: Project = serde_json::from_value(value).unwrap();
        assert!(back.creative.is_empty());
    }
}
