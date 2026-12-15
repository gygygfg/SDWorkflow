//! 提示词编译：把镜头、角色、台词、风格编译成稳定的 `PromptPlan`。
//!
//! 这是纯函数：不读数据库、不调模型、不看时间。provider 只决定渲染方式，
//! 不决定业务字段。这样后续接 ComfyUI / H3 / 云端模型时只加 renderer。

use serde::{Deserialize, Serialize};

use crate::error::DomainError;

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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum PromptSectionKey {
    Subject,
    Action,
    Location,
    Lighting,
    Camera,
    Mood,
    Style,
    Characters,
    Dialogue,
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
    let subject = request.subject.trim();
    if subject.is_empty() {
        return Err(DomainError::validation("提示词主体不能为空"));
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
    push_optional(&mut sections, PromptSectionKey::Action, &request.action);
    push_optional(&mut sections, PromptSectionKey::Location, &request.location);
    push_optional(&mut sections, PromptSectionKey::Lighting, &request.lighting);
    push_optional(&mut sections, PromptSectionKey::Camera, &request.camera);
    push_optional(&mut sections, PromptSectionKey::Mood, &request.mood);
    push_optional(&mut sections, PromptSectionKey::Style, &request.style);

    let characters = render_characters(&request.characters, zh);
    push_optional(&mut sections, PromptSectionKey::Characters, &characters);

    let dialogue = render_dialogue(&request.dialogue, zh);
    push_optional(&mut sections, PromptSectionKey::Dialogue, &dialogue);

    let quality = if zh {
        "高清，细节丰富，构图稳定"
    } else {
        "high quality, detailed, stable composition"
    };
    push(&mut sections, PromptSectionKey::Quality, quality);

    let positive = render_positive(request.provider, zh, &sections);
    let (positive, truncated) = match request.max_chars {
        Some(max) => truncate_chars(&positive, max),
        None => (positive, false),
    };

    let negative = render_negative(request.provider, zh, &request.negative);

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
                details.push(part);
            }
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
        (_, PromptSectionKey::Location) => {
            if zh {
                "环境"
            } else {
                "location"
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
