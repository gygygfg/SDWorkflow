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
    /// 角色专属禁止项，编译时并入负面词，避免不同角色串脸/串服装。
    #[serde(default)]
    pub negative: String,
    /// 该角色绑定的参考图编号（如 `图2`、`图3`），与请求里实际发送的参考图顺序一致。
    #[serde(default)]
    pub reference_labels: Vec<String>,
    #[serde(default)]
    pub turnaround_asset_ids: Vec<AssetId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PromptReference {
    /// 画面提示词里的编号，如 `图1` / `图2`。
    #[serde(default)]
    pub label: String,
    /// 参考素材承担的职责：base / character_turnaround / character_reference / scene / prop / style / reference。
    #[serde(default)]
    pub role: String,
    /// 可选的简短说明（角色名、场景名等），帮助模型知道每张图的用途。
    #[serde(default)]
    pub description: String,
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
    /// 单镜结构化字段：与短剧分镜 CSV 对齐。
    #[serde(default)]
    pub shot_id: String,
    #[serde(default, alias = "ep")]
    pub episode: Option<u32>,
    #[serde(default)]
    pub scene_id: String,
    #[serde(default)]
    pub shot_size: String,
    #[serde(default)]
    pub camera_move: String,
    #[serde(default)]
    pub emotion: String,
    #[serde(default)]
    pub transition: String,
    /// 本镜构图/站位/动作衔接约束（不要写“如前”，每镜重新说明站位）。
    #[serde(default)]
    pub shot_context: String,
    /// 实际随请求发送的参考图编号与职责，用于让模型按“图1/图2”分工引用。
    #[serde(default)]
    pub references: Vec<PromptReference>,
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
    /// 台词后配音：开启后不把对白写进视频提示词，只保留画面与环境声/音效。
    #[serde(default)]
    pub post_tts: bool,
    #[serde(default)]
    pub max_chars: Option<usize>,
    /// 工程创作脚手架；提供后编译结果只抽取视觉设定、角色、场景和镜头细节。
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
    Shot,
    Location,
    Scene,
    Lighting,
    Camera,
    Mood,
    Style,
    Characters,
    References,
    Dialogue,
    Audio,
    Constraints,
    Parameters,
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
    push_optional(
        &mut sections,
        PromptSectionKey::Shot,
        &render_shot(request, zh),
    );
    push_optional(&mut sections, PromptSectionKey::Action, &request.action);

    let mut location = request.location.trim().to_string();
    let mut lighting = request.lighting.trim().to_string();
    let mut camera = request.camera.trim().to_string();
    let mut mood = request.mood.trim().to_string();
    let mut style = request.style.trim().to_string();
    let mut negative = request.negative.clone();

    if let Some(creative) = project {
        location = join_parts(
            [
                location.as_str(),
                creative.era.as_str(),
                creative.region.as_str(),
            ],
            zh,
        );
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
            ],
            zh,
        );
        camera = join_parts([camera.as_str(), camera_parts.as_str()], zh);
        mood = join_parts([mood.as_str(), creative.tone.as_str()], zh);
        style = join_parts(
            [
                style.as_str(),
                creative.visual_style.as_str(),
                creative.keywords.join("、").as_str(),
            ],
            zh,
        );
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
    for character in &request.characters {
        if !character.negative.trim().is_empty() {
            negative.push(character.negative.clone());
        }
    }

    push_optional(
        &mut sections,
        PromptSectionKey::References,
        &render_references(&request.references, zh),
    );

    if !request.post_tts {
        let dialogue = render_dialogue(&request.dialogue, zh);
        push_optional(&mut sections, PromptSectionKey::Dialogue, &dialogue);
    }

    if let Some(creative) = project {
        let audio = render_audio(creative, zh, request.post_tts);
        push_optional(&mut sections, PromptSectionKey::Audio, &audio);
        let constraints = render_constraints(creative, zh);
        push_optional(&mut sections, PromptSectionKey::Constraints, &constraints);
    }

    push_optional(
        &mut sections,
        PromptSectionKey::Parameters,
        &render_parameters(request, project, zh),
    );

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

fn render_shot(request: &PromptRequest, zh: bool) -> String {
    let mut parts = Vec::new();
    let mut push_labeled = |label: &str, value: &str| {
        let value = value.trim();
        if !value.is_empty() {
            parts.push(format!("{label}{}{value}", if zh { "：" } else { ": " }));
        }
    };
    push_labeled(if zh { "镜号" } else { "shot" }, &request.shot_id);
    if let Some(episode) = request.episode {
        push_labeled(if zh { "集数" } else { "ep" }, &episode.to_string());
    }
    push_labeled(if zh { "场次" } else { "scene" }, &request.scene_id);
    push_labeled(if zh { "景别" } else { "shot size" }, &request.shot_size);
    push_labeled(
        if zh { "运镜" } else { "camera move" },
        &request.camera_move,
    );
    push_labeled(if zh { "情绪" } else { "emotion" }, &request.emotion);
    push_labeled(if zh { "转场" } else { "transition" }, &request.transition);
    push_labeled(
        if zh { "镜头约束" } else { "shot context" },
        &request.shot_context,
    );
    parts.join(if zh { "；" } else { "; " })
}

fn render_scene(creative: &ProjectCreative, zh: bool) -> String {
    let mut parts = Vec::new();
    if !creative.scenes.is_empty() {
        let label = if zh { "场景" } else { "scenes" };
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

fn render_audio(creative: &ProjectCreative, zh: bool, post_tts: bool) -> String {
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
    if !post_tts && !creative.dialogue_style.trim().is_empty() {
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

/// 供模型细化提示词时使用的视觉设定摘要：只包含会改变画面的字段，
/// 不把受众、叙事结构、人物弧光等非视觉信息带进生图/生视频提示词。
pub fn render_project_context(creative: &ProjectCreative) -> String {
    let mut parts = Vec::new();
    let mut push_labeled = |label: &str, value: &str| {
        let value = value.trim();
        if !value.is_empty() {
            parts.push(format!("{label}：{value}"));
        }
    };
    push_labeled("画风", &creative.visual_style);
    push_labeled(
        "光线与色彩",
        &join_parts(
            [
                creative.lighting.as_str(),
                creative.color_palette.as_str(),
                creative.texture.as_str(),
            ],
            true,
        ),
    );
    push_labeled(
        "镜头语言",
        &join_parts(
            [
                creative.camera_language.as_str(),
                creative.composition.as_str(),
            ],
            true,
        ),
    );
    push_labeled("气质", &creative.tone);
    push_labeled(
        "时代与地域",
        &join_parts([creative.era.as_str(), creative.region.as_str()], true),
    );
    let visual = render_scene(creative, true);
    if !visual.is_empty() {
        parts.push(visual);
    }
    let audio = render_audio(creative, true, false);
    if !audio.is_empty() {
        parts.push(audio);
    }
    let constraints = render_constraints(creative, true);
    if !constraints.is_empty() {
        parts.push(constraints);
    }
    parts.join("\n")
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
        if !character.reference_labels.is_empty() {
            details.push(if zh {
                format!("参考图：{}", character.reference_labels.join("、"))
            } else {
                format!(
                    "reference images: {}",
                    character.reference_labels.join(", ")
                )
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
    out.join("\n")
}

fn render_references(references: &[PromptReference], zh: bool) -> String {
    let mut out = Vec::new();
    for (index, reference) in references.iter().enumerate() {
        let label = reference.label.trim();
        let label = if label.is_empty() {
            if zh {
                format!("图{}", index + 1)
            } else {
                format!("image {}", index + 1)
            }
        } else {
            label.to_string()
        };
        let role = reference_role_label(&reference.role, zh);
        let description = reference.description.trim();
        let mut text = if role.is_empty() {
            label
        } else if zh {
            format!("{label}={role}")
        } else {
            format!("{label}={role}")
        };
        if !description.is_empty() {
            text.push_str(if zh { "（" } else { " (" });
            text.push_str(description);
            text.push_str(if zh { "）" } else { ")" });
        }
        out.push(text);
    }
    if out.is_empty() {
        return String::new();
    }
    if zh {
        format!("参考图分工：{}", out.join("；"))
    } else {
        format!("reference images: {}", out.join("; "))
    }
}

fn reference_role_label(role: &str, zh: bool) -> String {
    let key = role.trim().to_ascii_lowercase();
    let zh_label = match key.as_str() {
        "base" | "edit_base" => "底图",
        "character_turnaround" | "turnaround" => "角色三视图",
        "character_reference" | "character" | "face_lock" => "角色参考",
        "scene" => "场景参考",
        "prop" => "道具参考",
        "style" => "风格参考",
        _ => "参考图",
    };
    if zh {
        return zh_label.to_string();
    }
    match key.as_str() {
        "base" | "edit_base" => "base image".into(),
        "character_turnaround" | "turnaround" => "character turnaround".into(),
        "character_reference" | "character" | "face_lock" => "character reference".into(),
        "scene" => "scene reference".into(),
        "prop" => "prop reference".into(),
        "style" => "style reference".into(),
        _ => "reference image".into(),
    }
}

fn render_parameters(
    request: &PromptRequest,
    project: Option<&ProjectCreative>,
    zh: bool,
) -> String {
    let mut parts = Vec::new();
    let aspect = if !request.aspect_ratio.trim().is_empty() {
        request.aspect_ratio.trim()
    } else {
        project
            .map(|creative| creative.aspect_ratio.trim())
            .unwrap_or("")
    };
    if !aspect.is_empty() {
        parts.push(if zh {
            format!("画幅：{aspect}")
        } else {
            format!("aspect ratio: {aspect}")
        });
    }
    if let Some(duration) = request.duration_ms {
        let seconds = duration as f64 / 1000.0;
        let formatted = if (seconds.fract()).abs() < 1e-6 {
            format!("{seconds:.0}")
        } else {
            format!("{seconds:.1}")
        };
        parts.push(if zh {
            format!("时长：{formatted} 秒")
        } else {
            format!("duration: {formatted}s")
        });
    }
    if request.post_tts {
        parts.push(if zh {
            "台词后配音：画面只保留环境声与音效，人物不开口，不生成对白或口型".into()
        } else {
            "post TTS: ambient sound and SFX only; no spoken dialogue or lip movement on screen"
                .into()
        });
    }
    parts.join(if zh { "；" } else { "; " })
}

fn render_positive(provider: PromptProvider, zh: bool, sections: &[PromptSection]) -> String {
    match provider {
        PromptProvider::Comfy => sections
            .iter()
            .map(|section| section.text.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        PromptProvider::H3Local | PromptProvider::Generic | PromptProvider::Seedance => {
            let groups: [(&str, &[PromptSectionKey]); 4] = [
                (
                    if zh { "【风格】" } else { "[Style]" },
                    &[
                        PromptSectionKey::Style,
                        PromptSectionKey::Lighting,
                        PromptSectionKey::Mood,
                    ],
                ),
                (
                    if zh { "【角色】" } else { "[Characters]" },
                    &[PromptSectionKey::Characters, PromptSectionKey::References],
                ),
                (
                    if zh { "【镜头】" } else { "[Shot]" },
                    &[
                        PromptSectionKey::Subject,
                        PromptSectionKey::Action,
                        PromptSectionKey::Shot,
                        PromptSectionKey::Location,
                        PromptSectionKey::Scene,
                        PromptSectionKey::Camera,
                        PromptSectionKey::Dialogue,
                        PromptSectionKey::Audio,
                    ],
                ),
                (
                    if zh { "【参数】" } else { "[Parameters]" },
                    &[
                        PromptSectionKey::Constraints,
                        PromptSectionKey::Parameters,
                        PromptSectionKey::Quality,
                        PromptSectionKey::Creative,
                    ],
                ),
            ];
            let separator = if zh { "；" } else { "; " };
            let mut lines = Vec::new();
            for (label, keys) in groups {
                let texts: Vec<&str> = sections
                    .iter()
                    .filter(|section| keys.contains(&section.key))
                    .map(|section| section.text.trim())
                    .filter(|text| !text.is_empty())
                    .collect();
                if texts.is_empty() {
                    continue;
                }
                lines.push(format!("{label} {}", texts.join(separator)));
            }
            lines.join("\n")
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
            shot_id: "ep01_s03".into(),
            episode: Some(1),
            scene_id: "alley_night".into(),
            shot_size: "中近景".into(),
            camera_move: "低角度跟拍".into(),
            emotion: "紧张".into(),
            transition: "硬切".into(),
            shot_context: "女主在画面左侧，巷口纵深在右后方，每镜重新写明站位".into(),
            references: vec![PromptReference {
                label: "图1".into(),
                role: "character_turnaround".into(),
                description: "阿青三视图".into(),
            }],
            characters: vec![PromptCharacter {
                name: "阿青".into(),
                appearance: "短发，左眼有疤".into(),
                wardrobe: "黑色斗篷".into(),
                consistency: "保持同一张脸".into(),
                negative: "换脸，短发变长发".into(),
                reference_labels: vec!["图1".into()],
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
            post_tts: false,
            max_chars: None,
            project: None,
        }
    }

    #[test]
    fn compiles_deterministic_four_part_prompt() {
        let r = request();
        let a = compile(&r).unwrap();
        let b = compile(&r).unwrap();
        assert_eq!(a, b);
        assert!(a.positive.starts_with("【风格】"));
        assert!(a.positive.contains("【角色】"));
        assert!(a.positive.contains("【镜头】"));
        assert!(a.positive.contains("【参数】"));
        assert!(a.positive.contains("雨夜里的女剑客"));
        assert!(a.positive.contains("拔剑转身"));
        assert!(a
            .positive
            .contains("阿青（短发，左眼有疤；黑色斗篷；保持同一张脸；参考图：图1）"));
        assert!(a.positive.contains("[1.5s] 阿青：别过来。"));
        assert!(a
            .positive
            .contains("参考图分工：图1=角色三视图（阿青三视图）"));
        assert!(a.positive.contains("景别：中近景"));
        assert!(a.positive.contains("运镜：低角度跟拍"));
        assert!(a.positive.contains("画幅：16:9；时长：5 秒"));
        assert!(a.positive.contains("镜号：ep01_s03"));
        assert!(a.negative.contains("换脸"));
        assert!(!a.truncated);
    }

    #[test]
    fn post_tts_hides_dialogue_and_keeps_ambient_note() {
        let mut r = request();
        r.post_tts = true;
        let plan = compile(&r).unwrap();
        assert!(!plan.positive.contains("别过来"));
        assert!(plan.positive.contains("台词后配音"));
        assert!(plan.positive.contains("不生成对白或口型"));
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
        r.project.as_mut().unwrap().audience = "25-40岁女性".into();
        r.project.as_mut().unwrap().structure = "三幕式".into();
        let plan = compile(&r).unwrap();
        assert!(plan.positive.contains("失忆侦探在雨夜追查自己的过去"));
        assert!(plan.positive.contains("冷蓝霓虹与湿润反光"));
        assert!(plan.positive.contains("雨夜天台 | 霓虹地下通道"));
        assert!(plan.positive.contains("侧逆光与霓虹反射；青蓝、琥珀、暗红"));
        assert!(plan.positive.contains("低频 synth 与雨声"));
        assert!(plan.positive.contains("必须遵守：保持主角左眉疤痕一致"));
        assert!(plan.negative.contains("卡通化"));
        // 非视觉项目设定不能污染图片/视频提示词。
        assert!(!plan.positive.contains("25-40岁女性"));
        assert!(!plan.positive.contains("三幕式"));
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
