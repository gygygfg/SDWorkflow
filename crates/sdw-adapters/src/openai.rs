//! OpenAI-compatible 本地模型网关。
//!
//! 只做协议适配：chat/completions 与 images/generations。base_url 是否允许
//! 由网关安全边界校验：显式 loopback 本地模型允许，私网/元数据地址拒绝。

use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use serde_json::{json, Value};

use sdw_app::ports::{
    AgentModel, AgentReply, GatewayError, GeneratedMedia, ImageEditRequest, MediaRequest,
    ModelGateway, ModelRoute, Transcription, TranscriptionRequest, UsageStats, VisionRequest,
    VisionResult,
};
use sdw_domain::agent::{AgentMessage, AgentRole, ToolCall, ToolSpec};
use sdw_domain::job::JobKind;

use crate::{decode_data_url, reference_images};

use crate::model_route_guard::{validate_model_endpoint, validate_model_url};

pub struct OpenAiGateway {
    http: reqwest::Client,
}

impl Default for OpenAiGateway {
    fn default() -> Self {
        Self::new()
    }
}

impl OpenAiGateway {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { http }
    }

    async fn post(
        &self,
        route: &ModelRoute,
        path: &str,
        body: &Value,
    ) -> Result<(u16, String), GatewayError> {
        validate_model_endpoint(&route.base_url).await?;
        let base = route.base_url.trim_end_matches('/');
        let url = format!("{base}/{path}");
        let mut request = self
            .http
            .post(url)
            .timeout(Duration::from_secs(route.timeout_secs))
            .json(body);

        if let Some(env_name) = &route.api_key_env {
            let key = std::env::var(env_name)
                .map_err(|_| GatewayError::Failed(format!("缺少模型密钥环境变量 {env_name}")))?;
            if !key.trim().is_empty() {
                request = request.bearer_auth(key);
            }
        }

        let response = request
            .send()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("模型请求失败: {e}")))?;
        let status = response.status().as_u16();
        let text = response
            .text()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("读取模型响应失败: {e}")))?;
        Ok((status, text))
    }

    async fn get(&self, route: &ModelRoute, path: &str) -> Result<(u16, String), GatewayError> {
        validate_model_endpoint(&route.base_url).await?;
        let base = route.base_url.trim_end_matches('/');
        let mut request = self
            .http
            .get(format!("{base}/{path}"))
            .timeout(Duration::from_secs(route.timeout_secs));
        if let Some(env_name) = &route.api_key_env {
            let key = std::env::var(env_name)
                .map_err(|_| GatewayError::Failed(format!("缺少模型密钥环境变量 {env_name}")))?;
            if !key.trim().is_empty() {
                request = request.bearer_auth(key);
            }
        }
        let response = request
            .send()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("模型查询失败: {e}")))?;
        let status = response.status().as_u16();
        let text = response
            .text()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("读取模型响应失败: {e}")))?;
        Ok((status, text))
    }
}

#[async_trait]
impl ModelGateway for OpenAiGateway {
    async fn chat(
        &self,
        route: &ModelRoute,
        prompt: &str,
        max_tokens: u64,
    ) -> Result<String, GatewayError> {
        Ok(self.chat_impl(route, prompt, max_tokens).await?.0)
    }

    async fn chat_with_usage(
        &self,
        route: &ModelRoute,
        prompt: &str,
        max_tokens: u64,
    ) -> Result<(String, UsageStats), GatewayError> {
        self.chat_impl(route, prompt, max_tokens).await
    }

    async fn vision(
        &self,
        route: &ModelRoute,
        request: &VisionRequest,
    ) -> Result<VisionResult, GatewayError> {
        let encoded = base64::engine::general_purpose::STANDARD.encode(&request.bytes);
        let data_url = format!("data:{};base64,{}", request.mime, encoded);
        let body = json!({
            "model": route.model,
            "messages": [{
                "role": "user",
                "content": [
                    { "type": "text", "text": request.prompt },
                    { "type": "image_url", "image_url": { "url": data_url } }
                ]
            }],
            "temperature": 0.2,
            "max_tokens": request.max_tokens.max(1)
        });
        let (status, text) = self.post(route, "chat/completions", &body).await?;
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!(
                "视觉分析 HTTP {status}: {}",
                brief(&text)
            )));
        }
        let value: Value = serde_json::from_str(&text)
            .map_err(|e| GatewayError::Failed(format!("视觉分析响应不是 JSON: {e}")))?;
        let content = value
            .get("choices")
            .and_then(|v| v.get(0))
            .and_then(|v| v.get("message"))
            .and_then(|v| v.get("content"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| GatewayError::Failed("视觉分析响应缺少 content".into()))?;
        Ok(VisionResult {
            text: content.to_string(),
            usage: usage_from(&value),
        })
    }

    async fn transcribe(
        &self,
        route: &ModelRoute,
        request: &TranscriptionRequest,
    ) -> Result<Transcription, GatewayError> {
        validate_model_endpoint(&route.base_url).await?;
        let base = route.base_url.trim_end_matches('/');
        let part = reqwest::multipart::Part::bytes(request.bytes.clone())
            .file_name(request.filename.clone())
            .mime_str(&request.mime)
            .map_err(|e| GatewayError::Failed(format!("音频 MIME 不合法: {e}")))?;
        let mut form = reqwest::multipart::Form::new()
            .text("model", route.model.clone())
            .text(
                "response_format",
                if request.segments {
                    "verbose_json"
                } else {
                    "json"
                },
            )
            .part("file", part);
        if let Some(language) = &request.language {
            form = form.text("language", language.clone());
        }
        if let Some(prompt) = &request.prompt {
            form = form.text("prompt", prompt.clone());
        }
        let mut http_request = self
            .http
            .post(format!("{base}/audio/transcriptions"))
            .timeout(Duration::from_secs(route.timeout_secs))
            .multipart(form);
        if let Some(env_name) = &route.api_key_env {
            let key = std::env::var(env_name)
                .map_err(|_| GatewayError::Failed(format!("缺少模型密钥环境变量 {env_name}")))?;
            if !key.trim().is_empty() {
                http_request = http_request.bearer_auth(key);
            }
        }
        let response = http_request
            .send()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("语音转写请求失败: {e}")))?;
        let status = response.status().as_u16();
        let text = response
            .text()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("读取语音转写响应失败: {e}")))?;
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!(
                "语音转写 HTTP {status}: {}",
                brief(&text)
            )));
        }
        let value: Value = serde_json::from_str(&text)
            .map_err(|e| GatewayError::Failed(format!("语音转写响应不是 JSON: {e}")))?;
        let transcript = value
            .get("text")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| GatewayError::Failed("语音转写响应缺少 text".into()))?;
        let seconds = value
            .get("duration")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            .max(0.0);
        let segments = value
            .get("segments")
            .and_then(Value::as_array)
            .map(|segments| {
                segments
                    .iter()
                    .filter_map(|segment| {
                        let start = segment.get("start").and_then(Value::as_f64)?;
                        let end = segment.get("end").and_then(Value::as_f64)?;
                        let text = segment.get("text").and_then(Value::as_str)?.trim();
                        if text.is_empty() || end <= start {
                            return None;
                        }
                        Some(sdw_app::ports::TranscriptionSegment {
                            start,
                            end,
                            text: text.to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(Transcription {
            text: transcript.to_string(),
            seconds,
            segments,
        })
    }

    async fn media(
        &self,
        route: &ModelRoute,
        request: &MediaRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        match request.kind {
            JobKind::Image => self.generate_image(route, request).await,
            JobKind::Video => self.generate_video(route, request).await,
            JobKind::Audio => self.generate_audio(route, request).await,
            _ => Err(GatewayError::Unavailable(
                "OpenAI-compatible 只支持 image/video/audio 生成".into(),
            )),
        }
    }

    async fn edit_image(
        &self,
        route: &ModelRoute,
        request: &ImageEditRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        self.edit_image_impl(route, request).await
    }
}

impl OpenAiGateway {
    async fn chat_impl(
        &self,
        route: &ModelRoute,
        prompt: &str,
        max_tokens: u64,
    ) -> Result<(String, UsageStats), GatewayError> {
        let body = json!({
            "model": route.model,
            "messages": [{ "role": "user", "content": prompt }],
            "temperature": 0.7,
            "max_tokens": max_tokens.max(1)
        });
        let (status, text) = self.post(route, "chat/completions", &body).await?;
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!(
                "模型 HTTP {status}: {}",
                brief(&text)
            )));
        }
        let value: Value = serde_json::from_str(&text)
            .map_err(|e| GatewayError::Failed(format!("模型响应不是 JSON: {e}")))?;
        let content = value
            .get("choices")
            .and_then(|v| v.get(0))
            .and_then(|v| v.get("message"))
            .and_then(|v| v.get("content"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                GatewayError::Failed("模型响应缺少 choices[0].message.content".into())
            })?;
        Ok((content.to_string(), usage_from(&value)))
    }

    async fn generate_image(
        &self,
        route: &ModelRoute,
        request: &MediaRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        let refs = reference_images(&request.options);
        if !refs.is_empty() {
            let mut images = Vec::new();
            for reference in refs.into_iter().take(10) {
                let Some((bytes, mime)) = decode_data_url(&reference.image_url) else {
                    return Err(GatewayError::Failed(
                        "OpenAI 兼容参考图必须是 data URL".into(),
                    ));
                };
                if !mime.starts_with("image/") {
                    return Err(GatewayError::Failed(format!(
                        "参考图必须是图片（当前 {mime}）"
                    )));
                }
                images.push((bytes, mime));
            }
            return self
                .post_images_edit(
                    route,
                    &request.prompt,
                    request.width,
                    request.height,
                    &request.options,
                    images,
                    None,
                )
                .await;
        }
        let mut body = json!({
            "model": route.model,
            "prompt": request.prompt,
            "n": 1,
            "size": request.size(),
            "response_format": "b64_json"
        });
        if let Some(seed) = request.options.get("seed").and_then(Value::as_u64) {
            body["seed"] = json!(seed);
        }
        let (status, text) = self.post(route, "images/generations", &body).await?;
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!(
                "模型 HTTP {status}: {}",
                brief(&text)
            )));
        }
        let value: Value = serde_json::from_str(&text)
            .map_err(|e| GatewayError::Failed(format!("模型响应不是 JSON: {e}")))?;
        let bytes = decode_first_media(&value, route, "图片").await?;
        Ok(GeneratedMedia {
            bytes,
            mime: "image/png".into(),
            usage: UsageStats::default(),
        })
    }

    /// 局部重绘：OpenAI-compatible `POST /images/edits`（multipart）。
    async fn edit_image_impl(
        &self,
        route: &ModelRoute,
        request: &ImageEditRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        validate_model_endpoint(&route.base_url).await?;
        if !request.mime.starts_with("image/") {
            return Err(GatewayError::Failed(format!(
                "局部重绘底图必须是图片（当前 {}）",
                request.mime
            )));
        }
        let refs = reference_images(&request.options);
        let mut images = Vec::new();
        if refs.is_empty() {
            images.push((request.bytes.clone(), request.mime.clone()));
        } else {
            for reference in refs.into_iter().take(10) {
                let Some((bytes, mime)) = decode_data_url(&reference.image_url) else {
                    return Err(GatewayError::Failed(
                        "OpenAI 兼容参考图必须是 data URL".into(),
                    ));
                };
                if !mime.starts_with("image/") {
                    return Err(GatewayError::Failed(format!(
                        "参考图必须是图片（当前 {mime}）"
                    )));
                }
                images.push((bytes, mime));
            }
        }
        self.post_images_edit(
            route,
            &request.prompt,
            request.width,
            request.height,
            &request.options,
            images,
            request.mask.as_ref(),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn post_images_edit(
        &self,
        route: &ModelRoute,
        prompt: &str,
        width: u32,
        height: u32,
        options: &Value,
        images: Vec<(Vec<u8>, String)>,
        mask: Option<&sdw_app::ports::AssetBytes>,
    ) -> Result<GeneratedMedia, GatewayError> {
        validate_model_endpoint(&route.base_url).await?;
        let base = route.base_url.trim_end_matches('/');
        let multiple = images.len() > 1;
        let mut form = reqwest::multipart::Form::new()
            .text("model", route.model.clone())
            .text("prompt", prompt.to_string())
            .text("n", "1")
            .text("size", format!("{width}x{height}"))
            .text("response_format", "b64_json");
        for (bytes, mime) in images {
            let part = reqwest::multipart::Part::bytes(bytes)
                .file_name(format!("image.{}", image_extension(&mime)))
                .mime_str(&mime)
                .map_err(|e| GatewayError::Failed(format!("底图 MIME 不合法: {e}")))?;
            form = if multiple {
                form.part("image[]", part)
            } else {
                form.part("image", part)
            };
        }
        if let Some(seed) = options.get("seed").and_then(Value::as_u64) {
            form = form.text("seed", seed.to_string());
        }
        if let Some(mask) = mask {
            if !mask.mime.starts_with("image/") {
                return Err(GatewayError::Failed(format!(
                    "遮罩必须是图片（当前 {}）",
                    mask.mime
                )));
            }
            let part = reqwest::multipart::Part::bytes(mask.bytes.clone())
                .file_name(format!("mask.{}", image_extension(&mask.mime)))
                .mime_str(&mask.mime)
                .map_err(|e| GatewayError::Failed(format!("遮罩 MIME 不合法: {e}")))?;
            form = form.part("mask", part);
        }
        let mut http_request = self
            .http
            .post(format!("{base}/images/edits"))
            .timeout(Duration::from_secs(route.timeout_secs))
            .multipart(form);
        if let Some(env_name) = &route.api_key_env {
            let key = std::env::var(env_name)
                .map_err(|_| GatewayError::Failed(format!("缺少模型密钥环境变量 {env_name}")))?;
            if !key.trim().is_empty() {
                http_request = http_request.bearer_auth(key);
            }
        }
        let response = http_request
            .send()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("图片编辑请求失败: {e}")))?;
        let status = response.status().as_u16();
        let text = response
            .text()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("读取图片编辑响应失败: {e}")))?;
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!(
                "图片编辑 HTTP {status}: {}",
                brief(&text)
            )));
        }
        let value: Value = serde_json::from_str(&text)
            .map_err(|e| GatewayError::Failed(format!("图片编辑响应不是 JSON: {e}")))?;
        let bytes = decode_first_media(&value, route, "图片").await?;
        Ok(GeneratedMedia {
            bytes,
            mime: "image/png".into(),
            usage: UsageStats::default(),
        })
    }

    /// 视频生成。
    ///
    /// 协议由 `models.video.options.video_protocol` 决定：
    /// - `sync`：只调用 `videos/generations`（本地网关对称接口）；
    /// - `async`：只走官方 Sora 风格 `POST /videos` 提交 + `GET /videos/:id` 轮询；
    /// - `auto`（默认）：先试同步，404/405 时回退异步。
    async fn generate_video(
        &self,
        route: &ModelRoute,
        request: &MediaRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        match video_protocol(route) {
            "async" => self.generate_video_async(route, request).await,
            "sync" => match self.generate_video_sync(route, request).await? {
                Some(media) => Ok(media),
                None => Err(GatewayError::Failed(
                    "provider 没有同步 videos/generations 接口（HTTP 404/405），\
                     且 video_protocol=sync；可改成 async 或 auto"
                        .into(),
                )),
            },
            _ => match self.generate_video_sync(route, request).await? {
                Some(media) => Ok(media),
                None => self.generate_video_async(route, request).await,
            },
        }
    }

    /// 同步接口；返回 `Ok(None)` 表示该 provider 没有这个路由（404/405）。
    async fn generate_video_sync(
        &self,
        route: &ModelRoute,
        request: &MediaRequest,
    ) -> Result<Option<GeneratedMedia>, GatewayError> {
        let mut body = json!({
            "model": route.model,
            "prompt": request.prompt,
            "n": 1,
            "size": request.size(),
            "seconds": request.duration_s,
            "fps": request.fps,
            "response_format": "b64_json"
        });
        if let Some(seed) = request.options.get("seed").and_then(Value::as_u64) {
            body["seed"] = json!(seed);
        }
        apply_first_frame(&mut body, route, request);
        apply_last_frame(&mut body, route, request);
        let (status, text) = self.post(route, "videos/generations", &body).await?;
        if matches!(status, 404 | 405) {
            return Ok(None);
        }
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!(
                "模型 HTTP {status}: {}",
                brief(&text)
            )));
        }
        let value: Value = serde_json::from_str(&text)
            .map_err(|e| GatewayError::Failed(format!("模型响应不是 JSON: {e}")))?;
        let bytes = decode_first_media(&value, route, "视频").await?;
        let mime = value
            .get("data")
            .and_then(|v| v.get(0))
            .and_then(|v| v.get("mime_type"))
            .and_then(Value::as_str)
            .filter(|mime| mime.starts_with("video/"))
            .unwrap_or("video/mp4")
            .to_string();
        Ok(Some(GeneratedMedia {
            bytes,
            mime,
            usage: UsageStats {
                media_seconds: request.duration_s.max(0.0),
                ..UsageStats::default()
            },
        }))
    }

    /// 官方 Sora 风格异步协议：`POST /videos` 提交，轮询 `GET /videos/:id`，
    /// 完成后从 `url` 或 `GET /videos/:id/content` 下载。
    async fn generate_video_async(
        &self,
        route: &ModelRoute,
        request: &MediaRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        let mut body = json!({
            "model": route.model,
            "prompt": request.prompt,
            "size": request.size(),
            "seconds": request.duration_s.round().max(1.0) as u64
        });
        if let Some(seed) = request.options.get("seed").and_then(Value::as_u64) {
            body["seed"] = json!(seed);
        }
        apply_first_frame(&mut body, route, request);
        apply_last_frame(&mut body, route, request);
        let (status, text) = self.post(route, "videos", &body).await?;
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!(
                "视频提交 HTTP {status}: {}",
                brief(&text)
            )));
        }
        let created: Value = serde_json::from_str(&text)
            .map_err(|e| GatewayError::Failed(format!("视频提交响应不是 JSON: {e}")))?;
        let id = created
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| GatewayError::Failed("视频提交响应缺少 id".into()))?;

        let poll_ms = route
            .options
            .get("video_poll_interval_ms")
            .and_then(Value::as_u64)
            .unwrap_or(2000)
            .clamp(250, 30_000);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(route.timeout_secs.max(1));
        loop {
            if tokio::time::Instant::now() >= deadline {
                return Err(GatewayError::Failed(format!(
                    "视频生成超时（{} 秒）：{id}",
                    route.timeout_secs
                )));
            }
            tokio::time::sleep(Duration::from_millis(poll_ms)).await;
            let (status, text) = self.get(route, &format!("videos/{id}")).await?;
            if !(200..300).contains(&status) {
                return Err(GatewayError::Failed(format!(
                    "视频状态查询 HTTP {status}: {}",
                    brief(&text)
                )));
            }
            let value: Value = serde_json::from_str(&text)
                .map_err(|e| GatewayError::Failed(format!("视频状态响应不是 JSON: {e}")))?;
            let state = value
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            match state.as_str() {
                "completed" | "succeeded" | "ready" => {
                    let bytes = match video_url(&value) {
                        Some(url) => download_media(route, url).await?,
                        None => self.download_video_content(route, id).await?,
                    };
                    let seconds = value
                        .get("seconds")
                        .or_else(|| value.get("duration"))
                        .and_then(Value::as_f64)
                        .unwrap_or(request.duration_s)
                        .max(0.0);
                    return Ok(GeneratedMedia {
                        bytes,
                        mime: "video/mp4".into(),
                        usage: UsageStats {
                            media_seconds: seconds,
                            ..UsageStats::default()
                        },
                    });
                }
                "failed" | "cancelled" | "canceled" | "error" => {
                    let detail = value
                        .get("error")
                        .map(|error| {
                            error
                                .get("message")
                                .and_then(Value::as_str)
                                .map(str::to_string)
                                .unwrap_or_else(|| error.to_string())
                        })
                        .unwrap_or_else(|| state.clone());
                    return Err(GatewayError::Failed(format!("视频生成失败: {detail}")));
                }
                _ => {}
            }
        }
    }

    async fn download_video_content(
        &self,
        route: &ModelRoute,
        id: &str,
    ) -> Result<Vec<u8>, GatewayError> {
        validate_model_endpoint(&route.base_url).await?;
        let base = route.base_url.trim_end_matches('/');
        let mut request = self
            .http
            .get(format!("{base}/videos/{id}/content"))
            .timeout(Duration::from_secs(route.timeout_secs));
        if let Some(env_name) = &route.api_key_env {
            let key = std::env::var(env_name)
                .map_err(|_| GatewayError::Failed(format!("缺少模型密钥环境变量 {env_name}")))?;
            if !key.trim().is_empty() {
                request = request.bearer_auth(key);
            }
        }
        let response = request
            .send()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("视频下载失败: {e}")))?;
        if !response.status().is_success() {
            return Err(GatewayError::Failed(format!(
                "视频下载 HTTP {}",
                response.status().as_u16()
            )));
        }
        read_limited(response, MAX_MEDIA_BYTES).await
    }

    /// OpenAI-compatible TTS：`audio/speech` 返回二进制音频。
    ///
    /// `voice` / `format` / `speed` / `instructions` 从作业输入读取，缺省
    /// alloy / mp3 / 1.0。单次响应上限 256 MB。
    async fn generate_audio(
        &self,
        route: &ModelRoute,
        request: &MediaRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        validate_model_endpoint(&route.base_url).await?;
        let options = &request.options;
        let format = options
            .get("format")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("mp3")
            .to_ascii_lowercase();
        let voice = options
            .get("voice")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("alloy");
        let speed = options
            .get("speed")
            .and_then(Value::as_f64)
            .unwrap_or(1.0)
            .clamp(0.25, 4.0);
        let mut body = json!({
            "model": route.model,
            "input": request.prompt,
            "voice": voice,
            "response_format": format,
            "speed": speed
        });
        if let Some(instructions) = options
            .get("instructions")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            body["instructions"] = json!(instructions);
        }

        let base = route.base_url.trim_end_matches('/');
        let mut http_request = self
            .http
            .post(format!("{base}/audio/speech"))
            .timeout(Duration::from_secs(route.timeout_secs))
            .json(&body);
        if let Some(env_name) = &route.api_key_env {
            let key = std::env::var(env_name)
                .map_err(|_| GatewayError::Failed(format!("缺少模型密钥环境变量 {env_name}")))?;
            if !key.trim().is_empty() {
                http_request = http_request.bearer_auth(key);
            }
        }
        let response = http_request
            .send()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("模型音频请求失败: {e}")))?;
        if !response.status().is_success() {
            let status = response.status().as_u16();
            let text = response.text().await.unwrap_or_default();
            return Err(GatewayError::Failed(format!(
                "模型 HTTP {status}: {}",
                brief(&text)
            )));
        }
        let mime = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(|value| value.split(';').next().unwrap_or(value).trim().to_string())
            .filter(|mime| mime.starts_with("audio/"))
            .unwrap_or_else(|| audio_mime(&format).to_string());
        let bytes = read_limited(response, MAX_MEDIA_BYTES).await?;
        Ok(GeneratedMedia {
            bytes,
            mime,
            usage: UsageStats {
                characters: request.prompt.chars().count() as u64,
                ..UsageStats::default()
            },
        })
    }
}

const MAX_MEDIA_BYTES: usize = 256 * 1024 * 1024;

/// 首帧：执行器已经把素材转成 data URL，这里按 provider 配置的字段名发送。
/// 默认 `first_frame_image`；官方 Sora 异步接口字段不同，可通过
/// `models.video.options.video_first_frame_field` 覆盖。
fn apply_first_frame(body: &mut Value, route: &ModelRoute, request: &MediaRequest) {
    let Some(image) = request
        .options
        .get("first_frame_image")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|image| !image.is_empty())
    else {
        return;
    };
    let field = route
        .options
        .get("video_first_frame_field")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|field| !field.is_empty())
        .unwrap_or("first_frame_image");
    body[field] = Value::String(image.to_string());
}

/// 末帧字段同样支持覆盖：`models.video.options.video_last_frame_field`。
fn apply_last_frame(body: &mut Value, route: &ModelRoute, request: &MediaRequest) {
    let Some(image) = request
        .options
        .get("last_frame_image")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|image| !image.is_empty())
    else {
        return;
    };
    let field = route
        .options
        .get("video_last_frame_field")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|field| !field.is_empty())
        .unwrap_or("last_frame_image");
    body[field] = Value::String(image.to_string());
}

fn video_protocol(route: &ModelRoute) -> &str {
    route
        .options
        .get("video_protocol")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("auto")
}

fn video_url(value: &Value) -> Option<&str> {
    value
        .get("url")
        .or_else(|| value.get("download_url"))
        .or_else(|| value.get("content_url"))
        .or_else(|| {
            value
                .get("data")
                .and_then(|v| v.get(0))
                .and_then(|v| v.get("url"))
        })
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// 读取 OpenAI `usage`：`prompt_tokens` / `completion_tokens`。
fn usage_from(value: &Value) -> UsageStats {
    let usage = value.get("usage");
    UsageStats {
        prompt_tokens: usage
            .and_then(|u| u.get("prompt_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0),
        completion_tokens: usage
            .and_then(|u| u.get("completion_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0),
        ..UsageStats::default()
    }
}

fn audio_mime(format: &str) -> &'static str {
    match format {
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "opus" => "audio/ogg",
        "ogg" => "audio/ogg",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "pcm" => "audio/L16",
        _ => "audio/mpeg",
    }
}

async fn decode_first_media(
    value: &Value,
    route: &ModelRoute,
    label: &str,
) -> Result<Vec<u8>, GatewayError> {
    let item = value
        .get("data")
        .and_then(|v| v.get(0))
        .ok_or_else(|| GatewayError::Failed(format!("模型响应缺少 data[0].{label}")))?;
    if let Some(encoded) = item.get("b64_json").and_then(Value::as_str) {
        return base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|e| GatewayError::Failed(format!("模型 {label} base64 解码失败: {e}")));
    }
    if let Some(url) = item.get("url").and_then(Value::as_str) {
        return download_media(route, url).await;
    }
    Err(GatewayError::Failed(format!(
        "模型响应缺少 data[0].b64_json 或 data[0].url（{label}）"
    )))
}

async fn download_media(route: &ModelRoute, raw: &str) -> Result<Vec<u8>, GatewayError> {
    // 兼容绝对 URL 和 provider 返回的相对路径（相对 base_url）。
    let base = format!("{}/", route.base_url.trim_end_matches('/'));
    let resolved = reqwest::Url::parse(&base)
        .and_then(|base| base.join(raw))
        .map_err(|e| GatewayError::Failed(format!("模型返回的媒体地址不合法: {e}")))?;
    let url = validate_model_url(resolved.as_str()).await?;
    let response = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(route.timeout_secs.max(1)))
        .redirect(reqwest::redirect::Policy::limited(3))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
        .get(url)
        .send()
        .await
        .map_err(|e| GatewayError::Unavailable(format!("下载生成结果失败: {e}")))?;
    if !response.status().is_success() {
        return Err(GatewayError::Failed(format!(
            "下载生成结果 HTTP {}",
            response.status().as_u16()
        )));
    }
    read_limited(response, MAX_MEDIA_BYTES).await
}

async fn read_limited(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, GatewayError> {
    if response
        .content_length()
        .map(|len| len > limit as u64)
        .unwrap_or(false)
    {
        return Err(GatewayError::Failed("生成结果超过大小限制".into()));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| GatewayError::Unavailable(format!("读取生成结果失败: {e}")))?
    {
        if bytes.len() + chunk.len() > limit {
            return Err(GatewayError::Failed("生成结果超过大小限制".into()));
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.is_empty() {
        return Err(GatewayError::Failed("生成结果为空".into()));
    }
    Ok(bytes)
}

#[async_trait]
impl AgentModel for OpenAiGateway {
    async fn chat(
        &self,
        route: &ModelRoute,
        messages: &[AgentMessage],
        tools: &[ToolSpec],
        max_output_tokens: u64,
    ) -> Result<AgentReply, GatewayError> {
        let mut body = json!({
            "model": route.model,
            "messages": messages.iter().map(message_json).collect::<Vec<_>>(),
            "temperature": 0.7,
            "max_tokens": max_output_tokens.max(1)
        });
        if !tools.is_empty() {
            body["tools"] = json!(tools.iter().map(tool_spec_json).collect::<Vec<_>>());
            body["tool_choice"] = json!("auto");
        }

        let (status, text) = self.post(route, "chat/completions", &body).await?;
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!(
                "模型 HTTP {status}: {}",
                brief(&text)
            )));
        }
        let value: Value = serde_json::from_str(&text)
            .map_err(|e| GatewayError::Failed(format!("模型响应不是 JSON: {e}")))?;
        let message = value
            .get("choices")
            .and_then(|v| v.get(0))
            .and_then(|v| v.get("message"))
            .ok_or_else(|| GatewayError::Failed("模型响应缺少 choices[0].message".into()))?;

        let content = message
            .get("content")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let mut tool_calls = Vec::new();
        if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
            for call in calls {
                tool_calls.push(parse_tool_call(call)?);
            }
        }

        if content.is_none() && tool_calls.is_empty() {
            return Err(GatewayError::Failed(
                "模型响应既没有 content 也没有 tool_calls".into(),
            ));
        }
        Ok(AgentReply {
            content,
            tool_calls,
            usage: usage_from(&value),
        })
    }
}

fn message_json(message: &AgentMessage) -> Value {
    match message.role {
        AgentRole::Tool => json!({
            "role": "tool",
            "tool_call_id": message.tool_call_id,
            "content": message.content
        }),
        AgentRole::Assistant => {
            let mut value = json!({
                "role": "assistant",
                "content": if message.content.trim().is_empty() {
                    Value::Null
                } else {
                    json!(message.content)
                }
            });
            if !message.tool_calls.is_empty() {
                value["tool_calls"] = json!(message
                    .tool_calls
                    .iter()
                    .map(tool_call_json)
                    .collect::<Vec<_>>());
            }
            value
        }
        _ => json!({
            "role": message.role.as_str(),
            "content": message.content
        }),
    }
}

fn tool_call_json(call: &ToolCall) -> Value {
    json!({
        "id": call.id,
        "type": "function",
        "function": {
            "name": call.name,
            "arguments": call.arguments.to_string()
        }
    })
}

fn tool_spec_json(spec: &ToolSpec) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": spec.name,
            "description": spec.description,
            "parameters": spec.parameters
        }
    })
}

fn parse_tool_call(call: &Value) -> Result<ToolCall, GatewayError> {
    let function = call
        .get("function")
        .ok_or_else(|| GatewayError::Failed("tool_call 缺少 function".into()))?;
    let id = call
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| GatewayError::Failed("tool_call 缺少 id".into()))?;
    let name = function
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| GatewayError::Failed("tool_call 缺少 function.name".into()))?;
    let arguments = match function.get("arguments") {
        Some(Value::String(raw)) if raw.trim().is_empty() => json!({}),
        Some(Value::String(raw)) => serde_json::from_str(raw)
            .map_err(|e| GatewayError::Failed(format!("tool_call 参数不是 JSON: {e}")))?,
        Some(value @ Value::Object(_)) => value.clone(),
        Some(_) => {
            return Err(GatewayError::Failed(
                "tool_call 参数必须是 JSON 对象或字符串".into(),
            ))
        }
        None => json!({}),
    };
    ToolCall::new(id, name, arguments)
        .map_err(|e| GatewayError::Failed(format!("tool_call 不合法: {e}")))
}

fn brief(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return "响应体为空".into();
    }
    trimmed.chars().take(300).collect::<String>()
}

/// 图片 MIME → 上传文件名扩展名（OpenAI edits 只认几种常见图片格式）。
fn image_extension(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "png",
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::body::Bytes;
    use axum::extract::{Path, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde_json::json;

    use super::*;

    #[derive(Clone)]
    struct Mock {
        status: StatusCode,
        response: Value,
        requests: Arc<Mutex<Vec<(Value, HeaderMap)>>>,
    }

    async fn handler(
        State(mock): State<Mock>,
        headers: HeaderMap,
        Json(body): Json<Value>,
    ) -> (StatusCode, Json<Value>) {
        mock.requests.lock().unwrap().push((body, headers));
        (mock.status, Json(mock.response.clone()))
    }

    async fn server(status: StatusCode, response: Value) -> (String, Arc<Mock>) {
        let mock = Arc::new(Mock {
            status,
            response,
            requests: Arc::new(Mutex::new(Vec::new())),
        });
        let app = Router::new()
            .route("/v1/chat/completions", post(handler))
            .route("/v1/images/generations", post(handler))
            .route("/v1/videos/generations", post(handler))
            .with_state((*mock).clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}/v1"), mock)
    }

    fn media_request(prompt: &str, kind: JobKind) -> MediaRequest {
        MediaRequest {
            kind,
            prompt: prompt.into(),
            count: 1,
            width: 1280,
            height: 720,
            fps: 24,
            duration_s: 6.0,
            options: json!({}),
        }
    }

    fn route(base_url: &str) -> ModelRoute {
        ModelRoute {
            provider: "openai_compatible".into(),
            base_url: base_url.into(),
            model: "local".into(),
            api_key_env: None,
            timeout_secs: 5,
            options: json!({}),
        }
    }

    #[tokio::test]
    async fn chat_maps_request_and_response() {
        let (base, mock) = server(
            StatusCode::OK,
            json!({"choices":[{"message":{"content":"hello"}}]}),
        )
        .await;
        let gateway = OpenAiGateway::new();
        let text = ModelGateway::chat(&gateway, &route(&base), "say hi", 1000)
            .await
            .unwrap();
        assert_eq!(text, "hello");
        let requests = mock.requests.lock().unwrap();
        assert_eq!(requests[0].0["model"], "local");
        assert_eq!(requests[0].0["messages"][0]["content"], "say hi");
        assert_eq!(requests[0].0["max_tokens"], 1000);
    }

    #[tokio::test]
    async fn image_decodes_b64() {
        let encoded = base64::engine::general_purpose::STANDARD.encode(b"png-bytes");
        let (base, _mock) = server(StatusCode::OK, json!({"data":[{"b64_json": encoded}]})).await;
        let gateway = OpenAiGateway::new();
        let image = gateway
            .media(&route(&base), &media_request("cat", JobKind::Image))
            .await
            .unwrap();
        assert_eq!(image.bytes, b"png-bytes");
        assert_eq!(image.mime, "image/png");
    }

    #[tokio::test]
    async fn image_edit_uploads_image_and_mask_multipart() {
        async fn edit_handler(
            State(captured): State<Arc<Mutex<String>>>,
            bytes: Bytes,
        ) -> Json<Value> {
            *captured.lock().unwrap() = String::from_utf8_lossy(&bytes).to_string();
            let encoded = base64::engine::general_purpose::STANDARD.encode(b"edited-png");
            Json(json!({"data":[{"b64_json": encoded}]}))
        }
        let captured = Arc::new(Mutex::new(String::new()));
        let app = Router::new()
            .route("/v1/images/edits", post(edit_handler))
            .with_state(captured.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let gateway = OpenAiGateway::new();
        let result = gateway
            .edit_image(
                &route(&format!("http://{addr}/v1")),
                &ImageEditRequest {
                    bytes: b"base-png".to_vec(),
                    mime: "image/png".into(),
                    mask: Some(sdw_app::ports::AssetBytes {
                        bytes: b"mask-png".to_vec(),
                        mime: "image/png".into(),
                    }),
                    prompt: "把背景换成夜空".into(),
                    width: 1024,
                    height: 768,
                    options: json!({}),
                },
            )
            .await
            .unwrap();
        assert_eq!(result.bytes, b"edited-png");
        assert_eq!(result.mime, "image/png");
        let body = captured.lock().unwrap().clone();
        assert!(body.contains("name=\"prompt\""));
        assert!(body.contains("把背景换成夜空"));
        assert!(body.contains("name=\"image\""));
        assert!(body.contains("filename=\"image.png\""));
        assert!(body.contains("base-png"));
        assert!(body.contains("name=\"mask\""));
        assert!(body.contains("filename=\"mask.png\""));
        assert!(body.contains("mask-png"));
        assert!(body.contains("1024x768"));
    }

    #[tokio::test]
    async fn video_decodes_b64_with_request_params() {
        let encoded = base64::engine::general_purpose::STANDARD.encode(b"mp4-bytes");
        let (base, mock) = server(
            StatusCode::OK,
            json!({"data":[{"b64_json": encoded, "mime_type": "video/mp4"}]}),
        )
        .await;
        let gateway = OpenAiGateway::new();
        let video = gateway
            .media(&route(&base), &media_request("海浪", JobKind::Video))
            .await
            .unwrap();
        assert_eq!(video.bytes, b"mp4-bytes");
        assert_eq!(video.mime, "video/mp4");
        let requests = mock.requests.lock().unwrap();
        assert_eq!(requests[0].0["model"], "local");
        assert_eq!(requests[0].0["size"], "1280x720");
        assert_eq!(requests[0].0["seconds"], 6.0);
        assert_eq!(requests[0].0["fps"], 24);
    }

    #[derive(Clone)]
    struct BytesMock {
        status: StatusCode,
        content_type: &'static str,
        bytes: Vec<u8>,
        requests: Arc<Mutex<Vec<Value>>>,
    }

    async fn bytes_handler(
        State(mock): State<BytesMock>,
        Json(body): Json<Value>,
    ) -> (StatusCode, HeaderMap, Vec<u8>) {
        mock.requests.lock().unwrap().push(body);
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::CONTENT_TYPE,
            mock.content_type.parse().unwrap(),
        );
        (mock.status, headers, mock.bytes.clone())
    }

    async fn bytes_server(
        path: &'static str,
        content_type: &'static str,
        bytes: &[u8],
    ) -> (String, Arc<BytesMock>) {
        let mock = Arc::new(BytesMock {
            status: StatusCode::OK,
            content_type,
            bytes: bytes.to_vec(),
            requests: Arc::new(Mutex::new(Vec::new())),
        });
        let app = Router::new()
            .route(path, post(bytes_handler))
            .with_state((*mock).clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}/v1"), mock)
    }

    #[tokio::test]
    async fn audio_tts_maps_voice_format_and_returns_binary() {
        let (base, mock) = bytes_server("/v1/audio/speech", "audio/wav", b"wav-bytes").await;
        let gateway = OpenAiGateway::new();
        let mut request = media_request("读这句话", JobKind::Audio);
        request.options =
            json!({"voice": "nova", "format": "wav", "speed": 1.2, "instructions": "calm"});
        let audio = gateway.media(&route(&base), &request).await.unwrap();
        assert_eq!(audio.bytes, b"wav-bytes");
        assert_eq!(audio.mime, "audio/wav");
        let requests = mock.requests.lock().unwrap();
        assert_eq!(requests[0]["model"], "local");
        assert_eq!(requests[0]["input"], "读这句话");
        assert_eq!(requests[0]["voice"], "nova");
        assert_eq!(requests[0]["response_format"], "wav");
        assert_eq!(requests[0]["speed"], 1.2);
        assert_eq!(requests[0]["instructions"], "calm");
    }

    #[tokio::test]
    async fn audio_without_content_type_falls_back_to_format() {
        let (base, _) = bytes_server("/v1/audio/speech", "application/octet-stream", b"mp3").await;
        let gateway = OpenAiGateway::new();
        let audio = gateway
            .media(&route(&base), &media_request("hi", JobKind::Audio))
            .await
            .unwrap();
        assert_eq!(audio.mime, "audio/mpeg");
    }

    #[derive(Clone)]
    struct VideoMock {
        submitted: Arc<Mutex<Vec<Value>>>,
        polls: Arc<Mutex<u32>>,
        mode: &'static str,
    }

    async fn video_submit(
        State(mock): State<VideoMock>,
        Json(body): Json<Value>,
    ) -> (StatusCode, Json<Value>) {
        mock.submitted.lock().unwrap().push(body);
        (
            StatusCode::OK,
            Json(json!({"id": "vid-1", "status": "queued", "progress": 0})),
        )
    }

    async fn video_status(
        State(mock): State<VideoMock>,
        Path(id): Path<String>,
    ) -> (StatusCode, Json<Value>) {
        let mut polls = mock.polls.lock().unwrap();
        *polls += 1;
        match mock.mode {
            "failed" => (
                StatusCode::OK,
                Json(json!({
                    "id": id,
                    "status": "failed",
                    "error": {"message": "内容审核未通过"}
                })),
            ),
            "stuck" => (
                StatusCode::OK,
                Json(json!({"id": id, "status": "queued", "progress": 0})),
            ),
            _ if *polls < 2 => (
                StatusCode::OK,
                Json(json!({"id": id, "status": "in_progress", "progress": 50})),
            ),
            _ => (
                StatusCode::OK,
                Json(json!({"id": id, "status": "completed", "progress": 100, "seconds": 4})),
            ),
        }
    }

    async fn video_content() -> impl IntoResponse {
        (
            [(axum::http::header::CONTENT_TYPE, "video/mp4")],
            b"mp4-async".as_slice(),
        )
    }

    async fn video_sync_unsupported() -> (StatusCode, Json<Value>) {
        (StatusCode::NOT_FOUND, Json(json!({"error": "not found"})))
    }

    async fn async_video_server(sync_404: bool, mode: &'static str) -> (String, VideoMock) {
        let mock = VideoMock {
            submitted: Arc::new(Mutex::new(Vec::new())),
            polls: Arc::new(Mutex::new(0)),
            mode,
        };
        let mut app = Router::new()
            .route("/v1/videos", post(video_submit))
            .route("/v1/videos/:id", get(video_status))
            .route("/v1/videos/:id/content", get(video_content));
        if sync_404 {
            app = app.route("/v1/videos/generations", post(video_sync_unsupported));
        }
        let app = app.with_state(mock.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}/v1"), mock)
    }

    #[tokio::test]
    async fn async_video_submits_polls_and_downloads_content() {
        let (base, mock) = async_video_server(false, "complete").await;
        let mut route = route(&base);
        route.options = json!({"video_protocol": "async", "video_poll_interval_ms": 10});
        let gateway = OpenAiGateway::new();
        let video = gateway
            .media(&route, &media_request("海浪", JobKind::Video))
            .await
            .unwrap();
        assert_eq!(video.bytes, b"mp4-async");
        assert_eq!(video.mime, "video/mp4");
        // provider 回报的实际时长优先于请求时长。
        assert_eq!(video.usage.media_seconds, 4.0);
        let submitted = mock.submitted.lock().unwrap();
        assert_eq!(submitted[0]["size"], "1280x720");
        assert_eq!(submitted[0]["seconds"], 6);
    }

    #[tokio::test]
    async fn auto_protocol_falls_back_to_async_when_sync_route_is_missing() {
        let (base, _mock) = async_video_server(true, "complete").await;
        let mut route = route(&base);
        route.options = json!({"video_poll_interval_ms": 10});
        let gateway = OpenAiGateway::new();
        let video = gateway
            .media(&route, &media_request("海浪", JobKind::Video))
            .await
            .unwrap();
        assert_eq!(video.bytes, b"mp4-async");
    }

    #[tokio::test]
    async fn async_video_provider_failure_is_reported() {
        let (base, _mock) = async_video_server(false, "failed").await;
        let mut route = route(&base);
        route.options = json!({"video_protocol": "async", "video_poll_interval_ms": 10});
        let gateway = OpenAiGateway::new();
        let error = gateway
            .media(&route, &media_request("海浪", JobKind::Video))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("内容审核未通过"), "{error}");
    }

    #[tokio::test]
    async fn async_video_timeout_is_reported() {
        let (base, _mock) = async_video_server(false, "stuck").await;
        let mut route = route(&base);
        route.timeout_secs = 1;
        route.options = json!({"video_protocol": "async", "video_poll_interval_ms": 250});
        let gateway = OpenAiGateway::new();
        let error = gateway
            .media(&route, &media_request("海浪", JobKind::Video))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("超时"), "{error}");
    }

    #[tokio::test]
    async fn sync_protocol_does_not_silently_fall_back() {
        let (base, _mock) = async_video_server(true, "complete").await;
        let mut route = route(&base);
        route.options = json!({"video_protocol": "sync"});
        let gateway = OpenAiGateway::new();
        let error = gateway
            .media(&route, &media_request("海浪", JobKind::Video))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("video_protocol=sync"), "{error}");
    }

    #[tokio::test]
    async fn chat_reports_real_token_usage_when_provider_returns_it() {
        let (base, _mock) = server(
            StatusCode::OK,
            json!({
                "choices": [{"message": {"content": "hello"}}],
                "usage": {"prompt_tokens": 123, "completion_tokens": 45}
            }),
        )
        .await;
        let gateway = OpenAiGateway::new();
        let (text, usage) = gateway
            .chat_with_usage(&route(&base), "say hi", 1000)
            .await
            .unwrap();
        assert_eq!(text, "hello");
        assert_eq!(usage.prompt_tokens, 123);
        assert_eq!(usage.completion_tokens, 45);
    }

    async fn transcribe_handler(
        State(body): State<Arc<Mutex<String>>>,
        bytes: Bytes,
    ) -> Json<Value> {
        *body.lock().unwrap() = String::from_utf8_lossy(&bytes).to_string();
        Json(json!({
            "text": "你好，世界",
            "duration": 12.5,
            "segments": [
                {"start": 0.0, "end": 1.5, "text": "你好"},
                {"start": 1.5, "end": 3.0, "text": "世界"}
            ]
        }))
    }

    #[tokio::test]
    async fn vision_sends_data_url_and_parses_text() {
        let (base, mock) = server(
            StatusCode::OK,
            json!({
                "choices": [{"message": {"content": "画面里有一只猫"}}],
                "usage": {"prompt_tokens": 200, "completion_tokens": 20}
            }),
        )
        .await;
        let gateway = OpenAiGateway::new();
        let result = gateway
            .vision(
                &route(&base),
                &VisionRequest {
                    bytes: b"png-bytes".to_vec(),
                    mime: "image/png".into(),
                    prompt: "描述画面".into(),
                    max_tokens: 200,
                },
            )
            .await
            .unwrap();
        assert_eq!(result.text, "画面里有一只猫");
        assert_eq!(result.usage.prompt_tokens, 200);
        let requests = mock.requests.lock().unwrap();
        assert_eq!(
            requests[0].0["messages"][0]["content"][0]["text"],
            "描述画面"
        );
        assert_eq!(
            requests[0].0["messages"][0]["content"][1]["image_url"]["url"],
            "data:image/png;base64,cG5nLWJ5dGVz"
        );
    }

    #[tokio::test]
    async fn transcription_uploads_multipart_and_parses_text() {
        let captured = Arc::new(Mutex::new(String::new()));
        let app = Router::new()
            .route("/v1/audio/transcriptions", post(transcribe_handler))
            .with_state(captured.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let gateway = OpenAiGateway::new();
        let result = gateway
            .transcribe(
                &route(&format!("http://{addr}/v1")),
                &TranscriptionRequest {
                    bytes: b"wav-bytes".to_vec(),
                    filename: "voice.wav".into(),
                    mime: "audio/wav".into(),
                    language: Some("zh".into()),
                    prompt: Some("短剧台词".into()),
                    segments: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(result.text, "你好，世界");
        assert_eq!(result.seconds, 12.5);
        assert_eq!(result.segments.len(), 2);
        assert_eq!(result.segments[1].text, "世界");
        let body = captured.lock().unwrap();
        assert!(body.contains("name=\"model\""), "{body}");
        assert!(
            body.contains("name=\"file\"; filename=\"voice.wav\""),
            "{body}"
        );
        assert!(body.contains("name=\"language\""), "{body}");
        assert!(body.contains("短剧台词"), "{body}");
        assert!(body.contains("wav-bytes"), "{body}");
    }

    #[tokio::test]
    async fn video_first_frame_uses_configurable_field() {
        let encoded = base64::engine::general_purpose::STANDARD.encode(b"mp4");
        let (base, mock) = server(
            StatusCode::OK,
            json!({"data":[{"b64_json": encoded, "mime_type": "video/mp4"}]}),
        )
        .await;
        let mut route = route(&base);
        route.options = json!({"video_first_frame_field": "image"});
        let mut request = media_request("海浪", JobKind::Video);
        request.options = json!({"first_frame_image": "data:image/png;base64,AA"});
        let gateway = OpenAiGateway::new();
        gateway.media(&route, &request).await.unwrap();
        let requests = mock.requests.lock().unwrap();
        assert_eq!(requests[0].0["image"], "data:image/png;base64,AA");
        assert!(requests[0].0.get("first_frame_image").is_none());
    }

    #[tokio::test]
    async fn video_last_frame_uses_configurable_field() {
        let encoded = base64::engine::general_purpose::STANDARD.encode(b"mp4");
        let (base, mock) = server(
            StatusCode::OK,
            json!({"data":[{"b64_json": encoded, "mime_type": "video/mp4"}]}),
        )
        .await;
        let mut route = route(&base);
        route.options = json!({"video_last_frame_field": "tail"});
        let mut request = media_request("海浪", JobKind::Video);
        request.options = json!({"last_frame_image": "data:image/png;base64,BB"});
        let gateway = OpenAiGateway::new();
        gateway.media(&route, &request).await.unwrap();
        let requests = mock.requests.lock().unwrap();
        assert_eq!(requests[0].0["tail"], "data:image/png;base64,BB");
        assert!(requests[0].0.get("last_frame_image").is_none());
    }

    #[tokio::test]
    async fn video_downloads_url_result() {
        let bytes = Arc::new(b"mp4-from-url".to_vec());
        let app = Router::new()
            .route(
                "/v1/videos/generations",
                post(|Json(_body): Json<Value>| async move {
                    Json(json!({"data":[{"url": "/v1/file.mp4", "mime_type": "video/mp4"}]}))
                }),
            )
            .route(
                "/v1/file.mp4",
                get({
                    let bytes = bytes.clone();
                    move || {
                        let bytes = bytes.clone();
                        async move {
                            (
                                [(axum::http::header::CONTENT_TYPE, "video/mp4")],
                                (*bytes).clone(),
                            )
                        }
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let gateway = OpenAiGateway::new();
        let video = gateway
            .media(
                &route(&format!("http://{addr}/v1")),
                &media_request("url", JobKind::Video),
            )
            .await
            .unwrap();
        assert_eq!(video.bytes, b"mp4-from-url");
        assert_eq!(video.mime, "video/mp4");
    }

    #[tokio::test]
    async fn non_2xx_and_missing_content_are_failures() {
        let (base, _) = server(StatusCode::INTERNAL_SERVER_ERROR, json!({"error":"boom"})).await;
        let gateway = OpenAiGateway::new();
        assert!(matches!(
            ModelGateway::chat(&gateway, &route(&base), "x", 1000)
                .await
                .unwrap_err(),
            GatewayError::Failed(_)
        ));

        let (base, _) = server(StatusCode::OK, json!({"choices":[]})).await;
        assert!(matches!(
            ModelGateway::chat(&gateway, &route(&base), "x", 1000)
                .await
                .unwrap_err(),
            GatewayError::Failed(_)
        ));
    }

    #[tokio::test]
    async fn agent_chat_sends_tools_and_parses_tool_calls() {
        let (base, mock) = server(
            StatusCode::OK,
            json!({"choices":[{"message":{
                "content": null,
                "tool_calls":[{
                    "id":"call_1",
                    "type":"function",
                    "function":{"name":"project_list","arguments":"{\"limit\":5}"}
                }]
            }}]}),
        )
        .await;
        let gateway = OpenAiGateway::new();
        let session_id = sdw_domain::ids::AgentSessionId::new();
        let messages = vec![
            AgentMessage::system(session_id, "sys"),
            AgentMessage::user(session_id, "hi").unwrap(),
        ];
        let tools = vec![ToolSpec {
            name: "project_list".into(),
            description: "列出工程".into(),
            parameters: json!({"type": "object"}),
        }];
        let reply = AgentModel::chat(&gateway, &route(&base), &messages, &tools, 1000)
            .await
            .unwrap();
        assert!(reply.content.is_none());
        assert_eq!(reply.tool_calls[0].name, "project_list");
        assert_eq!(reply.tool_calls[0].arguments["limit"], 5);

        let requests = mock.requests.lock().unwrap();
        let sent = &requests[0].0;
        assert_eq!(sent["tools"][0]["function"]["name"], "project_list");
        assert_eq!(sent["tool_choice"], "auto");
        assert_eq!(sent["messages"][0]["role"], "system");
        assert_eq!(sent["max_tokens"], 1000);
    }

    #[tokio::test]
    async fn agent_chat_serializes_tool_history() {
        let (base, mock) = server(
            StatusCode::OK,
            json!({"choices":[{"message":{"content":"完成"}}]}),
        )
        .await;
        let gateway = OpenAiGateway::new();
        let session_id = sdw_domain::ids::AgentSessionId::new();
        let call = ToolCall::new("call_1", "project_list", json!({})).unwrap();
        let messages = vec![
            AgentMessage::assistant(session_id, "", vec![call]).unwrap(),
            AgentMessage::tool(session_id, "call_1", "[{\"id\":\"p\"}]").unwrap(),
        ];
        let reply = AgentModel::chat(&gateway, &route(&base), &messages, &[], 1000)
            .await
            .unwrap();
        assert_eq!(reply.content.as_deref(), Some("完成"));
        assert!(reply.tool_calls.is_empty());

        let requests = mock.requests.lock().unwrap();
        let sent = &requests[0].0;
        assert_eq!(sent["messages"][0]["content"], Value::Null);
        assert_eq!(
            sent["messages"][0]["tool_calls"][0]["function"]["arguments"],
            "{}"
        );
        assert_eq!(sent["messages"][1]["role"], "tool");
        assert_eq!(sent["messages"][1]["tool_call_id"], "call_1");
        assert!(sent.get("tools").is_none());
    }

    #[tokio::test]
    async fn agent_chat_rejects_malformed_tool_arguments() {
        let (base, _) = server(
            StatusCode::OK,
            json!({"choices":[{"message":{"content":null,"tool_calls":[{
                "id":"c1",
                "function":{"name":"project_list","arguments":"not json"}
            }]}}]}),
        )
        .await;
        let gateway = OpenAiGateway::new();
        let session_id = sdw_domain::ids::AgentSessionId::new();
        let messages = vec![AgentMessage::user(session_id, "hi").unwrap()];
        let err = AgentModel::chat(&gateway, &route(&base), &messages, &[], 1000)
            .await
            .unwrap_err();
        assert!(matches!(err, GatewayError::Failed(_)));

        // 参数已经是对象时直接接受。
        let (base, _) = server(
            StatusCode::OK,
            json!({"choices":[{"message":{"content":null,"tool_calls":[{
                "id":"c1",
                "function":{"name":"project_list","arguments":{"limit":2}}
            }]}}]}),
        )
        .await;
        let reply = AgentModel::chat(&gateway, &route(&base), &messages, &[], 1000)
            .await
            .unwrap();
        assert_eq!(reply.tool_calls[0].arguments["limit"], 2);
    }

    #[tokio::test]
    async fn api_key_env_becomes_bearer_header() {
        let (base, mock) = server(
            StatusCode::OK,
            json!({"choices":[{"message":{"content":"ok"}}]}),
        )
        .await;
        let env_name = format!("SDW_TEST_KEY_{}", uuid::Uuid::new_v4().simple());
        std::env::set_var(&env_name, "secret");
        let mut r = route(&base);
        r.api_key_env = Some(env_name.clone());
        let gateway = OpenAiGateway::new();
        ModelGateway::chat(&gateway, &r, "x", 1000).await.unwrap();
        std::env::remove_var(&env_name);
        let requests = mock.requests.lock().unwrap();
        assert_eq!(
            requests[0]
                .1
                .get("authorization")
                .unwrap()
                .to_str()
                .unwrap(),
            "Bearer secret"
        );
    }
}
