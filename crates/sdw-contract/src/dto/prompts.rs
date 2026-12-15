use serde::{Deserialize, Serialize};

use sdw_domain::ids::{CharacterId, ProjectId};
use sdw_domain::prompt::{
    PromptCharacter, PromptDialogue, PromptLanguage, PromptPlan, PromptProvider, PromptRequest,
    PromptSectionKey,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CompilePromptRequest {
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
    /// 使用角色卡时的工程；`character_ids` 非空时必须提供。
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    /// 角色卡 id：服务端展开成 `characters` 里的外貌/服装/一致性字段。
    #[serde(default)]
    pub character_ids: Vec<CharacterId>,
    /// 风格卡 id：服务端把 image_prompt 追加到 style，并把 negative 合并进负面词。
    #[serde(default)]
    pub style_id: Option<String>,
}

impl From<CompilePromptRequest> for PromptRequest {
    fn from(value: CompilePromptRequest) -> Self {
        Self {
            provider: value.provider,
            language: value.language,
            subject: value.subject,
            action: value.action,
            camera: value.camera,
            lighting: value.lighting,
            mood: value.mood,
            location: value.location,
            style: value.style,
            characters: value.characters,
            dialogue: value.dialogue,
            negative: value.negative,
            duration_ms: value.duration_ms,
            aspect_ratio: value.aspect_ratio,
            max_chars: value.max_chars,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PromptSectionResponse {
    pub key: PromptSectionKey,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PromptPlanResponse {
    pub provider: PromptProvider,
    pub positive: String,
    pub negative: String,
    pub sections: Vec<PromptSectionResponse>,
    pub truncated: bool,
}

impl From<&PromptPlan> for PromptPlanResponse {
    fn from(plan: &PromptPlan) -> Self {
        Self {
            provider: plan.provider,
            positive: plan.positive.clone(),
            negative: plan.negative.clone(),
            sections: plan
                .sections
                .iter()
                .map(|section| PromptSectionResponse {
                    key: section.key,
                    text: section.text.clone(),
                })
                .collect(),
            truncated: plan.truncated,
        }
    }
}

impl From<PromptPlan> for PromptPlanResponse {
    fn from(plan: PromptPlan) -> Self {
        PromptPlanResponse::from(&plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_converts_and_response_keeps_sections() {
        let req: CompilePromptRequest = serde_json::from_value(serde_json::json!({
            "provider": "generic",
            "language": "en",
            "subject": "a cat"
        }))
        .unwrap();
        let plan = sdw_domain::prompt::compile(&req.into()).unwrap();
        let response = PromptPlanResponse::from(&plan);
        let json = serde_json::to_value(response).unwrap();
        assert_eq!(json["provider"], "generic");
        assert_eq!(json["sections"][0]["key"], "subject");
        assert!(json["positive"].as_str().unwrap().contains("a cat"));
    }
}
