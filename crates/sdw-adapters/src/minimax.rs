//! MiniMax 云端媒体网关（H3 视频 v1/v2 + H3-Image 图片生成/编辑）。
//!
//! 视频：
//! - H3 系列走 v2：`POST {root}/v2/video_generation` 提交，
//!   `GET {root}/v2/query/video_generation/{task_id}` 轮询，`task.content.url` 下载。
//! - Hailuo 2.3 / 02 等走 v1：`POST {root}/v1/video_generation` 提交，
//!   `GET {root}/v1/query/video_generation?task_id=` 轮询，
//!   成功后用 `file_id` 走 `GET {root}/v1/files/retrieve` 取下载地址。
//! 图片：
//! - 文生图：`POST {root}/v1/images/generations`（同步返回 url/b64_json）
//! - 图片编辑：`POST {root}/v1/images/edits`（JSON，1~16 张 `images[].image_url`）
//!
//! key 只从 `api_key_env` 指向的环境变量读，不落库、不回显。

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

pub struct MiniMaxGateway {
    http: reqwest::Client,
}

impl Default for MiniMaxGateway {
    fn default() -> Self {
        Self::new()
    }
}

impl MiniMaxGateway {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { http }
    }

    fn key(route: &ModelRoute) -> Result<String, GatewayError> {
        let Some(env_name) = route.api_key_env.as_deref() else {
            return Err(GatewayError::Unavailable(
                "MiniMax 需要配置 api_key_env（环境变量名，不要填 key 本身）".into(),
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

    /// 官方 v2 视频接口在域名根下（`/v2/...`），v1 视频接口在 `/v1/...`；
    /// OpenAI 兼容文本路由的 base_url 末尾带 `/v1`，这里统一先去掉再拼接。
    fn api_root(route: &ModelRoute) -> String {
        let base = route.base_url.trim_end_matches('/');
        base.strip_suffix("/v1").unwrap_or(base).to_string()
    }

    fn uses_v2(route: &ModelRoute) -> bool {
        match route
            .options
            .get("call_method")
            .or_else(|| route.options.get("call_mode"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            Some("minimax_video_v2") => true,
            Some("minimax_video_v1") => false,
            _ => route.model.to_ascii_lowercase().contains("h3"),
        }
    }

    async fn v2_request_body(route: &ModelRoute, request: &MediaRequest) -> Value {
        let explicit_resolution = route
            .options
            .get("resolution")
            .or_else(|| request.options.get("resolution"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let resolution = explicit_resolution
            .map(|value| clamp_resolution_v2(&route.model, value))
            .unwrap_or_else(|| resolution_for_v2(&route.model, request.height).to_string());
        let requested_duration = option_u64(route, request, "duration")
            .unwrap_or_else(|| request.duration_s.round().max(0.0) as u64);
        let min_duration = if route.model.to_ascii_lowercase().contains("h3-max") {
            5
        } else {
            4
        };
        let duration = requested_duration.clamp(min_duration, 15);
        let has_frame = first_frame(route, request).is_some()
            || option_string(route, request, "last_frame_image").is_some();
        let ratio = match option_string(route, request, "ratio")
            .or_else(|| option_string(route, request, "aspect_ratio"))
        {
            // 图生视频的比例由输入图决定，官方固定为 adaptive。
            _ if has_frame => "adaptive".to_string(),
            Some(value) if valid_v2_ratio(&value) && value != "adaptive" => value,
            _ => ratio_for(request.width, request.height).to_string(),
        };
        let prompt: String = request.prompt.chars().take(7000).collect();
        let mut content = vec![json!({ "type": "text", "text": prompt })];
        if let Some(url) = first_frame(route, request) {
            content.push(json!({
                "type": "image_url",
                "image_url": { "url": url },
                "role": "first_frame"
            }));
        }
        let has_frame = content.len() > 1;
        if let Some(url) = option_string(route, request, "last_frame_image") {
            content.push(json!({
                "type": "image_url",
                "image_url": { "url": url },
                "role": "last_frame"
            }));
        }
        // H3 多模态参考图：与首尾帧模式互斥，执行器已保证二者不会同时出现。
        if !has_frame {
            for reference in reference_images(&request.options).into_iter().take(9) {
                content.push(json!({
                    "type": "image_url",
                    "image_url": { "url": reference.image_url },
                    "role": "reference_image"
                }));
            }
        }
        let generate_audio = option_bool(route, request, "generate_audio").unwrap_or(true);
        let mut body = json!({
            "model": route.model,
            "content": content,
            "resolution": resolution,
            "duration": duration,
            "ratio": ratio,
            "generate_audio": generate_audio,
            "aigc_watermark": option_bool(route, request, "aigc_watermark")
                .or_else(|| option_bool(route, request, "watermark"))
                .unwrap_or(false)
        });
        // 官方 v2 schema 仅 H3-Max 支持 extra.prompt_expansion_mode；其他模型不传。
        if route.model.to_ascii_lowercase().contains("h3-max") {
            let mode = option_string(route, request, "prompt_expansion_mode")
                .filter(|mode| matches!(mode.as_str(), "disabled" | "balanced" | "quality"))
                .or_else(|| {
                    option_bool(route, request, "prompt_extend")
                        .map(|enabled| if enabled { "balanced" } else { "disabled" }.to_string())
                });
            if let Some(mode) = mode {
                body["extra"] = json!({ "prompt_expansion_mode": mode });
            }
        }
        body
    }

    /// MiniMax Hailuo 2.3 / 2.3-Fast / 02 走 v1 接口：请求体是扁平的
    /// `prompt + first_frame_image + resolution + duration`，不是 v2 content 数组。
    fn v1_request_body(route: &ModelRoute, request: &MediaRequest) -> (Value, u64) {
        let model = route.model.to_ascii_lowercase();
        let is_hailuo_23 = model.contains("hailuo-2.3") || model.contains("hailuo-02");
        let is_hailuo_02 = model.contains("hailuo-02");
        let explicit_resolution = route
            .options
            .get("resolution")
            .or_else(|| request.options.get("resolution"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let resolution = explicit_resolution
            .map(|value| clamp_resolution_v1(&route.model, value))
            .unwrap_or_else(|| resolution_for_v1(&route.model, request.height).to_string());
        let requested_duration = option_u64(route, request, "duration")
            .unwrap_or_else(|| request.duration_s.round().max(0.0) as u64);
        let duration = if is_hailuo_23 && resolution != "1080P" && requested_duration > 6 {
            10
        } else {
            6
        };
        let prompt: String = request.prompt.chars().take(2000).collect();
        let mut body = json!({
            "model": route.model,
            "prompt": prompt,
            "duration": duration,
            "resolution": resolution,
            "aigc_watermark": option_bool(route, request, "aigc_watermark")
                .or_else(|| option_bool(route, request, "watermark"))
                .unwrap_or(false)
        });
        let prompt_optimizer = option_bool(route, request, "prompt_optimizer")
            .or_else(|| option_bool(route, request, "prompt_extend"));
        if is_hailuo_02 || is_hailuo_23 {
            if let Some(value) = prompt_optimizer {
                body["prompt_optimizer"] = json!(value);
            }
            if is_hailuo_23 {
                if let Some(value) = option_bool(route, request, "fast_pretreatment") {
                    body["fast_pretreatment"] = json!(value);
                }
            }
        } else if let Some(value) = prompt_optimizer {
            body["prompt_optimizer"] = json!(value);
        }
        if let Some(url) = first_frame(route, request) {
            body["first_frame_image"] = json!(url);
        }
        if let Some(url) = option_string(route, request, "last_frame_image") {
            body["last_frame_image"] = json!(url);
        }
        (body, duration)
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
        .filter(|value| !value.trim().is_empty())
}

fn first_frame(route: &ModelRoute, request: &MediaRequest) -> Option<String> {
    option_string(route, request, "first_frame_image")
}

fn option_bool(route: &ModelRoute, request: &MediaRequest, key: &str) -> Option<bool> {
    request
        .options
        .get(key)
        .and_then(Value::as_bool)
        .or_else(|| route.options.get(key).and_then(Value::as_bool))
}

fn option_u64(route: &ModelRoute, request: &MediaRequest, key: &str) -> Option<u64> {
    request
        .options
        .get(key)
        .and_then(Value::as_u64)
        .or_else(|| route.options.get(key).and_then(Value::as_u64))
}

fn api_error(value: &Value, context: &str) -> Option<String> {
    let base = value.get("base_resp")?;
    let code = base.get("status_code").and_then(Value::as_i64).unwrap_or(0);
    if code == 0 {
        return None;
    }
    let message = base
        .get("status_msg")
        .and_then(Value::as_str)
        .unwrap_or("未知错误");
    Some(format!("{context}: {message}（{code}）"))
}

fn id_string(value: &Value, key: &str) -> Option<String> {
    match value.get(key)? {
        Value::String(text) => {
            let text = text.trim();
            (!text.is_empty()).then(|| text.to_string())
        }
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// v2（H3 系列）分辨率档位：只有标准 MiniMax-H3 支持 2K；
/// Highspeed / Lite / Max 只支持 480P / 768P；H3 最低 768P。
fn resolution_for_v2(model: &str, height: u32) -> &'static str {
    let is_plain_h3 = model.trim().eq_ignore_ascii_case("MiniMax-H3");
    if height >= 1080 && is_plain_h3 {
        "2K"
    } else if height >= 720 || is_plain_h3 {
        "768P"
    } else {
        "480P"
    }
}

/// v1（Hailuo 2.3 / 2.3-Fast / 02）分辨率档位。
fn resolution_for_v1(model: &str, height: u32) -> &'static str {
    let lower = model.to_ascii_lowercase();
    if lower.contains("hailuo-2.3") || lower.contains("hailuo-02") {
        if height >= 1080 {
            "1080P"
        } else if lower.contains("hailuo-02") && height < 600 {
            "512P"
        } else {
            "768P"
        }
    } else {
        "720P"
    }
}

fn valid_v2_ratio(value: &str) -> bool {
    matches!(
        value,
        "adaptive" | "21:9" | "16:9" | "4:3" | "1:1" | "3:4" | "9:16"
    )
}

/// 显式 resolution 也按模型约束收敛，避免给 Lite/Highspeed/Max 传 2K 报 400。
fn clamp_resolution_v2(model: &str, requested: &str) -> String {
    let requested = requested.trim().to_ascii_uppercase();
    match requested.as_str() {
        "480P" | "768P" | "2K" => {}
        _ => return resolution_for_v2(model, 768).to_string(),
    }
    let is_plain_h3 = model.trim().eq_ignore_ascii_case("MiniMax-H3");
    if requested == "2K" && !is_plain_h3 {
        return "768P".into();
    }
    if is_plain_h3 && requested == "480P" {
        return "768P".into();
    }
    requested
}

fn clamp_resolution_v1(model: &str, requested: &str) -> String {
    let lower = model.to_ascii_lowercase();
    let requested = requested.trim().to_ascii_uppercase();
    let allowed: &[&str] = if lower.contains("hailuo-02") {
        &["512P", "768P", "1080P"]
    } else if lower.contains("hailuo-2.3") {
        &["768P", "1080P"]
    } else {
        &["720P", "768P"]
    };
    if allowed.contains(&requested.as_str()) {
        requested
    } else if allowed.contains(&"768P") {
        "768P".into()
    } else {
        allowed.first().copied().unwrap_or("768P").into()
    }
}

/// 按宽高比挑最接近的官方取值。
fn ratio_for(width: u32, height: u32) -> &'static str {
    let (width, height) = (width.max(1) as f64, height.max(1) as f64);
    let target = (width / height).ln();
    [
        ("21:9", 21.0 / 9.0),
        ("16:9", 16.0 / 9.0),
        ("4:3", 4.0 / 3.0),
        ("1:1", 1.0),
        ("3:4", 3.0 / 4.0),
        ("9:16", 9.0 / 16.0),
    ]
    .into_iter()
    .min_by(|a: &(&str, f64), b: &(&str, f64)| {
        let da = (a.1.ln() - target).abs();
        let db = (b.1.ln() - target).abs();
        da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
    })
    .map(|(name, _)| name)
    .unwrap_or("16:9")
}

fn brief(text: &str) -> String {
    let trimmed = text.trim();
    let cut: String = trimmed.chars().take(300).collect();
    if trimmed.chars().count() > 300 {
        format!("{cut}…")
    } else {
        cut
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

#[async_trait]
impl ModelGateway for MiniMaxGateway {
    async fn chat(
        &self,
        _route: &ModelRoute,
        _prompt: &str,
        _max_tokens: u64,
    ) -> Result<String, GatewayError> {
        Err(GatewayError::Unavailable("MiniMax 网关只做媒体生成".into()))
    }

    async fn media(
        &self,
        route: &ModelRoute,
        request: &MediaRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        match request.kind {
            JobKind::Image => self.media_image(route, request).await,
            JobKind::Video => {
                if Self::uses_v2(route) {
                    self.media_v2(route, request).await
                } else {
                    self.media_v1(route, request).await
                }
            }
            _ => Err(GatewayError::Unavailable(
                "MiniMax 网关只支持图片和视频作业".into(),
            )),
        }
    }

    async fn edit_image(
        &self,
        route: &ModelRoute,
        request: &ImageEditRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        self.edit_image_h3(route, request).await
    }
}

impl MiniMaxGateway {
    fn ensure_image_model(route: &ModelRoute) -> Result<(), GatewayError> {
        if route
            .model
            .trim()
            .to_ascii_lowercase()
            .starts_with("minimax-h3-image")
        {
            Ok(())
        } else {
            Err(GatewayError::Unavailable(format!(
                "MiniMax 图片模型 {} 不支持当前协议，需要 MiniMax-H3-Image 系列",
                route.model
            )))
        }
    }

    /// H3-Image 输出尺寸：`宽x高`；面积 655,360 ~ 20,000,000，宽高比 1:3 ~ 3:1。
    fn h3_image_size(width: u32, height: u32) -> String {
        let mut w = width.max(1) as f64;
        let mut h = height.max(1) as f64;
        let ratio = w / h;
        if ratio > 3.0 {
            h = w / 3.0;
        } else if ratio < 1.0 / 3.0 {
            w = h / 3.0;
        }
        let min_area = 655_360.0;
        let max_area = 20_000_000.0;
        let area = w * h;
        let scale = if area < min_area {
            (min_area / area).sqrt()
        } else if area > max_area {
            (max_area / area).sqrt()
        } else {
            1.0
        };
        let mut out_w = (w * scale).round().max(1.0) as u32;
        let mut out_h = (h * scale).round().max(1.0) as u32;
        let mut out_area = out_w as f64 * out_h as f64;
        while out_area < min_area {
            out_w += 1;
            out_h = ((out_w as f64) / (w / h)).round().max(1.0) as u32;
            out_area = out_w as f64 * out_h as f64;
        }
        while out_area > max_area {
            out_w = out_w.saturating_sub(1).max(1);
            out_h = ((out_w as f64) / (w / h)).round().max(1.0) as u32;
            out_area = out_w as f64 * out_h as f64;
        }
        format!("{out_w}x{out_h}")
    }

    fn image_request_body(
        route: &ModelRoute,
        prompt: &str,
        width: u32,
        height: u32,
        options: &Value,
        edit: bool,
    ) -> Value {
        let size = options
            .get("size")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| Self::h3_image_size(width, height));
        let output_format = options
            .get("output_format")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| matches!(*value, "png" | "jpeg" | "jpg" | "webp"))
            .unwrap_or("jpeg")
            .to_string();
        let watermark = options
            .get("aigc_watermark")
            .and_then(Value::as_bool)
            .or_else(|| options.get("watermark").and_then(Value::as_bool))
            .or_else(|| route.options.get("watermark").and_then(Value::as_bool))
            .unwrap_or(false);
        let mut body = json!({
            "model": route.model,
            "prompt": prompt.chars().take(32_000).collect::<String>(),
            "n": 1,
            "size": size,
            "output_format": output_format,
            "response_format": "url",
            "aigc_watermark": watermark
        });
        if !edit {
            // 官方：disable_prompt_enhanced=true 时直接用原 prompt，但必须给出明确 size；
            // 我们始终传具体 `宽x高`，因此同时兼容开关增强。
            let prompt_extend = options
                .get("prompt_extend")
                .and_then(Value::as_bool)
                .or_else(|| route.options.get("prompt_extend").and_then(Value::as_bool));
            let disable = options
                .get("disable_prompt_enhanced")
                .and_then(Value::as_bool)
                .or_else(|| {
                    route
                        .options
                        .get("disable_prompt_enhanced")
                        .and_then(Value::as_bool)
                })
                .or_else(|| prompt_extend.map(|enabled| !enabled))
                .unwrap_or(false);
            body["disable_prompt_enhanced"] = json!(disable);
        }
        if let Some(compression) = options.get("output_compression").and_then(Value::as_u64) {
            body["output_compression"] = json!(compression.min(100));
        }
        body
    }

    async fn request_h3_image(
        &self,
        route: &ModelRoute,
        path: &str,
        body: &Value,
    ) -> Result<GeneratedMedia, GatewayError> {
        let key = Self::key(route)?;
        let base = Self::api_root(route);
        // 官方建议客户端超时不低于 600 秒；H3-Image 同步生成可能较慢。
        let timeout = route.timeout_secs.max(600);
        let response = self
            .http
            .post(format!("{base}{path}"))
            .timeout(Duration::from_secs(timeout))
            .bearer_auth(&key)
            .json(body)
            .send()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("MiniMax 图片请求失败: {e}")))?;
        let status = response.status().as_u16();
        let text = response
            .text()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("读取 MiniMax 图片响应失败: {e}")))?;
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!(
                "MiniMax 图片生成 HTTP {status}: {}",
                brief(&text)
            )));
        }
        let value: Value = serde_json::from_str(&text)
            .map_err(|e| GatewayError::Failed(format!("MiniMax 图片响应不是 JSON: {e}")))?;
        let item = value
            .get("data")
            .and_then(Value::as_array)
            .and_then(|data| data.first())
            .ok_or_else(|| GatewayError::Failed("MiniMax 图片响应缺少 data".into()))?;
        if let Some(error) = item.get("error") {
            let code = error
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("未知错误");
            return Err(GatewayError::Failed(if code.is_empty() {
                format!("MiniMax 图片生成失败: {message}")
            } else {
                format!("MiniMax 图片生成失败: {message}（{code}）")
            }));
        }
        let (bytes, mime_hint) = if let Some(b64) = item.get("b64_json").and_then(Value::as_str) {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(b64)
                .map_err(|e| GatewayError::Failed(format!("MiniMax 图片 base64 解码失败: {e}")))?;
            (bytes, None)
        } else if let Some(url) = item.get("url").and_then(Value::as_str) {
            let parsed = reqwest::Url::parse(url)
                .map_err(|e| GatewayError::Failed(format!("MiniMax 图片地址不合法: {e}")))?;
            if !matches!(parsed.scheme(), "http" | "https") {
                return Err(GatewayError::Failed(format!(
                    "MiniMax 图片地址不允许: {}",
                    parsed.scheme()
                )));
            }
            let mime = if url.to_ascii_lowercase().contains(".png") {
                Some("image/png".to_string())
            } else if url.to_ascii_lowercase().contains(".webp") {
                Some("image/webp".to_string())
            } else if url.to_ascii_lowercase().contains(".jpg")
                || url.to_ascii_lowercase().contains(".jpeg")
            {
                Some("image/jpeg".to_string())
            } else {
                None
            };
            (self.download(url).await?, mime)
        } else {
            return Err(GatewayError::Failed(
                "MiniMax 图片响应缺少 url / b64_json".into(),
            ));
        };
        if bytes.is_empty() {
            return Err(GatewayError::Failed("MiniMax 返回了空图片".into()));
        }
        let mime = mime_hint
            .or_else(|| sniff_image_mime(&bytes).map(str::to_string))
            .or_else(|| {
                value
                    .get("output_format")
                    .and_then(Value::as_str)
                    .and_then(|format| match format {
                        "png" => Some("image/png".to_string()),
                        "jpeg" | "jpg" => Some("image/jpeg".to_string()),
                        "webp" => Some("image/webp".to_string()),
                        _ => None,
                    })
            })
            .unwrap_or_else(|| "image/jpeg".into());
        let usage = value.get("usage");
        Ok(GeneratedMedia {
            bytes,
            mime,
            usage: UsageStats {
                prompt_tokens: usage
                    .and_then(|u| u.get("input_tokens"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                completion_tokens: usage
                    .and_then(|u| u.get("output_tokens"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                ..UsageStats::default()
            },
        })
    }

    async fn media_image(
        &self,
        route: &ModelRoute,
        request: &MediaRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        Self::ensure_image_model(route)?;
        let refs = reference_images(&request.options);
        let edit = !refs.is_empty();
        let mut body = Self::image_request_body(
            route,
            &request.prompt,
            request.width,
            request.height,
            &request.options,
            edit,
        );
        if edit {
            body["images"] = json!(refs
                .into_iter()
                .take(16)
                .map(|reference| json!({ "image_url": reference.image_url }))
                .collect::<Vec<_>>());
            return self
                .request_h3_image(route, "/v1/images/edits", &body)
                .await;
        }
        self.request_h3_image(route, "/v1/images/generations", &body)
            .await
    }

    async fn edit_image_h3(
        &self,
        route: &ModelRoute,
        request: &ImageEditRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        Self::ensure_image_model(route)?;
        if !request.mime.starts_with("image/") {
            return Err(GatewayError::Failed(format!(
                "图生图底图必须是图片（当前 {}）",
                request.mime
            )));
        }
        if request.mask.is_some() {
            return Err(GatewayError::Failed(
                "MiniMax-H3-Image 图片编辑不支持 mask，请去掉遮罩或改用支持局部重绘的模型".into(),
            ));
        }
        let encoded = base64::engine::general_purpose::STANDARD.encode(&request.bytes);
        let base_image_url = format!("data:{};base64,{encoded}", request.mime);
        let mut urls: Vec<String> = reference_images(&request.options)
            .into_iter()
            .take(16)
            .map(|reference| reference.image_url)
            .collect();
        if urls.is_empty() {
            urls.push(base_image_url);
        }
        let mut body = Self::image_request_body(
            route,
            &request.prompt,
            request.width,
            request.height,
            &request.options,
            true,
        );
        body["images"] = json!(urls
            .into_iter()
            .map(|image_url| json!({ "image_url": image_url }))
            .collect::<Vec<_>>());
        self.request_h3_image(route, "/v1/images/edits", &body)
            .await
    }

    async fn media_v2(
        &self,
        route: &ModelRoute,
        request: &MediaRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        let key = Self::key(route)?;
        let base = Self::api_root(route);
        let body = Self::v2_request_body(route, request).await;
        let poll_ms = route
            .options
            .get("video_poll_interval_ms")
            .and_then(Value::as_u64)
            .unwrap_or(3000)
            .clamp(250, 30_000);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(route.timeout_secs.max(1));
        let created = self
            .post_json(
                &format!("{base}/v2/video_generation"),
                &key,
                &body,
                route.timeout_secs,
                "MiniMax 提交",
            )
            .await?;
        if let Some(error) = api_error(&created, "MiniMax 提交失败") {
            return Err(GatewayError::Failed(error));
        }
        let task_id = id_string(&created, "task_id")
            .ok_or_else(|| GatewayError::Failed("MiniMax 提交响应缺少 task_id".into()))?;
        loop {
            if tokio::time::Instant::now() >= deadline {
                return Err(GatewayError::Failed(format!(
                    "MiniMax 视频生成超时（{} 秒）：{task_id}",
                    route.timeout_secs
                )));
            }
            tokio::time::sleep(Duration::from_millis(poll_ms)).await;
            let value = self
                .get_json(
                    &format!("{base}/v2/query/video_generation/{task_id}"),
                    &key,
                    route.timeout_secs,
                    "MiniMax 状态查询",
                )
                .await?;
            if let Some(error) = api_error(&value, "MiniMax 任务失败") {
                return Err(GatewayError::Failed(error));
            }
            let task = value.get("task").unwrap_or(&value);
            let state = task
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            match state.as_str() {
                "succeeded" | "success" | "completed" => {
                    let url = task
                        .get("content")
                        .and_then(|content| content.get("url"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|url| !url.is_empty())
                        .ok_or_else(|| {
                            GatewayError::Failed("MiniMax 任务成功但没有返回视频 url".into())
                        })?
                        .to_string();
                    let bytes = self.download(&url).await?;
                    let seconds = task
                        .get("usage")
                        .and_then(|usage| usage.get("output_seconds"))
                        .and_then(Value::as_f64)
                        .or_else(|| {
                            task.get("duration")
                                .and_then(Value::as_u64)
                                .map(|value| value as f64)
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
                        .map(|error| {
                            let code = error
                                .get("code")
                                .and_then(Value::as_str)
                                .unwrap_or_default();
                            let message = error
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("未知错误");
                            if code.is_empty() {
                                message.to_string()
                            } else {
                                format!("{message}（{code}）")
                            }
                        })
                        .unwrap_or_else(|| state.clone());
                    return Err(GatewayError::Failed(format!(
                        "MiniMax 视频生成失败: {detail}"
                    )));
                }
                _ => {}
            }
        }
    }

    async fn media_v1(
        &self,
        route: &ModelRoute,
        request: &MediaRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        let key = Self::key(route)?;
        let base = Self::api_root(route);
        let (body, duration) = Self::v1_request_body(route, request);
        let poll_ms = route
            .options
            .get("video_poll_interval_ms")
            .and_then(Value::as_u64)
            .unwrap_or(3000)
            .clamp(250, 30_000);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(route.timeout_secs.max(1));
        let created = self
            .post_json(
                &format!("{base}/v1/video_generation"),
                &key,
                &body,
                route.timeout_secs,
                "MiniMax 提交",
            )
            .await?;
        if let Some(error) = api_error(&created, "MiniMax 提交失败") {
            return Err(GatewayError::Failed(error));
        }
        let task_id = id_string(&created, "task_id")
            .ok_or_else(|| GatewayError::Failed("MiniMax 提交响应缺少 task_id".into()))?;
        loop {
            if tokio::time::Instant::now() >= deadline {
                return Err(GatewayError::Failed(format!(
                    "MiniMax 视频生成超时（{} 秒）：{task_id}",
                    route.timeout_secs
                )));
            }
            tokio::time::sleep(Duration::from_millis(poll_ms)).await;
            let value = self
                .get_json(
                    &format!("{base}/v1/query/video_generation?task_id={task_id}"),
                    &key,
                    route.timeout_secs,
                    "MiniMax 状态查询",
                )
                .await?;
            if let Some(error) = api_error(&value, "MiniMax 任务失败") {
                return Err(GatewayError::Failed(error));
            }
            let state = value
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            match state.as_str() {
                "success" | "succeeded" => {
                    let (bytes, url_mime) = self
                        .download_v1_file(&base, &key, &value, route.timeout_secs)
                        .await?;
                    return Ok(GeneratedMedia {
                        bytes,
                        mime: url_mime.unwrap_or_else(|| "video/mp4".into()),
                        usage: UsageStats {
                            media_seconds: duration as f64,
                            ..UsageStats::default()
                        },
                    });
                }
                "fail" | "failed" | "error" => {
                    let detail = value
                        .get("base_resp")
                        .and_then(|base| base.get("status_msg"))
                        .and_then(Value::as_str)
                        .unwrap_or("未知错误");
                    return Err(GatewayError::Failed(format!(
                        "MiniMax 视频生成失败: {detail}"
                    )));
                }
                _ => {}
            }
        }
    }

    async fn download_v1_file(
        &self,
        base: &str,
        key: &str,
        task: &Value,
        timeout_secs: u64,
    ) -> Result<(Vec<u8>, Option<String>), GatewayError> {
        let file_id = id_string(task, "file_id")
            .ok_or_else(|| GatewayError::Failed("MiniMax 任务成功但缺少 file_id".into()))?;
        let file = self
            .get_json(
                &format!("{base}/v1/files/retrieve?file_id={file_id}"),
                key,
                timeout_secs,
                "MiniMax 文件检索",
            )
            .await?;
        if let Some(error) = api_error(&file, "MiniMax 文件检索失败") {
            return Err(GatewayError::Failed(error));
        }
        if let Some(url) = file
            .get("file")
            .and_then(|file| file.get("download_url"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|url| !url.is_empty())
        {
            let url = if url.starts_with("http://") || url.starts_with("https://") {
                url.to_string()
            } else {
                format!("https://{url}")
            };
            return Ok((self.download(&url).await?, Some(mime_for(&url).to_string())));
        }
        let response = self
            .http
            .get(format!(
                "{base}/v1/files/retrieve_content?file_id={file_id}"
            ))
            .timeout(Duration::from_secs(timeout_secs.max(1)))
            .bearer_auth(key)
            .send()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("MiniMax 视频下载失败: {e}")))?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!(
                "MiniMax 视频下载 HTTP {status}"
            )));
        }
        let mime = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(|value| value.split(';').next().unwrap_or(value).trim().to_string())
            .filter(|mime| mime.starts_with("video/"));
        let bytes = response
            .bytes()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("读取视频字节失败: {e}")))?
            .to_vec();
        if bytes.is_empty() {
            return Err(GatewayError::Failed("MiniMax 视频为空".into()));
        }
        Ok((bytes, mime))
    }

    async fn post_json(
        &self,
        url: &str,
        key: &str,
        body: &Value,
        timeout_secs: u64,
        label: &str,
    ) -> Result<Value, GatewayError> {
        let response = self
            .http
            .post(url)
            .timeout(Duration::from_secs(timeout_secs.max(1)))
            .bearer_auth(key)
            .json(body)
            .send()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("{label}请求失败: {e}")))?;
        let status = response.status().as_u16();
        let text = response
            .text()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("读取{label}响应失败: {e}")))?;
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!(
                "{label} HTTP {status}: {}",
                brief(&text)
            )));
        }
        serde_json::from_str(&text)
            .map_err(|e| GatewayError::Failed(format!("{label}响应不是 JSON: {e}")))
    }

    async fn get_json(
        &self,
        url: &str,
        key: &str,
        timeout_secs: u64,
        label: &str,
    ) -> Result<Value, GatewayError> {
        let response = self
            .http
            .get(url)
            .timeout(Duration::from_secs(timeout_secs.max(1)))
            .bearer_auth(key)
            .send()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("{label}失败: {e}")))?;
        let status = response.status().as_u16();
        let text = response
            .text()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("读取{label}失败: {e}")))?;
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!(
                "{label} HTTP {status}: {}",
                brief(&text)
            )));
        }
        serde_json::from_str(&text)
            .map_err(|e| GatewayError::Failed(format!("{label}响应不是 JSON: {e}")))
    }
}

impl MiniMaxGateway {
    /// 结果 url 是 CDN 直链（有时效），不额外带鉴权。
    async fn download(&self, url: &str) -> Result<Vec<u8>, GatewayError> {
        let response = self
            .http
            .get(url)
            .timeout(Duration::from_secs(300))
            .send()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("MiniMax 视频下载失败: {e}")))?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!(
                "MiniMax 视频下载 HTTP {status}"
            )));
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("读取视频字节失败: {e}")))?
            .to_vec();
        if bytes.is_empty() {
            return Err(GatewayError::Failed("MiniMax 视频为空".into()));
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::extract::State;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde_json::json;

    use super::*;

    #[derive(Clone, Default)]
    struct Mock {
        submitted: Arc<Mutex<Vec<Value>>>,
        polls: Arc<Mutex<u32>>,
        base: Arc<Mutex<String>>,
    }

    async fn create(State(mock): State<Mock>, Json(body): Json<Value>) -> Json<Value> {
        mock.submitted.lock().unwrap().push(body);
        Json(json!({"task_id": "t1"}))
    }

    /// 第一次 queued、第二次 running、第三次 succeeded。
    async fn query(State(mock): State<Mock>) -> Json<Value> {
        let mut polls = mock.polls.lock().unwrap();
        *polls += 1;
        let status = match *polls {
            1 => "queued",
            2 => "running",
            _ => "succeeded",
        };
        let base = mock.base.lock().unwrap().clone();
        if status == "succeeded" {
            Json(json!({"task": {
                "id": "t1",
                "model": "MiniMax-H3",
                "status": status,
                "content": {"url": format!("{base}/out.mp4")},
                "usage": {"output_seconds": 6},
                "duration": 6
            }}))
        } else {
            Json(json!({"task": {"id": "t1", "status": status}}))
        }
    }

    async fn failed(State(_mock): State<Mock>) -> Json<Value> {
        Json(json!({"task": {
            "id": "t1",
            "status": "failed",
            "error": {"code": "1026", "message": "video description contains sensitive content"}
        }}))
    }

    async fn video() -> Vec<u8> {
        b"mp4-bytes".to_vec()
    }

    async fn server(failed_task: bool) -> (String, Arc<Mock>) {
        let mock = Arc::new(Mock::default());
        let mut app = Router::new()
            .route("/v2/video_generation", post(create))
            .route("/out.mp4", get(video));
        app = if failed_task {
            app.route("/v2/query/video_generation/:id", get(failed))
        } else {
            app.route("/v2/query/video_generation/:id", get(query))
        };
        let app = app.with_state((*mock).clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");
        *mock.base.lock().unwrap() = base.clone();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (base, mock)
    }

    fn route(base: &str, env: &str) -> ModelRoute {
        ModelRoute {
            provider: "minimax".into(),
            base_url: base.into(),
            model: "MiniMax-H3".into(),
            api_key_env: Some(env.into()),
            timeout_secs: 30,
            options: json!({"video_poll_interval_ms": 10}),
        }
    }

    fn request(width: u32, height: u32, seconds: f64) -> MediaRequest {
        MediaRequest {
            kind: JobKind::Video,
            prompt: "海边的少年打球".into(),
            count: 1,
            width,
            height,
            fps: 24,
            duration_s: seconds,
            options: json!({}),
        }
    }

    #[tokio::test]
    async fn submits_polls_and_downloads_video() {
        std::env::set_var("SDW_TEST_MINIMAX_KEY_A", "sk-test");
        let (base, mock) = server(false).await;
        let gateway = MiniMaxGateway::new();
        let media = gateway
            .media(
                &route(&base, "SDW_TEST_MINIMAX_KEY_A"),
                &request(1920, 1080, 6.0),
            )
            .await
            .unwrap();
        assert_eq!(media.bytes, b"mp4-bytes");
        assert_eq!(media.mime, "video/mp4");
        assert_eq!(media.usage.media_seconds, 6.0);

        let submitted = mock.submitted.lock().unwrap();
        let body = &submitted[0];
        assert_eq!(body["model"], "MiniMax-H3");
        assert_eq!(body["resolution"], "2K");
        assert_eq!(body["duration"], 6);
        assert_eq!(body["ratio"], "16:9");
        assert_eq!(body["generate_audio"], true);
        assert_eq!(body["content"][0]["type"], "text");
        assert_eq!(body["content"][0]["text"], "海边的少年打球");
        assert_eq!(body["content"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn first_frame_uses_adaptive_ratio_and_image_item() {
        std::env::set_var("SDW_TEST_MINIMAX_KEY_B", "sk-test");
        let (base, mock) = server(false).await;
        let gateway = MiniMaxGateway::new();
        let mut req = request(1080, 1920, 4.0);
        req.options = json!({
            "first_frame_image": "data:image/png;base64,cG5n",
            "generate_audio": false
        });
        gateway
            .media(&route(&base, "SDW_TEST_MINIMAX_KEY_B"), &req)
            .await
            .unwrap();
        let submitted = mock.submitted.lock().unwrap();
        let body = &submitted[0];
        assert_eq!(body["ratio"], "adaptive");
        assert_eq!(body["generate_audio"], false);
        assert_eq!(body["duration"], 4);
        assert_eq!(body["resolution"], "2K");
        assert_eq!(body["content"][1]["type"], "image_url");
        assert_eq!(body["content"][1]["role"], "first_frame");
        assert_eq!(
            body["content"][1]["image_url"]["url"],
            "data:image/png;base64,cG5n"
        );
    }

    #[tokio::test]
    async fn failed_task_reports_code_and_message() {
        std::env::set_var("SDW_TEST_MINIMAX_KEY_C", "sk-test");
        let (base, _mock) = server(true).await;
        let gateway = MiniMaxGateway::new();
        let error = gateway
            .media(
                &route(&base, "SDW_TEST_MINIMAX_KEY_C"),
                &request(1280, 720, 6.0),
            )
            .await
            .unwrap_err();
        let message = format!("{error:?}");
        assert!(
            message.contains("敏感") || message.contains("sensitive"),
            "{message}"
        );
        assert!(message.contains("1026"), "{message}");
    }

    #[tokio::test]
    async fn missing_key_env_is_unavailable_and_never_echoes_key() {
        let gateway = MiniMaxGateway::new();
        let route = route("http://127.0.0.1:1", "SDW_TEST_MINIMAX_KEY_MISSING");
        let error = gateway
            .media(&route, &request(1280, 720, 6.0))
            .await
            .unwrap_err();
        assert!(matches!(error, GatewayError::Unavailable(_)));
        assert!(format!("{error:?}").contains("SDW_TEST_MINIMAX_KEY_MISSING"));
    }

    #[test]
    fn api_root_strips_openai_compatible_v1_suffix() {
        let mut route = route("https://api.minimaxi.com/v1", "SDW_TEST_MINIMAX_KEY_A");
        assert_eq!(MiniMaxGateway::api_root(&route), "https://api.minimaxi.com");
        route.base_url = "https://api.minimaxi.com/".into();
        assert_eq!(MiniMaxGateway::api_root(&route), "https://api.minimaxi.com");
    }

    #[test]
    fn ratio_and_resolution_mapping() {
        assert_eq!(ratio_for(1920, 1080), "16:9");
        assert_eq!(ratio_for(1080, 1920), "9:16");
        assert_eq!(ratio_for(1024, 1024), "1:1");
        assert_eq!(ratio_for(1440, 1080), "4:3");
        assert_eq!(ratio_for(2560, 1080), "21:9");
        assert_eq!(resolution_for_v2("MiniMax-H3", 1080), "2K");
        assert_eq!(resolution_for_v2("MiniMax-H3", 480), "768P");
        assert_eq!(resolution_for_v2("MiniMax-H3-Lite", 1080), "768P");
        assert_eq!(resolution_for_v2("MiniMax-H3-Highspeed", 480), "480P");
        assert_eq!(resolution_for_v1("MiniMax-Hailuo-2.3-Fast", 1080), "1080P");
        assert_eq!(resolution_for_v1("MiniMax-Hailuo-2.3-Fast", 720), "768P");
        assert_eq!(resolution_for_v1("T2V-01", 720), "720P");
    }

    #[derive(Clone, Default)]
    struct ImageMock {
        submitted: Arc<Mutex<Vec<Value>>>,
        base: Arc<Mutex<String>>,
    }

    async fn image_create(State(mock): State<ImageMock>, Json(body): Json<Value>) -> Json<Value> {
        mock.submitted.lock().unwrap().push(body);
        let base = mock.base.lock().unwrap().clone();
        Json(json!({
            "created": 1,
            "data": [{"url": format!("{base}/out.jpg")}],
            "output_format": "jpeg",
            "usage": {"input_tokens": 12, "output_tokens": 34}
        }))
    }

    async fn image_out() -> ([(&'static str, &'static str); 1], Vec<u8>) {
        (
            [("content-type", "image/jpeg")],
            vec![0xff, 0xd8, 0xff, 0xe0, b'j', b'p', b'g'],
        )
    }

    async fn image_server() -> (String, Arc<ImageMock>) {
        let mock = Arc::new(ImageMock::default());
        let app = Router::new()
            .route("/v1/images/generations", post(image_create))
            .route("/v1/images/edits", post(image_create))
            .route("/out.jpg", get(image_out))
            .with_state((*mock).clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");
        *mock.base.lock().unwrap() = base.clone();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (base, mock)
    }

    #[derive(Clone, Default)]
    struct V1Mock {
        submitted: Arc<Mutex<Vec<Value>>>,
        queries: Arc<Mutex<u32>>,
    }

    async fn v1_create(State(mock): State<V1Mock>, Json(body): Json<Value>) -> Json<Value> {
        mock.submitted.lock().unwrap().push(body);
        Json(
            json!({"task_id": "v1-task", "base_resp": {"status_code": 0, "status_msg": "success"}}),
        )
    }

    async fn v1_query(State(mock): State<V1Mock>) -> Json<Value> {
        let mut n = mock.queries.lock().unwrap();
        *n += 1;
        if *n < 2 {
            Json(
                json!({"task_id": "v1-task", "status": "Processing", "base_resp": {"status_code": 0, "status_msg": "success"}}),
            )
        } else {
            Json(
                json!({"task_id": "v1-task", "status": "Success", "file_id": "file-1", "base_resp": {"status_code": 0, "status_msg": "success"}}),
            )
        }
    }

    async fn v1_retrieve() -> Json<Value> {
        let base = std::env::var("SDW_TEST_MINIMAX_V1_BASE").unwrap_or_default();
        Json(
            json!({"file": {"file_id": 1, "download_url": format!("{base}/out.mp4")}, "base_resp": {"status_code": 0, "status_msg": "success"}}),
        )
    }

    async fn v1_server() -> (String, Arc<V1Mock>) {
        let mock = Arc::new(V1Mock::default());
        let app = Router::new()
            .route("/v1/video_generation", post(v1_create))
            .route("/v1/query/video_generation", get(v1_query))
            .route("/v1/files/retrieve", get(v1_retrieve))
            .route("/out.mp4", get(video))
            .with_state((*mock).clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");
        std::env::set_var("SDW_TEST_MINIMAX_V1_BASE", &base);
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("{base}/v1"), mock)
    }

    #[tokio::test]
    async fn v1_hailuo_uses_flat_body_and_file_retrieve() {
        std::env::set_var("SDW_TEST_MINIMAX_KEY_V1", "sk-test");
        let (base, mock) = v1_server().await;
        let mut route = route(&base, "SDW_TEST_MINIMAX_KEY_V1");
        route.model = "MiniMax-Hailuo-2.3-Fast".into();
        route.options = json!({"video_poll_interval_ms": 10, "call_method": "minimax_video_v1"});
        let mut req = request(1280, 720, 6.0);
        req.options = json!({
            "first_frame_image": "data:image/jpeg;base64,ZnJhbWU=",
            "prompt_optimizer": false
        });
        let media = MiniMaxGateway::new().media(&route, &req).await.unwrap();
        assert_eq!(media.bytes, b"mp4-bytes");
        assert_eq!(media.usage.media_seconds, 6.0);
        let submitted = mock.submitted.lock().unwrap();
        let body = &submitted[0];
        assert_eq!(body["model"], "MiniMax-Hailuo-2.3-Fast");
        assert_eq!(body["prompt"], "海边的少年打球");
        assert_eq!(body["first_frame_image"], "data:image/jpeg;base64,ZnJhbWU=");
        assert_eq!(body["resolution"], "768P");
        assert_eq!(body["duration"], 6);
        assert_eq!(body["aigc_watermark"], false);
        assert!(body.get("content").is_none(), "v1 不应发送 v2 content 数组");
        assert!(body.get("ratio").is_none(), "v1 不发送 v2 ratio");
    }

    #[tokio::test]
    async fn v2_h3_lite_clamps_resolution_and_duration() {
        std::env::set_var("SDW_TEST_MINIMAX_KEY_LITE", "sk-test");
        let (base, mock) = server(false).await;
        let mut route = route(&base, "SDW_TEST_MINIMAX_KEY_LITE");
        route.model = "MiniMax-H3-Lite".into();
        route.options = json!({"video_poll_interval_ms": 10});
        let media = MiniMaxGateway::new()
            .media(&route, &request(1920, 1080, 3.0))
            .await
            .unwrap();
        assert_eq!(media.bytes, b"mp4-bytes");
        let submitted = mock.submitted.lock().unwrap();
        let body = &submitted[0];
        assert_eq!(body["resolution"], "768P");
        assert_eq!(body["duration"], 4);
    }
    #[test]
    fn h3_image_size_stays_within_official_bounds() {
        let small = MiniMaxGateway::h3_image_size(100, 100);
        let (w, h): (u32, u32) = {
            let (a, b) = small.split_once('x').unwrap();
            (a.parse().unwrap(), b.parse().unwrap())
        };
        assert!((w * h) as f64 >= 655_360.0, "{small}");
        assert_eq!(w / h, 1);

        let wide = MiniMaxGateway::h3_image_size(8192, 1024);
        let (a, b) = wide.split_once('x').unwrap();
        let (w, h): (u32, u32) = (a.parse().unwrap(), b.parse().unwrap());
        assert!((w * h) as f64 <= 20_000_000.0, "{wide}");
        let ratio = w as f64 / h as f64;
        assert!((ratio - 3.0).abs() < 0.05, "{wide}");

        assert_eq!(MiniMaxGateway::h3_image_size(1024, 1024), "1024x1024");
    }

    #[tokio::test]
    async fn h3_image_generation_and_edit_use_official_params() {
        std::env::set_var("SDW_TEST_MINIMAX_KEY_IMG", "sk-test");
        let (base, mock) = image_server().await;
        let mut route = route(&base, "SDW_TEST_MINIMAX_KEY_IMG");
        route.model = "MiniMax-H3-Image".into();
        let gateway = MiniMaxGateway::new();
        let media = gateway
            .media(
                &route,
                &MediaRequest {
                    kind: JobKind::Image,
                    prompt: "一只橘猫".into(),
                    count: 1,
                    width: 512,
                    height: 512,
                    fps: 0,
                    duration_s: 0.0,
                    options: json!({}),
                },
            )
            .await
            .unwrap();
        assert_eq!(media.mime, "image/jpeg");
        assert_eq!(media.bytes[0], 0xff);
        {
            let submitted = mock.submitted.lock().unwrap();
            let body = &submitted[0];
            assert_eq!(body["model"], "MiniMax-H3-Image");
            assert_eq!(body["n"], 1);
            assert_eq!(body["response_format"], "url");
            assert_eq!(body["disable_prompt_enhanced"], false);
            assert_eq!(body["aigc_watermark"], false);
            let size = body["size"].as_str().unwrap();
            let (w, h) = size.split_once('x').unwrap();
            let area = w.parse::<u32>().unwrap() * h.parse::<u32>().unwrap();
            assert!((area as f64) >= 655_360.0 && (area as f64) <= 20_000_000.0);
        }
        let edit = gateway
            .edit_image(
                &route,
                &ImageEditRequest {
                    bytes: b"png-bytes".to_vec(),
                    mime: "image/png".into(),
                    mask: None,
                    prompt: "保持人物姿势，把背景换成海边".into(),
                    width: 360,
                    height: 640,
                    options: json!({"output_format": "png"}),
                },
            )
            .await
            .unwrap();
        assert_eq!(edit.mime, "image/jpeg", "本地 stub 返回 jpeg 魔数");
        let submitted = mock.submitted.lock().unwrap();
        let body = &submitted[1];
        assert_eq!(body["model"], "MiniMax-H3-Image");
        assert_eq!(body["output_format"], "png");
        assert_eq!(body["n"], 1);
        assert_eq!(
            body["images"][0]["image_url"],
            format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(b"png-bytes")
            )
        );
        assert!(body.get("disable_prompt_enhanced").is_none());
        let size = body["size"].as_str().unwrap();
        let (w, h) = size.split_once('x').unwrap();
        let (w, h) = (w.parse::<f64>().unwrap(), h.parse::<f64>().unwrap());
        assert!((w / h - 360.0 / 640.0).abs() < 0.02, "{size}");
        // 编辑不支持 mask，必须明确报错而不是静默忽略。
        let error = gateway
            .edit_image(
                &route,
                &ImageEditRequest {
                    bytes: b"png-bytes".to_vec(),
                    mime: "image/png".into(),
                    mask: Some(sdw_app::ports::AssetBytes {
                        bytes: b"mask".to_vec(),
                        mime: "image/png".into(),
                    }),
                    prompt: "改背景".into(),
                    width: 512,
                    height: 512,
                    options: json!({}),
                },
            )
            .await
            .unwrap_err();
        assert!(format!("{error:?}").contains("mask"));
    }

    #[tokio::test]
    async fn video_parameters_follow_per_model_official_limits() {
        let mut route = route("http://127.0.0.1:1", "SDW_TEST_MINIMAX_KEY_PARAM");
        route.model = "MiniMax-H3-Lite".into();
        route.options = json!({"resolution": "2K"});
        let mut req = request(1080, 1920, 2.0);
        req.options = json!({"ratio": "adaptive", "seed": 7, "prompt_optimizer": false});
        let body = MiniMaxGateway::v2_request_body(&route, &req).await;
        assert_eq!(body["resolution"], "768P", "Lite 不支持 2K");
        assert_eq!(body["duration"], 4, "Lite 最短 4 秒");
        assert_eq!(body["ratio"], "9:16", "t2va 不能传 adaptive");
        assert!(body.get("seed").is_none(), "v2 官方 schema 无 seed");
        assert!(body.get("prompt_optimizer").is_none());
        assert_eq!(body["aigc_watermark"], false);

        route.model = "MiniMax-H3-Max".into();
        route.options = json!({
            "resolution": "480P",
            "prompt_expansion_mode": "quality"
        });
        let req = request(1280, 720, 4.0);
        let body = MiniMaxGateway::v2_request_body(&route, &req).await;
        assert_eq!(body["resolution"], "480P");
        assert_eq!(body["duration"], 5, "H3-Max 最短 5 秒");
        assert_eq!(body["extra"]["prompt_expansion_mode"], "quality");

        let mut v1_route = route;
        v1_route.model = "MiniMax-Hailuo-2.3-Fast".into();
        v1_route.options = json!({"resolution": "2K"});
        let mut v1_req = request(1280, 720, 4.0);
        v1_req.prompt = "长".repeat(2500);
        let (body, duration) = MiniMaxGateway::v1_request_body(&v1_route, &v1_req);
        assert_eq!(body["resolution"], "768P", "Hailuo-2.3 不支持 2K");
        assert_eq!(duration, 6, "Hailuo-2.3 只支持 6/10 秒");
        assert_eq!(body["prompt"].as_str().unwrap().chars().count(), 2000);

        v1_route.model = "MiniMax-Hailuo-02".into();
        v1_route.options = json!({"resolution": "512P"});
        let (body, _) = MiniMaxGateway::v1_request_body(&v1_route, &request(1280, 720, 6.0));
        assert_eq!(body["resolution"], "512P");
    }
    #[tokio::test]
    async fn h3_video_reference_images_and_post_tts_are_mapped() {
        let mut route = route("http://127.0.0.1:1", "SDW_TEST_MINIMAX_KEY_REF");
        route.model = "MiniMax-H3".into();
        let mut req = request(720, 1280, 5.0);
        req.options = json!({
            "generate_audio": false,
            "reference_images": [
                {"label": "图1", "role": "character_reference", "image_url": "data:image/png;base64,QQ=="},
                {"label": "图2", "role": "scene", "image_url": "data:image/png;base64,Qg=="}
            ]
        });
        let body = MiniMaxGateway::v2_request_body(&route, &req).await;
        assert_eq!(body["generate_audio"], false);
        let content = body["content"].as_array().unwrap();
        assert_eq!(content.len(), 3);
        assert_eq!(content[1]["role"], "reference_image");
        assert_eq!(content[2]["image_url"]["url"], "data:image/png;base64,Qg==");
    }

    #[test]
    fn hailuo_prompt_extend_false_disables_prompt_optimizer() {
        let mut route = route("http://127.0.0.1:1", "SDW_TEST_MINIMAX_KEY_OPT");
        route.model = "MiniMax-Hailuo-2.3-Fast".into();
        route.options = json!({"call_method": "minimax_video_v1"});
        let mut req = request(1280, 720, 6.0);
        req.options = json!({"prompt_extend": false});
        let (body, _) = MiniMaxGateway::v1_request_body(&route, &req);
        assert_eq!(body["prompt_optimizer"], false);
    }

    #[tokio::test]
    async fn h3_image_edit_sends_all_reference_images() {
        std::env::set_var("SDW_TEST_MINIMAX_KEY_IMG_MULTI", "sk-test");
        let (base, mock) = image_server().await;
        let route = {
            let mut route = route(&base, "SDW_TEST_MINIMAX_KEY_IMG_MULTI");
            route.model = "MiniMax-H3-Image".into();
            route
        };
        let request = ImageEditRequest {
            bytes: b"base".to_vec(),
            mime: "image/png".into(),
            mask: None,
            prompt: "图1和图2的角色换到图3场景".into(),
            width: 1024,
            height: 1024,
            options: json!({
                "reference_images": [
                    {"label": "图1", "role": "base", "image_url": "data:image/png;base64,YmFzZQ=="},
                    {"label": "图2", "role": "character_reference", "image_url": "data:image/png;base64,cmVm"},
                    {"label": "图3", "role": "scene", "image_url": "data:image/png;base64,c2NlbmU="}
                ]
            }),
        };
        MiniMaxGateway::new()
            .edit_image(&route, &request)
            .await
            .unwrap();
        let submitted = mock.submitted.lock().unwrap();
        let images = submitted[0]["images"].as_array().unwrap();
        assert_eq!(images.len(), 3);
        assert_eq!(images[1]["image_url"], "data:image/png;base64,cmVm");
        assert_eq!(images[2]["image_url"], "data:image/png;base64,c2NlbmU=");
    }
}
