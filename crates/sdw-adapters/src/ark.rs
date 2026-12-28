//! 火山引擎方舟（Ark）Seedream 图片 / Seedance 视频网关。
//!
//! - 图片：`POST {base}/images/generations`，下载 URL 或解码 `b64_json`
//! - 视频提交：`POST {base}/contents/generations/tasks`
//! - 视频轮询：`GET  {base}/contents/generations/tasks/{id}`
//!
//! 密钥只从 `api_key_env` 指向的环境变量读取，不落库、不回显。

use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use serde_json::{json, Value};

use sdw_app::ports::{
    GatewayError, GeneratedMedia, ImageEditRequest, MediaRequest, ModelGateway, ModelRoute,
    UsageStats,
};
use sdw_domain::job::JobKind;

use crate::reference_images;

const MAX_MEDIA_BYTES: usize = 256 * 1024 * 1024;
const MAX_IMAGE_BYTES: usize = 48 * 1024 * 1024;

pub struct ArkGateway {
    http: reqwest::Client,
}

impl Default for ArkGateway {
    fn default() -> Self {
        Self::new()
    }
}

impl ArkGateway {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::limited(3))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { http }
    }

    fn key(route: &ModelRoute) -> Result<String, GatewayError> {
        let Some(env_name) = route.api_key_env.as_deref() else {
            return Err(GatewayError::Unavailable(
                "火山方舟需要配置 api_key_env（环境变量名，不要填 key 本身）".into(),
            ));
        };
        let key = std::env::var(env_name)
            .map_err(|_| GatewayError::Unavailable(format!("缺少模型密钥环境变量 {env_name}")))?;
        if key.trim().is_empty() {
            return Err(GatewayError::Unavailable(format!(
                "环境变量 {env_name} 为空"
            )));
        }
        Ok(key)
    }

    fn request_body(route: &ModelRoute, request: &MediaRequest) -> Value {
        let mut content = vec![json!({"type": "text", "text": request.prompt})];
        let mut frame_count = 0usize;
        if let Some(url) = option_string(route, request, "first_frame_image") {
            content.push(json!({
                "type": "image_url",
                "image_url": {"url": url},
                "role": "first_frame"
            }));
            frame_count += 1;
        }
        if let Some(url) = option_string(route, request, "last_frame_image") {
            content.push(json!({
                "type": "image_url",
                "image_url": {"url": url},
                "role": "last_frame"
            }));
            frame_count += 1;
        }
        // Seedance 2.0 多模态参考图：每张图带统一 role=reference_image，最多 9 张。
        // 只包含真正随本次请求发送的参考图，提示词中的“图N”编号与这里顺序一致。
        if frame_count == 0 {
            for reference in reference_images(&request.options).into_iter().take(9) {
                content.push(json!({
                    "type": "image_url",
                    "image_url": {"url": reference.image_url},
                    "role": "reference_image"
                }));
            }
        }
        let resolution = option_string(route, request, "resolution")
            .unwrap_or_else(|| resolution_for(request.height).to_string());
        let has_frame = option_string(route, request, "first_frame_image").is_some()
            || option_string(route, request, "last_frame_image").is_some();
        let ratio = if let Some(ratio) = option_string(route, request, "ratio") {
            ratio
        } else if has_frame {
            "adaptive".to_string()
        } else {
            option_string(route, request, "aspect_ratio")
                .unwrap_or_else(|| ratio_for(request.width, request.height).to_string())
        };
        let duration = route
            .options
            .get("duration")
            .and_then(Value::as_u64)
            .unwrap_or_else(|| request.duration_s.round().max(1.0) as u64)
            .clamp(1, 15);
        let watermark = option_bool(route, request, "watermark").unwrap_or(false);
        let mut body = json!({
            "model": route.model,
            "content": content,
            "resolution": resolution,
            "ratio": ratio,
            "duration": duration,
            "watermark": watermark
        });
        if let Some(generate_audio) = request
            .options
            .get("generate_audio")
            .and_then(Value::as_bool)
            .or_else(|| route.options.get("generate_audio").and_then(Value::as_bool))
        {
            body["generate_audio"] = json!(generate_audio);
        }
        if let Some(seed) = request.options.get("seed").and_then(Value::as_u64) {
            body["seed"] = json!(seed);
        }
        body
    }

    /// Seedream 文生图：请求 `images/generations`，返回真实图片字节。
    pub async fn generate_image(
        &self,
        route: &ModelRoute,
        request: &MediaRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        let mut body = json!({
            "model": route.model,
            "prompt": request.prompt,
            "size": request.size(),
            "response_format": "url",
            "watermark": option_bool(route, request, "watermark").unwrap_or(false),
            // 火山方舟 Seedream 显式开启官方提示词优化（默认 standard 模式）。
            "optimize_prompt_options": { "mode": "standard" }
        });
        let refs: Vec<String> = reference_images(&request.options)
            .into_iter()
            .take(14)
            .map(|reference| reference.image_url)
            .collect();
        if refs.len() == 1 {
            body["image"] = json!(refs[0]);
        } else if refs.len() > 1 {
            body["image"] = json!(refs);
        }
        if let Some(seed) = request.options.get("seed").and_then(Value::as_u64) {
            body["seed"] = json!(seed);
        }
        self.request_image(route, &body).await
    }

    /// Seedream 图生图 / 参考图编辑：仍走 `images/generations`，通过 `image`
    /// 传底图（data URL 或公网地址）。人物/姿势约束已经由执行器写进 prompt。
    pub async fn edit_image(
        &self,
        route: &ModelRoute,
        request: &ImageEditRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        if !request.mime.starts_with("image/") {
            return Err(GatewayError::Failed(format!(
                "局部重绘底图必须是图片（当前 {}）",
                request.mime
            )));
        }
        if request.mask.is_some() {
            return Err(GatewayError::Failed(
                "方舟 Seedream 图生图暂不支持遮罩参数，请去掉遮罩或改用支持局部重绘的模型".into(),
            ));
        }
        let encoded = base64::engine::general_purpose::STANDARD.encode(&request.bytes);
        let base_image_url = format!("data:{};base64,{encoded}", request.mime);
        let refs: Vec<String> = reference_images(&request.options)
            .into_iter()
            .take(14)
            .map(|reference| reference.image_url)
            .collect();
        let image_value = if refs.is_empty() {
            json!(base_image_url)
        } else if refs.len() == 1 {
            json!(refs[0])
        } else {
            json!(refs)
        };
        let watermark = request
            .options
            .get("watermark")
            .and_then(Value::as_bool)
            .or_else(|| route.options.get("watermark").and_then(Value::as_bool))
            .unwrap_or(false);
        let mut body = json!({
            "model": route.model,
            "prompt": request.prompt,
            "image": image_value,
            "size": format!("{}x{}", request.width, request.height),
            "response_format": "url",
            "watermark": watermark,
            // 图生图/参考图编辑同样显式开启官方提示词优化。
            "optimize_prompt_options": { "mode": "standard" }
        });
        if let Some(seed) = request.options.get("seed").and_then(Value::as_u64) {
            body["seed"] = json!(seed);
        }
        self.request_image(route, &body).await
    }

    async fn request_image(
        &self,
        route: &ModelRoute,
        body: &Value,
    ) -> Result<GeneratedMedia, GatewayError> {
        let key = Self::key(route)?;
        let base = route.base_url.trim_end_matches('/');
        let response = self
            .http
            .post(format!("{base}/images/generations"))
            .timeout(Duration::from_secs(route.timeout_secs.max(1)))
            .bearer_auth(&key)
            .json(body)
            .send()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("方舟图片请求失败: {e}")))?;
        let status = response.status().as_u16();
        let text = response
            .text()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("读取方舟图片响应失败: {e}")))?;
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!(
                "方舟图片生成 HTTP {status}: {}",
                brief(&text)
            )));
        }
        let value: Value = serde_json::from_str(&text)
            .map_err(|e| GatewayError::Failed(format!("方舟图片响应不是 JSON: {e}")))?;
        let item = value
            .get("data")
            .and_then(|items| items.get(0))
            .ok_or_else(|| GatewayError::Failed("方舟图片响应缺少 data[0]".into()))?;
        let declared_mime = item
            .get("mime_type")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|mime| !mime.is_empty())
            .map(str::to_string);
        if let Some(encoded) = item.get("b64_json").and_then(Value::as_str) {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .map_err(|e| GatewayError::Failed(format!("方舟图片 base64 解码失败: {e}")))?;
            if bytes.is_empty() {
                return Err(GatewayError::Failed("方舟返回了空图片".into()));
            }
            return Ok(GeneratedMedia {
                mime: declared_mime
                    .unwrap_or_else(|| sniff_image_mime(&bytes).unwrap_or("image/png").into()),
                bytes,
                usage: UsageStats::default(),
            });
        }
        let url = item
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .ok_or_else(|| {
                GatewayError::Failed("方舟图片响应缺少 data[0].url 或 data[0].b64_json".into())
            })?;
        let (bytes, response_mime) = self.download_image(url, route.timeout_secs).await?;
        Ok(GeneratedMedia {
            mime: declared_mime
                .or(response_mime)
                .or_else(|| sniff_image_mime(&bytes).map(str::to_string))
                .unwrap_or_else(|| "image/jpeg".into()),
            bytes,
            usage: UsageStats::default(),
        })
    }

    async fn download_image(
        &self,
        url: &str,
        timeout_secs: u64,
    ) -> Result<(Vec<u8>, Option<String>), GatewayError> {
        let parsed = reqwest::Url::parse(url)
            .map_err(|e| GatewayError::Failed(format!("方舟返回的图片地址不合法: {e}")))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(GatewayError::Failed(format!(
                "方舟返回的图片地址不允许: {}",
                parsed.scheme()
            )));
        }
        let response = self
            .http
            .get(parsed)
            .timeout(Duration::from_secs(timeout_secs.max(1)))
            .send()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("方舟图片下载失败: {e}")))?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!("方舟图片下载 HTTP {status}")));
        }
        if response
            .content_length()
            .is_some_and(|len| len > MAX_IMAGE_BYTES as u64)
        {
            return Err(GatewayError::Failed("方舟图片超过 48MB 上限".into()));
        }
        let mime = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(|value| value.split(';').next().unwrap_or(value).trim().to_string())
            .filter(|value| value.starts_with("image/"));
        let bytes = response
            .bytes()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("读取方舟图片失败: {e}")))?;
        if bytes.is_empty() {
            return Err(GatewayError::Failed("方舟返回了空图片".into()));
        }
        Ok((bytes.to_vec(), mime))
    }

    async fn download(&self, url: &str, timeout_secs: u64) -> Result<Vec<u8>, GatewayError> {
        let parsed = reqwest::Url::parse(url)
            .map_err(|e| GatewayError::Failed(format!("方舟返回的视频地址不合法: {e}")))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(GatewayError::Failed(format!(
                "方舟返回的视频地址不允许: {}",
                parsed.scheme()
            )));
        }
        let response = self
            .http
            .get(parsed)
            .timeout(Duration::from_secs(timeout_secs.max(1)))
            .send()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("方舟视频下载失败: {e}")))?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!("方舟视频下载 HTTP {status}")));
        }
        if response
            .content_length()
            .is_some_and(|len| len > MAX_MEDIA_BYTES as u64)
        {
            return Err(GatewayError::Failed("方舟视频超过 256MB 上限".into()));
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("读取方舟视频失败: {e}")))?;
        if bytes.is_empty() {
            return Err(GatewayError::Failed("方舟视频为空".into()));
        }
        Ok(bytes.to_vec())
    }
}

fn option_string(route: &ModelRoute, request: &MediaRequest, key: &str) -> Option<String> {
    request
        .options
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            route
                .options
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn option_bool(route: &ModelRoute, request: &MediaRequest, key: &str) -> Option<bool> {
    request
        .options
        .get(key)
        .and_then(Value::as_bool)
        .or_else(|| route.options.get(key).and_then(Value::as_bool))
}

fn resolution_for(height: u32) -> &'static str {
    if height >= 1080 {
        "1080p"
    } else if height >= 720 {
        "720p"
    } else {
        "480p"
    }
}

fn ratio_for(width: u32, height: u32) -> &'static str {
    let ratio = width.max(1) as f64 / height.max(1) as f64;
    let candidates = [
        ("21:9", 21.0 / 9.0),
        ("16:9", 16.0 / 9.0),
        ("4:3", 4.0 / 3.0),
        ("1:1", 1.0),
        ("3:4", 3.0 / 4.0),
        ("9:16", 9.0 / 16.0),
    ];
    candidates
        .into_iter()
        .min_by(|a, b| {
            (a.1 - ratio)
                .abs()
                .partial_cmp(&(b.1 - ratio).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(name, _)| name)
        .unwrap_or("16:9")
}

fn brief(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return "响应体为空".into();
    }
    let cut: String = trimmed.chars().take(300).collect();
    if trimmed.chars().count() > 300 {
        format!("{cut}…")
    } else {
        cut
    }
}

fn error_detail(error: &Value) -> String {
    let code = error.get("code").and_then(Value::as_str).unwrap_or("");
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("未知错误");
    if code.is_empty() {
        message.to_string()
    } else {
        format!("{message}（{code}）")
    }
}

fn video_url(task: &Value) -> Option<&str> {
    task.get("content")
        .and_then(|content| content.get("video_url"))
        .and_then(Value::as_str)
        .or_else(|| task.get("video_url").and_then(Value::as_str))
        .map(str::trim)
        .filter(|url| !url.is_empty())
}

fn mime_for(url: &str) -> &'static str {
    let lower = url.to_ascii_lowercase();
    let path = lower.split('?').next().unwrap_or(&lower);
    if path.ends_with(".webm") {
        "video/webm"
    } else if path.ends_with(".mov") {
        "video/quicktime"
    } else {
        "video/mp4"
    }
}

fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        Some("image/png")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

#[async_trait]
impl ModelGateway for ArkGateway {
    async fn edit_image(
        &self,
        route: &ModelRoute,
        request: &ImageEditRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        self.edit_image(route, request).await
    }

    async fn chat(
        &self,
        _route: &ModelRoute,
        _prompt: &str,
        _max_tokens: u64,
    ) -> Result<String, GatewayError> {
        Err(GatewayError::Unavailable(
            "火山方舟视频网关只做视频生成；文本/图片请走 OpenAI-compatible 分发".into(),
        ))
    }

    async fn media(
        &self,
        route: &ModelRoute,
        request: &MediaRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        if request.kind == JobKind::Image {
            return self.generate_image(route, request).await;
        }
        if request.kind != JobKind::Video {
            return Err(GatewayError::Unavailable(
                "火山方舟网关只支持图片/视频作业".into(),
            ));
        }
        let key = Self::key(route)?;
        let base = route.base_url.trim_end_matches('/');
        let body = Self::request_body(route, request);
        let response = self
            .http
            .post(format!("{base}/contents/generations/tasks"))
            .timeout(Duration::from_secs(route.timeout_secs))
            .bearer_auth(&key)
            .json(&body)
            .send()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("方舟视频提交失败: {e}")))?;
        let status = response.status().as_u16();
        let text = response
            .text()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("读取方舟响应失败: {e}")))?;
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!(
                "方舟视频提交 HTTP {status}: {}",
                brief(&text)
            )));
        }
        let created: Value = serde_json::from_str(&text)
            .map_err(|e| GatewayError::Failed(format!("方舟提交响应不是 JSON: {e}")))?;
        let task_id = created
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| GatewayError::Failed("方舟提交响应缺少任务 id".into()))?
            .to_string();

        let poll_ms = route
            .options
            .get("video_poll_interval_ms")
            .and_then(Value::as_u64)
            .unwrap_or(3000)
            .clamp(250, 30_000);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(route.timeout_secs.max(1));
        loop {
            if tokio::time::Instant::now() >= deadline {
                return Err(GatewayError::Failed(format!(
                    "方舟视频生成超时（{} 秒）：{task_id}",
                    route.timeout_secs
                )));
            }
            tokio::time::sleep(Duration::from_millis(poll_ms)).await;
            let response = self
                .http
                .get(format!("{base}/contents/generations/tasks/{task_id}"))
                .timeout(Duration::from_secs(route.timeout_secs))
                .bearer_auth(&key)
                .send()
                .await
                .map_err(|e| GatewayError::Unavailable(format!("方舟轮询失败: {e}")))?;
            let status = response.status().as_u16();
            let text = response
                .text()
                .await
                .map_err(|e| GatewayError::Unavailable(format!("读取方舟状态失败: {e}")))?;
            if !(200..300).contains(&status) {
                return Err(GatewayError::Failed(format!(
                    "方舟状态查询 HTTP {status}: {}",
                    brief(&text)
                )));
            }
            let task: Value = serde_json::from_str(&text)
                .map_err(|e| GatewayError::Failed(format!("方舟状态响应不是 JSON: {e}")))?;
            let state = task
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            match state.as_str() {
                "succeeded" | "success" | "completed" => {
                    let url = video_url(&task)
                        .ok_or_else(|| {
                            GatewayError::Failed("方舟任务成功但没有返回 content.video_url".into())
                        })?
                        .to_string();
                    let bytes = self.download(&url, route.timeout_secs).await?;
                    let seconds = task
                        .get("duration")
                        .and_then(Value::as_f64)
                        .or_else(|| {
                            task.get("usage")
                                .and_then(|usage| usage.get("output_seconds"))
                                .and_then(Value::as_f64)
                        })
                        .unwrap_or(request.duration_s)
                        .max(0.0);
                    return Ok(GeneratedMedia {
                        bytes,
                        mime: mime_for(&url).to_string(),
                        usage: UsageStats {
                            media_seconds: seconds,
                            ..UsageStats::default()
                        },
                    });
                }
                "failed" | "cancelled" | "canceled" | "error" => {
                    let detail = task
                        .get("error")
                        .map(error_detail)
                        .unwrap_or_else(|| state.clone());
                    return Err(GatewayError::Failed(format!("方舟视频生成失败: {detail}")));
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::extract::State;
    use axum::routing::{get, post};
    use axum::{Json, Router};

    use super::*;

    #[derive(Clone, Default)]
    struct Mock {
        submitted: Arc<Mutex<Vec<Value>>>,
        polls: Arc<Mutex<u32>>,
        base: Arc<Mutex<String>>,
    }

    async fn create(State(mock): State<Mock>, Json(body): Json<Value>) -> Json<Value> {
        mock.submitted.lock().unwrap().push(body);
        Json(json!({"id": "cgt-1"}))
    }

    async fn query(State(mock): State<Mock>) -> Json<Value> {
        let mut polls = mock.polls.lock().unwrap();
        *polls += 1;
        if *polls < 2 {
            return Json(json!({"id": "cgt-1", "status": "running"}));
        }
        let base = mock.base.lock().unwrap().clone();
        Json(json!({
            "id": "cgt-1",
            "status": "succeeded",
            "content": {"video_url": format!("{base}/out.mp4")},
            "duration": 5
        }))
    }

    async fn video() -> Vec<u8> {
        b"ark-mp4".to_vec()
    }

    #[derive(Clone, Default)]
    struct ImageMock {
        submitted: Arc<Mutex<Vec<Value>>>,
        base: Arc<Mutex<String>>,
    }

    async fn create_image(State(mock): State<ImageMock>, Json(body): Json<Value>) -> Json<Value> {
        mock.submitted.lock().unwrap().push(body);
        let base = mock.base.lock().unwrap().clone();
        Json(json!({"data": [{"url": format!("{base}/out.jpg")}]}))
    }

    async fn image_out() -> Vec<u8> {
        vec![0xff, 0xd8, 0xff, b'a', b'r', b'k']
    }

    async fn image_server() -> (String, Arc<ImageMock>) {
        let mock = Arc::new(ImageMock::default());
        let app = Router::new()
            .route("/api/v3/images/generations", post(create_image))
            .route("/out.jpg", get(image_out))
            .with_state((*mock).clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");
        *mock.base.lock().unwrap() = base.clone();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("{base}/api/v3"), mock)
    }

    async fn server() -> (String, Arc<Mock>) {
        let mock = Arc::new(Mock::default());
        let app = Router::new()
            .route("/api/v3/contents/generations/tasks", post(create))
            .route("/api/v3/contents/generations/tasks/:id", get(query))
            .route("/out.mp4", get(video))
            .with_state((*mock).clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");
        *mock.base.lock().unwrap() = base.clone();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("{base}/api/v3"), mock)
    }

    fn route(base: &str, env: &str) -> ModelRoute {
        ModelRoute {
            provider: "ark".into(),
            base_url: base.into(),
            model: "doubao-seedance-2-0-fast-260128".into(),
            api_key_env: Some(env.into()),
            timeout_secs: 30,
            options: json!({"video_poll_interval_ms": 10}),
        }
    }

    #[tokio::test]
    async fn submits_polls_and_downloads_video() {
        std::env::set_var("SDW_TEST_ARK_KEY", "ark-test");
        let (base, mock) = server().await;
        let request = MediaRequest {
            kind: JobKind::Video,
            prompt: "海浪拍打礁石".into(),
            count: 1,
            width: 1280,
            height: 720,
            fps: 24,
            duration_s: 5.0,
            options: json!({}),
        };
        let media = ArkGateway::new()
            .media(&route(&base, "SDW_TEST_ARK_KEY"), &request)
            .await
            .unwrap();
        assert_eq!(media.bytes, b"ark-mp4");
        assert_eq!(media.mime, "video/mp4");
        assert_eq!(media.usage.media_seconds, 5.0);
        let submitted = mock.submitted.lock().unwrap();
        let body = &submitted[0];
        assert_eq!(body["model"], "doubao-seedance-2-0-fast-260128");
        assert_eq!(body["resolution"], "720p");
        assert_eq!(body["ratio"], "16:9");
        assert_eq!(body["duration"], 5);
        assert_eq!(body["watermark"], false);
        assert_eq!(body["content"][0]["text"], "海浪拍打礁石");
    }

    #[tokio::test]
    async fn video_with_first_frame_sends_image_role_and_adaptive_ratio() {
        std::env::set_var("SDW_TEST_ARK_KEY_I2V", "ark-test");
        let (base, mock) = server().await;
        let request = MediaRequest {
            kind: JobKind::Video,
            prompt: "人物缓缓转头".into(),
            count: 1,
            width: 1280,
            height: 720,
            fps: 24,
            duration_s: 4.0,
            options: json!({
                "first_frame_image": "data:image/jpeg;base64,ZnJhbWU=",
                "generate_audio": false
            }),
        };
        ArkGateway::new()
            .media(&route(&base, "SDW_TEST_ARK_KEY_I2V"), &request)
            .await
            .unwrap();
        let submitted = mock.submitted.lock().unwrap();
        let body = &submitted[0];
        assert_eq!(body["ratio"], "adaptive");
        assert_eq!(body["duration"], 4);
        assert_eq!(body["content"][1]["type"], "image_url");
        assert_eq!(body["content"][1]["role"], "first_frame");
        assert_eq!(
            body["content"][1]["image_url"]["url"],
            "data:image/jpeg;base64,ZnJhbWU="
        );
    }

    #[tokio::test]
    async fn generates_seedream_image_and_downloads_url() {
        std::env::set_var("SDW_TEST_ARK_IMAGE_KEY", "ark-image-test");
        let (base, mock) = image_server().await;
        let route = ModelRoute {
            provider: "ark".into(),
            base_url: base,
            model: "doubao-seedream-5-0-pro-260628".into(),
            api_key_env: Some("SDW_TEST_ARK_IMAGE_KEY".into()),
            timeout_secs: 30,
            options: json!({}),
        };
        let request = MediaRequest {
            kind: JobKind::Image,
            prompt: "雨夜城市".into(),
            count: 1,
            width: 1152,
            height: 2048,
            fps: 0,
            duration_s: 0.0,
            options: json!({}),
        };
        let image = ArkGateway::new()
            .generate_image(&route, &request)
            .await
            .unwrap();
        assert_eq!(image.mime, "image/jpeg");
        assert_eq!(image.bytes, vec![0xff, 0xd8, 0xff, b'a', b'r', b'k']);
        let submitted = mock.submitted.lock().unwrap();
        let body = &submitted[0];
        assert_eq!(body["model"], "doubao-seedream-5-0-pro-260628");
        assert_eq!(body["prompt"], "雨夜城市");
        assert_eq!(body["size"], "1152x2048");
        assert_eq!(body["response_format"], "url");
        assert_eq!(body["watermark"], false);
        assert_eq!(body["optimize_prompt_options"]["mode"], "standard");
    }

    #[tokio::test]
    async fn edit_image_sends_reference_image_as_data_url() {
        std::env::set_var("SDW_TEST_ARK_EDIT_KEY", "ark-test");
        let (base, mock) = image_server().await;
        let route = ModelRoute {
            provider: "ark".into(),
            base_url: base,
            model: "doubao-seedream-5-0-flash-260915".into(),
            api_key_env: Some("SDW_TEST_ARK_EDIT_KEY".into()),
            timeout_secs: 30,
            options: json!({}),
        };
        let request = ImageEditRequest {
            bytes: vec![0xff, 0xd8, 0xff, b'i', b'm', b'g'],
            mime: "image/jpeg".into(),
            mask: None,
            prompt: "二次元化，保持人物姿势".into(),
            width: 768,
            height: 1024,
            options: json!({"seed": 7}),
        };
        let image = ArkGateway::new()
            .edit_image(&route, &request)
            .await
            .unwrap();
        assert_eq!(image.mime, "image/jpeg");
        assert_eq!(image.bytes, vec![0xff, 0xd8, 0xff, b'a', b'r', b'k']);
        let submitted = mock.submitted.lock().unwrap();
        let body = &submitted[0];
        assert_eq!(body["model"], "doubao-seedream-5-0-flash-260915");
        assert_eq!(body["prompt"], "二次元化，保持人物姿势");
        assert_eq!(body["size"], "768x1024");
        assert_eq!(body["seed"], 7);
        assert_eq!(body["optimize_prompt_options"]["mode"], "standard");
        assert!(body["image"]
            .as_str()
            .unwrap()
            .starts_with("data:image/jpeg;base64,"));
    }
    #[tokio::test]
    async fn canonical_aspect_ratio_watermark_and_audio_are_converted() {
        std::env::set_var("SDW_TEST_ARK_KEY_CANON", "ark-test");
        let (base, mock) = server().await;
        let request = MediaRequest {
            kind: JobKind::Video,
            prompt: "海面日落".into(),
            count: 1,
            width: 1280,
            height: 720,
            fps: 24,
            duration_s: 6.0,
            options: json!({
                "aspect_ratio": "9:16",
                "watermark": true,
                "generate_audio": false,
                "seed": 9
            }),
        };
        ArkGateway::new()
            .media(&route(&base, "SDW_TEST_ARK_KEY_CANON"), &request)
            .await
            .unwrap();
        let submitted = mock.submitted.lock().unwrap();
        let body = &submitted[0];
        assert_eq!(body["ratio"], "9:16");
        assert_eq!(body["watermark"], true);
        assert_eq!(body["generate_audio"], false);
        assert_eq!(body["seed"], 9);
    }
    #[tokio::test]
    async fn image_with_multiple_reference_images_sends_array() {
        std::env::set_var("SDW_TEST_ARK_MULTI_IMG", "ark-test");
        let (base, mock) = image_server().await;
        let route = ModelRoute {
            provider: "ark".into(),
            base_url: base,
            model: "doubao-seedream-5-5-261028".into(),
            api_key_env: Some("SDW_TEST_ARK_MULTI_IMG".into()),
            timeout_secs: 30,
            options: json!({}),
        };
        let request = MediaRequest {
            kind: JobKind::Image,
            prompt: "参考图1的角色站在图2的场景里".into(),
            count: 1,
            width: 1024,
            height: 1024,
            fps: 0,
            duration_s: 0.0,
            options: json!({
                "reference_images": [
                    {"label": "图1", "role": "character_turnaround", "image_url": "data:image/png;base64,QQ=="},
                    {"label": "图2", "role": "scene", "image_url": "data:image/png;base64,Qg=="}
                ]
            }),
        };
        ArkGateway::new().media(&route, &request).await.unwrap();
        let submitted = mock.submitted.lock().unwrap();
        let body = &submitted[0];
        assert_eq!(body["image"][0], "data:image/png;base64,QQ==");
        assert_eq!(body["image"][1], "data:image/png;base64,Qg==");
    }

    #[tokio::test]
    async fn video_with_reference_images_adds_reference_role_items() {
        std::env::set_var("SDW_TEST_ARK_MULTI_VID", "ark-test");
        let (base, mock) = server().await;
        let request = MediaRequest {
            kind: JobKind::Video,
            prompt: "图1的角色走进图2的雨夜街道".into(),
            count: 1,
            width: 720,
            height: 1280,
            fps: 24,
            duration_s: 5.0,
            options: json!({
                "reference_images": [
                    {"label": "图1", "role": "character_reference", "image_url": "data:image/png;base64,QQ=="},
                    {"label": "图2", "role": "scene", "image_url": "data:image/png;base64,Qg=="}
                ]
            }),
        };
        ArkGateway::new()
            .media(&route(&base, "SDW_TEST_ARK_MULTI_VID"), &request)
            .await
            .unwrap();
        let submitted = mock.submitted.lock().unwrap();
        let content = submitted[0]["content"].as_array().unwrap();
        assert_eq!(content.len(), 3);
        assert_eq!(content[1]["role"], "reference_image");
        assert_eq!(content[2]["role"], "reference_image");
        assert_eq!(content[2]["image_url"]["url"], "data:image/png;base64,Qg==");
    }
}
