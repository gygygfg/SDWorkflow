//! 提示词编译：把镜头、角色、台词、风格编译成稳定的 `PromptPlan`。
//!
//! 这是纯函数：不读数据库、不调模型、不看时间。provider 只决定渲染方式，
//! 不决定业务字段。这样后续接 ComfyUI / H3 / 云端模型时只加 renderer。

use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ids::AssetId;
use crate::project::ProjectCreative;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum PromptProvider {
    H3Local,
    Comfy,
    Seedance,
    Generic,
}

impl PromptProvider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::H3Local => "h3_local",
            Self::Comfy => "comfy",
            Self::Seedance => "seedance",
            Self::Generic => "generic",
        }
    }

    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s {
            "h3_local" => Ok(Self::H3Local),
            "comfy" => Ok(Self::Comfy),
            "seedance" => Ok(Self::Seedance),
            "generic" => Ok(Self::Generic),
            other => Err(DomainError::validation(format!(
                "未知提示词 provider: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum PromptLanguage {
    Zh,
    En,
}

impl PromptLanguage {
    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s {
            "zh" => Ok(Self::Zh),
            "en" => Ok(Self::En),
            other => Err(DomainError::validation(format!("未知提示词语言: {other}"))),
        }
    }

    pub fn is_zh(self) -> bool {
        matches!(self, Self::Zh)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PromptCharacter {
    pub name: String,
    #[serde(default)]
    pub appearance: String,
    #[serde(default)]
    pub wardrobe: String,
    #[serde(default)]
    pub consistency: String,
    #[serde(default)]
    pub turnaround_asset_ids: Vec<AssetId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PromptDialogue {
    pub speaker: String,
    pub text: String,
    #[serde(default)]
    pub start_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptRequest {
    pub provider: PromptProvider,
    pub language: PromptLanguage,
    pub subject: String,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub camera: String,
    #[serde(default)]
    pub lighting: String,
    #[serde(default)]
    pub mood: String,
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub style: String,
    #[serde(default)]
    pub characters: Vec<PromptCharacter>,
    #[serde(default)]
    pub dialogue: Vec<PromptDialogue>,
    #[serde(default)]
    pub negative: Vec<String>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub aspect_ratio: String,
    #[serde(default)]
    pub max_chars: Option<usize>,
    /// 工程创作脚手架；提供后编译结果会自动带上题材、世界、角色、场景、镜头等细节。
    #[serde(default)]
    pub project: Option<ProjectCreative>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum PromptSectionKey {
    Subject,
    Action,
    Creative,
    Location,
    Scene,
    Lighting,
    Camera,
    Mood,
    Style,
    Characters,
    Dialogue,
    Audio,
    Constraints,
    Quality,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PromptSection {
    pub key: PromptSectionKey,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PromptPlan {
    pub provider: PromptProvider,
    pub positive: String,
    pub negative: String,
    pub sections: Vec<PromptSection>,
    pub truncated: bool,
}

pub fn compile(request: &PromptRequest) -> Result<PromptPlan, DomainError> {
    let project = request
        .project
        .as_ref()
        .filter(|creative| !creative.is_empty());
    let subject = request.subject.trim();
    let subject = if subject.is_empty() {
        project
            .map(|creative| creative.logline.trim())
            .filter(|value| !value.is_empty())
            .unwrap_or("")
    } else {
        subject
    };
    if subject.is_empty() {
        return Err(DomainError::validation(
            "提示词主体不能为空（可在项目设定中填写一句话故事）",
        ));
    }
    if let Some(duration) = request.duration_ms {
        if duration == 0 {
            return Err(DomainError::validation("时长必须大于 0"));
        }
    }
    if let Some(max) = request.max_chars {
        if max == 0 {
            return Err(DomainError::validation("max_chars 必须大于 0"));
        }
    }
    if !request.aspect_ratio.trim().is_empty() && !valid_aspect_ratio(&request.aspect_ratio) {
        return Err(DomainError::validation("画面比例格式应为 16:9 这类 W:H"));
    }

    let zh = request.language.is_zh();
    let mut sections = Vec::new();
    push(&mut sections, PromptSectionKey::Subject, subject);
    if let Some(creative) = project {
        let text = render_creative(creative, zh);
        push_optional(&mut sections, PromptSectionKey::Creative, &text);
    }
    push_optional(&mut sections, PromptSectionKey::Action, &request.action);

    let location = request.location.trim().to_string();
    let mut lighting = request.lighting.trim().to_string();
    let mut camera = request.camera.trim().to_string();
    let mut mood = request.mood.trim().to_string();
    let mut style = request.style.trim().to_string();
    let mut negative = request.negative.clone();

    if let Some(creative) = project {
        let lighting_parts = join_parts(
            [
                creative.lighting.as_str(),
                creative.color_palette.as_str(),
                creative.texture.as_str(),
            ],
            zh,
        );
        lighting = join_parts([lighting.as_str(), lighting_parts.as_str()], zh);
        let camera_parts = join_parts(
            [
                creative.camera_language.as_str(),
                creative.composition.as_str(),
                creative.aspect_ratio.as_str(),
            ],
            zh,
        );
        camera = join_parts([camera.as_str(), camera_parts.as_str()], zh);
        mood = join_parts(
            [
                mood.as_str(),
                creative.tone.as_str(),
                creative.mood_curve.as_str(),
            ],
            zh,
        );
        style = join_parts([style.as_str(), creative.visual_style.as_str()], zh);
        if !creative.negative.trim().is_empty() {
            negative.push(creative.negative.clone());
        }
    }

    push_optional(&mut sections, PromptSectionKey::Location, &location);
    if let Some(creative) = project {
        let scene = render_scene(creative, zh);
        push_optional(&mut sections, PromptSectionKey::Scene, &scene);
    }
    push_optional(&mut sections, PromptSectionKey::Lighting, &lighting);
    push_optional(&mut sections, PromptSectionKey::Camera, &camera);
    push_optional(&mut sections, PromptSectionKey::Mood, &mood);
    push_optional(&mut sections, PromptSectionKey::Style, &style);

    let characters = render_characters(&request.characters, zh);
    push_optional(&mut sections, PromptSectionKey::Characters, &characters);

    let dialogue = render_dialogue(&request.dialogue, zh);
    push_optional(&mut sections, PromptSectionKey::Dialogue, &dialogue);

    if let Some(creative) = project {
        let audio = render_audio(creative, zh);
        push_optional(&mut sections, PromptSectionKey::Audio, &audio);
        let constraints = render_constraints(creative, zh);
        push_optional(&mut sections, PromptSectionKey::Constraints, &constraints);
    }

    let quality = if zh {
        "高细节，材质清晰，构图稳定，主体一致"
    } else {
        "high detail, clear materials, stable composition, consistent subject"
    };
    push(&mut sections, PromptSectionKey::Quality, quality);

    let positive = render_positive(request.provider, zh, &sections);
    let (positive, truncated) = match request.max_chars {
        Some(max) => truncate_chars(&positive, max),
        None => (positive, false),
    };

    let negative = render_negative(request.provider, zh, &negative);

    Ok(PromptPlan {
        provider: request.provider,
        positive,
        negative,
        sections,
        truncated,
    })
}

fn push(sections: &mut Vec<PromptSection>, key: PromptSectionKey, text: &str) {
    let text = text.trim();
    if !text.is_empty() {
        sections.push(PromptSection {
            key,
            text: text.to_string(),
        });
    }
}

fn push_optional(sections: &mut Vec<PromptSection>, key: PromptSectionKey, text: &str) {
    push(sections, key, text);
}

fn join_parts<'a>(parts: impl IntoIterator<Item = &'a str>, zh: bool) -> String {
    parts
        .into_iter()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(if zh { "；" } else { "; " })
}

fn render_creative(creative: &ProjectCreative, zh: bool) -> String {
    let mut parts = Vec::new();
    let labels = if zh {
        [
            ("题材", creative.genre.as_str()),
            ("一句话故事", creative.logline.as_str()),
            ("故事前提", creative.premise.as_str()),
            ("主题", creative.theme.as_str()),
            ("情绪基调", creative.tone.as_str()),
            ("目标受众", creative.audience.as_str()),
            ("时代", creative.era.as_str()),
            ("地域/文化", creative.region.as_str()),
            ("世界观规则", creative.world_rules.as_str()),
            ("核心冲突", creative.conflict.as_str()),
            ("叙事结构", creative.structure.as_str()),
            ("情绪曲线", creative.mood_curve.as_str()),
            ("叙事节奏", creative.pacing.as_str()),
            ("目标时长", creative.target_duration.as_str()),
            ("语言", creative.language.as_str()),
            ("人物关系与弧光", creative.cast.as_str()),
            ("参考作品", creative.references.as_str()),
            ("补充说明", creative.notes.as_str()),
        ]
    } else {
        [
            ("genre", creative.genre.as_str()),
            ("logline", creative.logline.as_str()),
            ("premise", creative.premise.as_str()),
            ("theme", creative.theme.as_str()),
            ("tone", creative.tone.as_str()),
            ("audience", creative.audience.as_str()),
            ("era", creative.era.as_str()),
            ("region/culture", creative.region.as_str()),
            ("world rules", creative.world_rules.as_str()),
            ("core conflict", creative.conflict.as_str()),
            ("structure", creative.structure.as_str()),
            ("mood curve", creative.mood_curve.as_str()),
            ("pacing", creative.pacing.as_str()),
            ("target duration", creative.target_duration.as_str()),
            ("language", creative.language.as_str()),
            ("relationships/arcs", creative.cast.as_str()),
            ("references", creative.references.as_str()),
            ("notes", creative.notes.as_str()),
        ]
    };
    for (label, value) in labels {
        if !value.trim().is_empty() {
            parts.push(format!(
                "{label}{}{}",
                if zh { "：" } else { ": " },
                value.trim()
            ));
        }
    }
    if !creative.keywords.is_empty() {
        let label = if zh { "关键词" } else { "keywords" };
        parts.push(format!(
            "{label}{}{}",
            if zh { "：" } else { ": " },
            creative.keywords.join(if zh { "、" } else { ", " })
        ));
    }
    parts.join(if zh { "；" } else { "; " })
}

fn render_scene(creative: &ProjectCreative, zh: bool) -> String {
    let mut parts = Vec::new();
    if !creative.scenes.is_empty() {
        let label = if zh { "场景清单" } else { "scenes" };
        parts.push(format!(
            "{label}{}{}",
            if zh { "：" } else { ": " },
            creative.scenes.join(" | ")
        ));
    }
    if !creative.props.trim().is_empty() {
        parts.push(format!(
            "{}{}",
            if zh { "关键道具：" } else { "key props: " },
            creative.props.trim()
        ));
    }
    if !creative.costume.trim().is_empty() {
        parts.push(format!(
            "{}{}",
            if zh { "服装造型：" } else { "costume: " },
            creative.costume.trim()
        ));
    }
    parts.join(if zh { "；" } else { "; " })
}

fn render_audio(creative: &ProjectCreative, zh: bool) -> String {
    let mut parts = Vec::new();
    if !creative.sound.trim().is_empty() {
        parts.push(format!(
            "{}{}",
            if zh {
                "声音与配乐："
            } else {
                "sound/music: "
            },
            creative.sound.trim()
        ));
    }
    if !creative.dialogue_style.trim().is_empty() {
        parts.push(format!(
            "{}{}",
            if zh {
                "台词风格："
            } else {
                "dialogue style: "
            },
            creative.dialogue_style.trim()
        ));
    }
    parts.join(if zh { "；" } else { "; " })
}

fn render_constraints(creative: &ProjectCreative, zh: bool) -> String {
    let mut parts = Vec::new();
    if !creative.constraints.trim().is_empty() {
        parts.push(format!(
            "{}{}",
            if zh { "必须遵守：" } else { "must keep: " },
            creative.constraints.trim()
        ));
    }
    if !creative.negative.trim().is_empty() {
        parts.push(format!(
            "{}{}",
            if zh { "避免：" } else { "avoid: " },
            creative.negative.trim()
        ));
    }
    parts.join(if zh { "；" } else { "; " })
}

/// 供模型细化提示词时使用的中文创作设定摘要。
pub fn render_project_context(creative: &ProjectCreative) -> String {
    [
        render_creative(creative, true),
        render_scene(creative, true),
        render_audio(creative, true),
        render_constraints(creative, true),
    ]
    .into_iter()
    .filter(|part| !part.trim().is_empty())
    .collect::<Vec<_>>()
    .join("\n")
}

fn render_characters(characters: &[PromptCharacter], zh: bool) -> String {
    let mut out = Vec::new();
    for character in characters {
        let name = character.name.trim();
        if name.is_empty() {
            continue;
        }
        let mut details = Vec::new();
        for part in [
            &character.appearance,
            &character.wardrobe,
            &character.consistency,
        ] {
            let part = part.trim();
            if !part.is_empty() {
                details.push(part.to_string());
            }
        }
        if !character.turnaround_asset_ids.is_empty() {
            let ids = character
                .turnaround_asset_ids
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            details.push(if zh {
                format!("三视图素材：{ids}")
            } else {
                format!("turnaround assets: {ids}")
            });
        }
        if details.is_empty() {
            out.push(name.to_string());
        } else if zh {
            out.push(format!("{name}（{}）", details.join("；")));
        } else {
            out.push(format!("{name} ({})", details.join("; ")));
        }
    }
    out.join(if zh { "；" } else { "; " })
}

fn render_dialogue(dialogue: &[PromptDialogue], zh: bool) -> String {
    let mut out = Vec::new();
    for line in dialogue {
        let speaker = line.speaker.trim();
        let text = line.text.trim();
        if text.is_empty() {
            continue;
        }
        let speaker = if speaker.is_empty() {
            if zh {
                "旁白"
            } else {
                "narrator"
            }
        } else {
            speaker
        };
        let timing = line
            .start_ms
            .map(|ms| format!("[{:.1}s] ", ms as f64 / 1000.0))
            .unwrap_or_default();
        out.push(format!(
            "{timing}{speaker}{}{text}",
            if zh { "：" } else { ": " }
        ));
    }
    out.join(if zh { "\n" } else { "\n" })
}

fn render_positive(provider: PromptProvider, zh: bool, sections: &[PromptSection]) -> String {
    match provider {
        PromptProvider::Comfy => sections
            .iter()
            .map(|section| section.text.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        PromptProvider::H3Local | PromptProvider::Generic | PromptProvider::Seedance => {
            let mut lines = Vec::new();
            for section in sections {
                let label = label_for(section.key, zh);
                lines.push(if label.is_empty() {
                    section.text.clone()
                } else {
                    format!("{label}{}{}", if zh { "：" } else { ": " }, section.text)
                });
            }
            lines.join("\n")
        }
    }
}

fn label_for(key: PromptSectionKey, zh: bool) -> &'static str {
    match (zh, key) {
        (_, PromptSectionKey::Subject) => {
            if zh {
                "主体"
            } else {
                "subject"
            }
        }
        (_, PromptSectionKey::Action) => {
            if zh {
                "动作"
            } else {
                "action"
            }
        }
        (_, PromptSectionKey::Creative) => {
            if zh {
                "项目设定"
            } else {
                "project bible"
            }
        }
        (_, PromptSectionKey::Location) => {
            if zh {
                "环境"
            } else {
                "location"
            }
        }
        (_, PromptSectionKey::Scene) => {
            if zh {
                "场景"
            } else {
                "scene"
            }
        }
        (_, PromptSectionKey::Lighting) => {
            if zh {
                "光线"
            } else {
                "lighting"
            }
        }
        (_, PromptSectionKey::Camera) => {
            if zh {
                "镜头"
            } else {
                "camera"
            }
        }
        (_, PromptSectionKey::Mood) => {
            if zh {
                "氛围"
            } else {
                "mood"
            }
        }
        (_, PromptSectionKey::Style) => {
            if zh {
                "风格"
            } else {
                "style"
            }
        }
        (_, PromptSectionKey::Characters) => {
            if zh {
                "角色"
            } else {
                "characters"
            }
        }
        (_, PromptSectionKey::Dialogue) => {
            if zh {
                "台词"
            } else {
                "dialogue"
            }
        }
        (_, PromptSectionKey::Audio) => {
            if zh {
                "声音"
            } else {
                "audio"
            }
        }
        (_, PromptSectionKey::Constraints) => {
            if zh {
                "约束"
            } else {
                "constraints"
            }
        }
        (_, PromptSectionKey::Quality) => {
            if zh {
                "质量"
            } else {
                "quality"
            }
        }
    }
}

fn render_negative(provider: PromptProvider, zh: bool, extra: &[String]) -> String {
    let mut defaults: Vec<String> = if zh {
        vec![
            "低质量".into(),
            "模糊".into(),
            "变形".into(),
            "多余手指".into(),
            "水印".into(),
            "文字乱码".into(),
        ]
    } else {
        vec![
            "low quality".into(),
            "blurry".into(),
            "deformed".into(),
            "extra fingers".into(),
            "watermark".into(),
            "garbled text".into(),
        ]
    };
    if matches!(provider, PromptProvider::Seedance) {
        defaults.push(if zh { "镜头抖动" } else { "shaky camera" }.to_string());
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for item in defaults
        .into_iter()
        .chain(extra.iter().map(|s| s.trim().to_string()))
    {
        if item.is_empty() {
            continue;
        }
        if seen.insert(item.to_lowercase()) {
            out.push(item);
        }
    }
    out.join(", ")
}

fn truncate_chars(text: &str, max_chars: usize) -> (String, bool) {
    let count = text.chars().count();
    if count <= max_chars {
        return (text.to_string(), false);
    }
    let truncated: String = text.chars().take(max_chars).collect();
    (truncated, true)
}

fn valid_aspect_ratio(value: &str) -> bool {
    let Some((w, h)) = value.trim().split_once(':') else {
        return false;
    };
    let Ok(w) = w.trim().parse::<u32>() else {
        return false;
    };
    let Ok(h) = h.trim().parse::<u32>() else {
        return false;
    };
    w > 0 && h > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> PromptRequest {
        PromptRequest {
            provider: PromptProvider::H3Local,
            language: PromptLanguage::Zh,
            subject: "雨夜里的女剑客".into(),
            action: "拔剑转身".into(),
            camera: "低角度跟拍".into(),
            lighting: "冷色路灯".into(),
            mood: "紧张".into(),
            location: "旧城巷口".into(),
            style: "电影感".into(),
            characters: vec![PromptCharacter {
                name: "阿青".into(),
                appearance: "短发，左眼有疤".into(),
                wardrobe: "黑色斗篷".into(),
                consistency: "保持同一张脸".into(),
                turnaround_asset_ids: Vec::new(),
            }],
            dialogue: vec![PromptDialogue {
                speaker: "阿青".into(),
                text: "别过来。".into(),
                start_ms: Some(1500),
            }],
            negative: vec!["多余手指".into(), "Watermark".into()],
            duration_ms: Some(5000),
            aspect_ratio: "16:9".into(),
            max_chars: None,
            project: None,
        }
    }

    #[test]
    fn compiles_deterministic_labeled_prompt() {
        let r = request();
        let a = compile(&r).unwrap();
        let b = compile(&r).unwrap();
        assert_eq!(a, b);
        assert!(a.positive.contains("主体：雨夜里的女剑客"));
        assert!(a.positive.contains("动作：拔剑转身"));
        assert!(a
            .positive
            .contains("角色：阿青（短发，左眼有疤；黑色斗篷；保持同一张脸）"));
        assert!(a.positive.contains("台词：[1.5s] 阿青：别过来。"));
        assert!(!a.truncated);
    }

    #[test]
    fn comfy_renders_tag_list_without_labels() {
        let mut r = request();
        r.provider = PromptProvider::Comfy;
        r.language = PromptLanguage::En;
        let plan = compile(&r).unwrap();
        assert!(!plan.positive.contains("subject:"));
        assert!(
            plan.positive.contains("rainy night swordswoman") || plan.positive.contains("雨夜")
        );
        assert!(plan.positive.contains(", "));
    }

    #[test]
    fn negative_dedupes_case_insensitively() {
        let mut r = request();
        r.negative = vec!["Watermark".into(), "watermark".into(), "噪点".into()];
        let plan = compile(&r).unwrap();
        assert_eq!(plan.negative.to_lowercase().matches("watermark").count(), 1);
        assert!(plan.negative.contains("噪点"));
    }

    #[test]
    fn max_chars_truncates_on_char_boundary() {
        let mut r = request();
        r.max_chars = Some(8);
        let plan = compile(&r).unwrap();
        assert!(plan.truncated);
        assert_eq!(plan.positive.chars().count(), 8);
    }

    #[test]
    fn invalid_inputs_are_rejected() {
        let mut r = request();
        r.subject = "   ".into();
        assert!(compile(&r).is_err());

        let mut r = request();
        r.aspect_ratio = "wide".into();
        assert!(compile(&r).is_err());

        let mut r = request();
        r.duration_ms = Some(0);
        assert!(compile(&r).is_err());

        let mut r = request();
        r.max_chars = Some(0);
        assert!(compile(&r).is_err());
    }

    #[test]
    fn project_creative_enriches_prompt_and_negative() {
        let mut r = request();
        r.subject.clear();
        r.action.clear();
        r.camera.clear();
        r.lighting.clear();
        r.mood.clear();
        r.style.clear();
        r.location.clear();
        r.dialogue.clear();
        r.characters.clear();
        r.project = Some(ProjectCreative {
            genre: "赛博悬疑".into(),
            logline: "失忆侦探在雨夜追查自己的过去".into(),
            visual_style: "冷蓝霓虹与湿润反光".into(),
            lighting: "侧逆光与霓虹反射".into(),
            camera_language: "低机位跟拍，浅景深".into(),
            color_palette: "青蓝、琥珀、暗红".into(),
            scenes: vec!["雨夜天台".into(), "霓虹地下通道".into()],
            props: "旧怀表".into(),
            costume: "黑色长风衣".into(),
            sound: "低频 synth 与雨声".into(),
            constraints: "保持主角左眉疤痕一致".into(),
            negative: "卡通化".into(),
            keywords: vec!["悬疑".into(), "雨夜".into()],
            ..Default::default()
        });
        let plan = compile(&r).unwrap();
        assert!(plan.positive.contains("主体：失忆侦探在雨夜追查自己的过去"));
        assert!(plan.positive.contains("题材：赛博悬疑"));
        assert!(plan.positive.contains("场景清单：雨夜天台 | 霓虹地下通道"));
        assert!(plan
            .positive
            .contains("光线：侧逆光与霓虹反射；青蓝、琥珀、暗红"));
        assert!(plan.positive.contains("声音与配乐：低频 synth 与雨声"));
        assert!(plan.positive.contains("必须遵守：保持主角左眉疤痕一致"));
        assert!(plan.negative.contains("卡通化"));
    }

    #[test]
    fn provider_roundtrip() {
        for provider in [
            PromptProvider::H3Local,
            PromptProvider::Comfy,
            PromptProvider::Seedance,
            PromptProvider::Generic,
        ] {
            assert_eq!(PromptProvider::parse(provider.as_str()).unwrap(), provider);
        }
        assert!(PromptProvider::parse("nope").is_err());
    }
}
