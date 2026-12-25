//! 按 route.provider 分发到具体网关。

use async_trait::async_trait;

use sdw_app::ports::{
    AgentModel, AgentReply, GatewayError, GeneratedMedia, MediaRequest, ModelGateway, ModelRoute,
};
use sdw_domain::agent::{AgentMessage, ToolSpec};
use sdw_domain::job::JobKind;

use crate::ark::ArkGateway;
use crate::bailian::BailianGateway;
use crate::comfyui::ComfyUiGateway;
use crate::minimax::MiniMaxGateway;
use crate::openai::OpenAiGateway;

fn call_mode(route: &ModelRoute) -> Option<&str> {
    route
        .options
        .get("call_mode")
        .or_else(|| route.options.get("call_method"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn ensure_call_mode(
    route: &ModelRoute,
    allowed: &[&str],
    feature: &str,
) -> Result<(), GatewayError> {
    let Some(mode) = call_mode(route) else {
        return Ok(());
    };
    if allowed.contains(&mode) {
        return Ok(());
    }
    Err(GatewayError::Unavailable(format!(
        "模型调用方式 {mode} 不支持{feature}（需要 {}）",
        allowed.join(" / ")
    )))
}

pub struct CompositeGateway {
    openai: OpenAiGateway,
    comfy: ComfyUiGateway,
    minimax: MiniMaxGateway,
    ark: ArkGateway,
    bailian: BailianGateway,
}

impl Default for CompositeGateway {
    fn default() -> Self {
        Self::new()
    }
}

impl CompositeGateway {
    pub fn new() -> Self {
        Self {
            openai: OpenAiGateway::new(),
            comfy: ComfyUiGateway::new(),
            minimax: MiniMaxGateway::new(),
            ark: ArkGateway::new(),
            bailian: BailianGateway::new(),
        }
    }
}

#[async_trait]
impl AgentModel for CompositeGateway {
    async fn chat(
        &self,
        route: &ModelRoute,
        messages: &[AgentMessage],
        tools: &[ToolSpec],
        max_output_tokens: u64,
    ) -> Result<AgentReply, GatewayError> {
        ensure_call_mode(route, &["chat_completions"], "Agent 对话")?;
        match route.provider.as_str() {
            "openai_compatible" | "bailian" | "ark" | "minimax" | "deepseek" => {
                AgentModel::chat(&self.openai, route, messages, tools, max_output_tokens).await
            }
            "comfyui" => Err(GatewayError::Unavailable(
                "ComfyUI 不支持对话工具调用".into(),
            )),
            other => Err(GatewayError::Unavailable(format!(
                "未知模型 provider: {other}"
            ))),
        }
    }
}

#[async_trait]
impl ModelGateway for CompositeGateway {
    async fn chat(
        &self,
        route: &ModelRoute,
        prompt: &str,
        max_tokens: u64,
    ) -> Result<String, GatewayError> {
        ensure_call_mode(route, &["chat_completions"], "文本对话")?;
        match route.provider.as_str() {
            "comfyui" => self.comfy.chat(route, prompt, max_tokens).await,
            "openai_compatible" | "bailian" | "ark" | "minimax" | "deepseek" => {
                ModelGateway::chat(&self.openai, route, prompt, max_tokens).await
            }
            other => Err(GatewayError::Unavailable(format!(
                "未知模型 provider: {other}"
            ))),
        }
    }

    async fn chat_with_usage(
        &self,
        route: &ModelRoute,
        prompt: &str,
        max_tokens: u64,
    ) -> Result<(String, sdw_app::ports::UsageStats), GatewayError> {
        ensure_call_mode(route, &["chat_completions"], "文本对话")?;
        match route.provider.as_str() {
            "comfyui" => Ok((
                self.comfy.chat(route, prompt, max_tokens).await?,
                sdw_app::ports::UsageStats::default(),
            )),
            "openai_compatible" | "bailian" | "ark" | "minimax" | "deepseek" => {
                self.openai.chat_with_usage(route, prompt, max_tokens).await
            }
            other => Err(GatewayError::Unavailable(format!(
                "未知模型 provider: {other}"
            ))),
        }
    }

    async fn vision(
        &self,
        route: &ModelRoute,
        request: &sdw_app::ports::VisionRequest,
    ) -> Result<sdw_app::ports::VisionResult, GatewayError> {
        ensure_call_mode(route, &["chat_completions"], "视觉分析")?;
        match route.provider.as_str() {
            "openai_compatible" | "bailian" | "ark" | "minimax" | "deepseek" => {
                self.openai.vision(route, request).await
            }
            "comfyui" => Err(GatewayError::Unavailable("ComfyUI 不支持视觉分析".into())),
            other => Err(GatewayError::Unavailable(format!(
                "未知模型 provider: {other}"
            ))),
        }
    }

    async fn transcribe(
        &self,
        route: &ModelRoute,
        request: &sdw_app::ports::TranscriptionRequest,
    ) -> Result<sdw_app::ports::Transcription, GatewayError> {
        ensure_call_mode(route, &["audio_transcriptions"], "语音转写")?;
        match route.provider.as_str() {
            "openai_compatible" | "bailian" | "ark" | "minimax" | "deepseek" => {
                self.openai.transcribe(route, request).await
            }
            "comfyui" => Err(GatewayError::Unavailable("ComfyUI 不支持语音转写".into())),
            other => Err(GatewayError::Unavailable(format!(
                "未知模型 provider: {other}"
            ))),
        }
    }

    async fn media(
        &self,
        route: &ModelRoute,
        request: &MediaRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        let mode = call_mode(route);
        match request.kind {
            JobKind::Video => match mode {
                Some("ark_video_tasks") => self.ark.media(route, request).await,
                Some("minimax_video_v1" | "minimax_video_v2") => {
                    self.minimax.media(route, request).await
                }
                Some("video_async" | "video_sync") => self.openai.media(route, request).await,
                Some(other) => Err(GatewayError::Unavailable(format!(
                    "模型调用方式 {other} 不支持视频生成"
                ))),
                None => match route.provider.as_str() {
                    "comfyui" => self.comfy.media(route, request).await,
                    "ark" => self.ark.media(route, request).await,
                    "minimax" => self.minimax.media(route, request).await,
                    "openai_compatible" | "bailian" | "deepseek" => {
                        self.openai.media(route, request).await
                    }
                    other => Err(GatewayError::Unavailable(format!(
                        "未知模型 provider: {other}"
                    ))),
                },
            },
            JobKind::Image => {
                ensure_call_mode(route, &["images_generations", "images_edits"], "图片生成")?;
                match route.provider.as_str() {
                    "comfyui" => self.comfy.media(route, request).await,
                    "ark" => self.ark.media(route, request).await,
                    "bailian" => self.bailian.media(route, request).await,
                    "minimax" => self.minimax.media(route, request).await,
                    "openai_compatible" | "deepseek" => self.openai.media(route, request).await,
                    other => Err(GatewayError::Unavailable(format!(
                        "未知模型 provider: {other}"
                    ))),
                }
            }
            JobKind::Audio => {
                ensure_call_mode(route, &["audio_speech"], "音频生成")?;
                match route.provider.as_str() {
                    "comfyui" => self.comfy.media(route, request).await,
                    "openai_compatible" | "bailian" | "ark" | "minimax" | "deepseek" => {
                        self.openai.media(route, request).await
                    }
                    other => Err(GatewayError::Unavailable(format!(
                        "未知模型 provider: {other}"
                    ))),
                }
            }
            _ => Err(GatewayError::Unavailable(
                "模型网关只支持 image/video/audio 生成".into(),
            )),
        }
    }

    async fn edit_image(
        &self,
        route: &ModelRoute,
        request: &sdw_app::ports::ImageEditRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        ensure_call_mode(
            route,
            &["images_edits", "images_generations"],
            "图片局部重绘",
        )?;
        match route.provider.as_str() {
            "comfyui" => self.comfy.edit_image(route, request).await,
            "ark" => self.ark.edit_image(route, request).await,
            "bailian" => self.bailian.edit_image(route, request).await,
            "minimax" => self.minimax.edit_image(route, request).await,
            "openai_compatible" | "deepseek" => self.openai.edit_image(route, request).await,
            other => Err(GatewayError::Unavailable(format!(
                "未知模型 provider: {other}"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use sdw_app::ports::{AssetBytes, ImageEditRequest};

    fn route(provider: &str) -> ModelRoute {
        ModelRoute {
            provider: provider.into(),
            base_url: "http://127.0.0.1:1".into(),
            model: "m".into(),
            api_key_env: None,
            timeout_secs: 1,
            options: json!({}),
        }
    }

    fn edit() -> ImageEditRequest {
        ImageEditRequest {
            bytes: b"png".to_vec(),
            mime: "image/png".into(),
            mask: Some(AssetBytes {
                bytes: b"mask".to_vec(),
                mime: "image/png".into(),
            }),
            prompt: "换成夜空".into(),
            width: 512,
            height: 512,
            options: json!({}),
        }
    }

    /// 组合网关必须把 edit_image 转发给 ComfyUI；漏转发时会落到 trait 默认的
    /// “不支持图片局部重绘”，生产机上就是这条报错。
    #[tokio::test]
    async fn edit_image_is_forwarded_to_comfyui() {
        let gateway = CompositeGateway::new();
        let error = gateway
            .edit_image(&route("comfyui"), &edit())
            .await
            .unwrap_err();
        assert!(
            matches!(error, GatewayError::Failed(ref message) if message.contains("workflow")),
            "unexpected: {error:?}"
        );
    }

    #[tokio::test]
    async fn edit_image_rejects_unknown_provider() {
        let gateway = CompositeGateway::new();
        let error = gateway
            .edit_image(&route("nope"), &edit())
            .await
            .unwrap_err();
        assert!(matches!(error, GatewayError::Unavailable(_)));
    }

    #[tokio::test]
    async fn call_mode_rejects_incompatible_embedding_route_before_network() {
        let gateway = CompositeGateway::new();
        let mut route = route("bailian");
        route.options = json!({"call_mode": "embeddings"});
        let error = ModelGateway::chat(&gateway, &route, "hello", 16)
            .await
            .unwrap_err();
        assert!(
            matches!(error, GatewayError::Unavailable(ref message) if message.contains("embeddings")),
            "unexpected: {error:?}"
        );
        let request = MediaRequest {
            kind: JobKind::Video,
            prompt: "hello".into(),
            count: 1,
            width: 1280,
            height: 720,
            fps: 24,
            duration_s: 5.0,
            options: json!({}),
        };
        let error = gateway.media(&route, &request).await.unwrap_err();
        assert!(matches!(error, GatewayError::Unavailable(_)));
    }

    #[tokio::test]
    async fn ark_image_generation_uses_ark_gateway() {
        let gateway = CompositeGateway::new();
        let mut route = route("ark");
        route.base_url = "https://ark.example/v1".into();
        let request = MediaRequest {
            kind: JobKind::Image,
            prompt: "hello".into(),
            count: 1,
            width: 1024,
            height: 1024,
            fps: 24,
            duration_s: 5.0,
            options: json!({}),
        };
        let error = gateway.media(&route, &request).await.unwrap_err();
        assert!(
            matches!(error, GatewayError::Unavailable(ref message) if message.contains("火山方舟")),
            "unexpected: {error:?}"
        );
    }
    /// MiniMax 图片生成/编辑必须走 MiniMaxGateway，不能落到 OpenAI-compatible 网关。
    #[tokio::test]
    async fn minimax_image_media_and_edit_are_routed_to_minimax_gateway() {
        let gateway = CompositeGateway::new();
        let mut route = route("minimax");
        route.model = "MiniMax-H3".into();
        route.api_key_env = Some("SDW_TEST_COMPOSITE_MINIMAX_KEY".into());
        let error = gateway
            .media(
                &route,
                &MediaRequest {
                    kind: JobKind::Image,
                    prompt: "测试".into(),
                    count: 1,
                    width: 512,
                    height: 512,
                    fps: 0,
                    duration_s: 0.0,
                    options: json!({}),
                },
            )
            .await
            .unwrap_err();
        assert!(
            format!("{error:?}").contains("MiniMax 图片模型"),
            "{error:?}"
        );
        let error = gateway.edit_image(&route, &edit()).await.unwrap_err();
        assert!(
            format!("{error:?}").contains("MiniMax 图片模型"),
            "{error:?}"
        );
    }
}
