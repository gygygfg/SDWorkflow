//! 按 route.provider 分发到具体网关。

use async_trait::async_trait;

use sdw_app::ports::{
    AgentModel, AgentReply, GatewayError, GeneratedMedia, MediaRequest, ModelGateway, ModelRoute,
};
use sdw_domain::agent::{AgentMessage, ToolSpec};

use crate::comfyui::ComfyUiGateway;
use crate::minimax::MiniMaxGateway;
use crate::openai::OpenAiGateway;

pub struct CompositeGateway {
    openai: OpenAiGateway,
    comfy: ComfyUiGateway,
    minimax: MiniMaxGateway,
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
        match route.provider.as_str() {
            "openai_compatible" => {
                AgentModel::chat(&self.openai, route, messages, tools, max_output_tokens).await
            }
            "comfyui" => Err(GatewayError::Unavailable(
                "ComfyUI 不支持对话工具调用".into(),
            )),
            "minimax" => Err(GatewayError::Unavailable("MiniMax 网关只做视频生成".into())),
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
        match route.provider.as_str() {
            "comfyui" => self.comfy.chat(route, prompt, max_tokens).await,
            "minimax" => self.minimax.chat(route, prompt, max_tokens).await,
            "openai_compatible" => {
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
        match route.provider.as_str() {
            "comfyui" => Ok((
                self.comfy.chat(route, prompt, max_tokens).await?,
                sdw_app::ports::UsageStats::default(),
            )),
            "openai_compatible" => self.openai.chat_with_usage(route, prompt, max_tokens).await,
            "minimax" => {
                self.minimax
                    .chat_with_usage(route, prompt, max_tokens)
                    .await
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
        match route.provider.as_str() {
            "openai_compatible" => self.openai.vision(route, request).await,
            "comfyui" => Err(GatewayError::Unavailable("ComfyUI 不支持视觉分析".into())),
            "minimax" => Err(GatewayError::Unavailable("MiniMax 网关只做视频生成".into())),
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
        match route.provider.as_str() {
            "openai_compatible" => self.openai.transcribe(route, request).await,
            "comfyui" => Err(GatewayError::Unavailable("ComfyUI 不支持语音转写".into())),
            "minimax" => Err(GatewayError::Unavailable("MiniMax 网关只做视频生成".into())),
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
        match route.provider.as_str() {
            "comfyui" => self.comfy.media(route, request).await,
            "openai_compatible" => self.openai.media(route, request).await,
            "minimax" => self.minimax.media(route, request).await,
            other => Err(GatewayError::Unavailable(format!(
                "未知模型 provider: {other}"
            ))),
        }
    }

    async fn edit_image(
        &self,
        route: &ModelRoute,
        request: &sdw_app::ports::ImageEditRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        match route.provider.as_str() {
            "comfyui" => self.comfy.edit_image(route, request).await,
            "openai_compatible" => self.openai.edit_image(route, request).await,
            "minimax" => Err(GatewayError::Unavailable("MiniMax 网关只做视频生成".into())),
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
}
