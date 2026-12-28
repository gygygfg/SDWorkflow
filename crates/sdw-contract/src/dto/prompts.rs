use serde::{Deserialize, Serialize};

use sdw_domain::ids::{CharacterId, ProjectId};
use sdw_domain::prompt::{
    PromptCharacter, PromptDialogue, PromptLanguage, PromptPlan, PromptProvider, PromptReference,
    PromptRequest, PromptSectionKey,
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
    #[serde(default)]
    pub shot_context: String,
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
    #[serde(default)]
    pub post_tts: bool,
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
            shot_id: value.shot_id,
            episode: value.episode,
            scene_id: value.scene_id,
            shot_size: value.shot_size,
            camera_move: value.camera_move,
            emotion: value.emotion,
            transition: value.transition,
            shot_context: value.shot_context,
            references: value.references,
            characters: value.characters,
            dialogue: value.dialogue,
            negative: value.negative,
            duration_ms: value.duration_ms,
            aspect_ratio: value.aspect_ratio,
            post_tts: value.post_tts,
            max_chars: value.max_chars,
            project: None,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct RefinePromptRequest {
    pub request: CompilePromptRequest,
    /// 迭代补充细节的轮数；默认 2，最多 3，0 表示只编译。
    #[serde(default = "default_refine_rounds")]
    pub rounds: u32,
}

fn default_refine_rounds() -> u32 {
    2
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PromptRefineRoundResponse {
    pub round: u32,
    pub focus: String,
    pub output: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PromptRefineResponse {
    /// 确定性编译结果（含项目设定、角色、风格卡、负面词）。
    pub plan: PromptPlanResponse,
    /// AI 循环细化后的最终提示词；0 轮时等于 plan.positive。
    pub prompt: String,
    pub rounds: Vec<PromptRefineRoundResponse>,
    pub model: String,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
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
