//! 阿里百炼原生图片网关（DashScope 多模态生成协议）。
//!
//! 百炼的 OpenAI 兼容层没有 `/images/generations` 与 `/images/edits`；图片生成与
//! 图生图必须走原生接口：
//! - `POST {root}/api/v1/services/aigc/multimodal-generation/generation`
//! - `input.messages[0].content` 里放 `{"text": ...}`，图生图再放
//!   `{"image": "data:image/...;base64,..."}`
//! - 同步返回 `output.choices[0].message.content[0].image`（有时效 URL），
//!   需要立刻下载成字节。
//!
//! key 只从 `api_key_env` 指向的环境变量读取，不落库、不回显。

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

const MAX_IMAGE_BYTES: usize = 48 * 1024 * 1024;

pub struct BailianGateway {
    http: reqwest::Client,
}

impl Default for BailianGateway {
    fn default() -> Self {
        Self::new()
    }
}

impl BailianGateway {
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
                "阿里百炼需要配置 api_key_env（环境变量名，不要填 key 本身）".into(),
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

    fn generation_url(route: &ModelRoute) -> String {
        let base = route.base_url.trim_end_matches('/');
        let root = base
            .strip_suffix("/compatible-mode/v1")
            .or_else(|| base.strip_suffix("/api/v3"))
            .unwrap_or(base);
        format!("{root}/api/v1/services/aigc/multimodal-generation/generation")
    }

    /// 千问图像编辑的多图上限：qwen-image-2.1 系列支持 1-10 张，其他系列 1-3 张。
    fn reference_limit(route: &ModelRoute) -> usize {
        let model = route.model.to_ascii_lowercase();
        if model.contains("qwen-image-2.1") || model.contains("qwen_image_2.1") {
            10
        } else {
            3
        }
    }

    /// Qwen-Image 的输出尺寸限制：总像素必须在 512*512 ~ 2048*2048 之间；
    /// 按比例缩放而不是直接报错，同时避免把底图拉变形。
    fn qwen_size(width: u32, height: u32) -> String {
        let width = width.max(1) as f64;
        let height = height.max(1) as f64;
        let min_pixels = (512.0 * 512.0) as f64;
        let max_pixels = (2048.0 * 2048.0) as f64;
        let pixels = width * height;
        let scale = if pixels < min_pixels {
            (min_pixels / pixels).sqrt()
        } else if pixels > max_pixels {
            (max_pixels / pixels).sqrt()
        } else {
            1.0
        };
        // 官方会把实际输出宽高收敛到最接近的 16 的倍数；这里先取整，保证
        // 执行记录里的尺寸与实际输出一致。
        let round16 =
            |value: f64| -> u32 { (((value.max(16.0) + 8.0) / 16.0).floor() * 16.0) as u32 };
        let mut out_w = round16(width * scale);
        let mut out_h = round16(height * scale);
        // 取整后可能越过像素上下限，再微调一档保持合法。
        let area = out_w as f64 * out_h as f64;
        if area < min_pixels {
            let factor = (min_pixels / area).sqrt();
            out_w = round16(out_w as f64 * factor);
            out_h = round16(out_h as f64 * factor);
        } else if area > max_pixels {
            let factor = (max_pixels / area).sqrt();
            out_w = round16(out_w as f64 * factor);
            out_h = round16(out_h as f64 * factor);
        }
        format!("{out_w}*{out_h}")
    }

    fn parameters(
        route: &ModelRoute,
        width: u32,
        height: u32,
        options: &Value,
        edit: bool,
    ) -> Value {
        let prompt_extend = options
            .get("prompt_extend")
            .and_then(Value::as_bool)
            .or_else(|| route.options.get("prompt_extend").and_then(Value::as_bool))
            // 图生图默认关闭自动改写，防止改写掉“保持人物/姿势/背景”等安全约束；
            // 文生图保持官方默认开启，让模型补全画面细节。
            .unwrap_or(!edit);
        let watermark = options
            .get("watermark")
            .and_then(Value::as_bool)
            .or_else(|| route.options.get("watermark").and_then(Value::as_bool))
            .unwrap_or(false);
        let mut parameters = json!({
            "n": 1,
            "watermark": watermark,
            "prompt_extend": prompt_extend,
            "size": Self::qwen_size(width, height),
        });
        if let Some(negative) = options
            .get("negative")
            .or_else(|| options.get("negative_prompt"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            // 官方 negative_prompt 上限 500 字符，超出截断。
            let negative: String = negative.chars().take(500).collect();
            parameters["negative_prompt"] = json!(negative);
        }
        if let Some(seed) = options
            .get("seed")
            .and_then(Value::as_u64)
            .or_else(|| route.options.get("seed").and_then(Value::as_u64))
        {
            // 官方 seed 范围 [0, 2147483647]。
            parameters["seed"] = json!(seed.min(2_147_483_647));
        }
        parameters
    }

    async fn request_image(
        &self,
        route: &ModelRoute,
        body: &Value,
    ) -> Result<GeneratedMedia, GatewayError> {
        let key = Self::key(route)?;
        let response = self
            .http
            .post(Self::generation_url(route))
            .timeout(Duration::from_secs(route.timeout_secs.max(1)))
            .bearer_auth(&key)
            .json(body)
            .send()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("百炼图片请求失败: {e}")))?;
        let status = response.status().as_u16();
        let text = response
            .text()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("读取百炼图片响应失败: {e}")))?;
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!(
                "百炼图片生成 HTTP {status}: {}",
                brief(&text)
            )));
        }
        let value: Value = serde_json::from_str(&text)
            .map_err(|e| GatewayError::Failed(format!("百炼图片响应不是 JSON: {e}")))?;
        let image = image_url(&value).ok_or_else(|| {
            GatewayError::Failed(
                "百炼图片响应缺少 output.choices[0].message.content[].image".into(),
            )
        })?;
        if let Some((bytes, declared_mime)) = decode_data_url(image) {
            if bytes.is_empty() {
                return Err(GatewayError::Failed("百炼返回了空图片".into()));
            }
            return Ok(GeneratedMedia {
                mime: declared_mime
                    .or_else(|| sniff_image_mime(&bytes).map(str::to_string))
                    .unwrap_or_else(|| "image/png".into()),
                bytes,
                usage: image_usage(&value),
            });
        }
        let (bytes, response_mime) = self.download_image(image, route.timeout_secs).await?;
        Ok(GeneratedMedia {
            mime: response_mime
                .or_else(|| sniff_image_mime(&bytes).map(str::to_string))
                .unwrap_or_else(|| "image/png".into()),
            bytes,
            usage: image_usage(&value),
        })
    }

    async fn download_image(
        &self,
        url: &str,
        timeout_secs: u64,
    ) -> Result<(Vec<u8>, Option<String>), GatewayError> {
        let parsed = reqwest::Url::parse(url)
            .map_err(|e| GatewayError::Failed(format!("百炼返回的图片地址不合法: {e}")))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(GatewayError::Failed(format!(
                "百炼返回的图片地址不允许: {}",
                parsed.scheme()
            )));
        }
        let response = self
            .http
            .get(parsed)
            .timeout(Duration::from_secs(timeout_secs.max(1)))
            .send()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("百炼图片下载失败: {e}")))?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!("百炼图片下载 HTTP {status}")));
        }
        if response
            .content_length()
            .is_some_and(|len| len > MAX_IMAGE_BYTES as u64)
        {
            return Err(GatewayError::Failed("百炼图片超过 48MB 上限".into()));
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
            .map_err(|e| GatewayError::Unavailable(format!("读取百炼图片失败: {e}")))?;
        if bytes.is_empty() {
            return Err(GatewayError::Failed("百炼返回了空图片".into()));
        }
        Ok((bytes.to_vec(), mime))
    }
}

#[async_trait]
impl ModelGateway for BailianGateway {
    async fn chat(
        &self,
        _route: &ModelRoute,
        _prompt: &str,
        _max_tokens: u64,
    ) -> Result<String, GatewayError> {
        Err(GatewayError::Unavailable(
            "阿里百炼原生图片网关只做图片生成；文本调用请走 OpenAI-compatible 分发".into(),
        ))
    }

    async fn media(
        &self,
        route: &ModelRoute,
        request: &MediaRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        if request.kind != JobKind::Image {
            return Err(GatewayError::Unavailable(
                "阿里百炼原生图片网关只支持图片作业".into(),
            ));
        }
        ensure_supported_image_model(route)?;
        let mut content = Vec::new();
        for reference in reference_images(&request.options)
            .into_iter()
            .take(Self::reference_limit(route))
        {
            content.push(json!({"image": reference.image_url}));
        }
        content.push(json!({"text": request.prompt}));
        let body = json!({
            "model": route.model,
            "input": {
                "messages": [{
                    "role": "user",
                    "content": content
                }]
            },
            "parameters": Self::parameters(route, request.width, request.height, &request.options, false)
        });
        self.request_image(route, &body).await
    }

    async fn edit_image(
        &self,
        route: &ModelRoute,
        request: &ImageEditRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        ensure_supported_image_model(route)?;
        if !request.mime.starts_with("image/") {
            return Err(GatewayError::Failed(format!(
                "图生图底图必须是图片（当前 {}）",
                request.mime
            )));
        }
        if request.mask.is_some() {
            return Err(GatewayError::Failed(
                "阿里百炼 qwen-image 图生图暂不支持遮罩参数，请去掉遮罩或改用支持局部重绘的模型"
                    .into(),
            ));
        }
        let encoded = base64::engine::general_purpose::STANDARD.encode(&request.bytes);
        let base_image_url = format!("data:{};base64,{encoded}", request.mime);
        let mut image_urls: Vec<String> = reference_images(&request.options)
            .into_iter()
            .take(Self::reference_limit(route))
            .map(|reference| reference.image_url)
            .collect();
        if image_urls.is_empty() {
            image_urls.push(base_image_url);
        }
        let mut content: Vec<Value> = image_urls
            .into_iter()
            .map(|image_url| json!({"image": image_url}))
            .collect();
        content.push(json!({"text": request.prompt}));
        let body = json!({
            "model": route.model,
            "input": {
                "messages": [{
                    "role": "user",
                    "content": content
                }]
            },
            "parameters": Self::parameters(route, request.width, request.height, &request.options, true)
        });
        self.request_image(route, &body).await
    }
}

/// 当前百炼原生适配器走 DashScope 多模态生成接口，已接入 qwen-image 系列；
/// 其他图片模型（如 wan2.x 旧异步接口）需要各自协议，先明确报不可用让路由降级。
fn ensure_supported_image_model(route: &ModelRoute) -> Result<(), GatewayError> {
    if route
        .model
        .trim()
        .to_ascii_lowercase()
        .starts_with("qwen-image")
    {
        return Ok(());
    }
    Err(GatewayError::Unavailable(format!(
        "百炼图片模型 {} 的原生协议尚未接入；当前支持 qwen-image 系列",
        route.model
    )))
}

fn image_url(value: &Value) -> Option<&str> {
    value
        .get("output")
        .and_then(|output| output.get("choices"))
        .and_then(Value::as_array)
        .and_then(|choices| choices.first())
        .and_then(|choice| choice.get("message"))
        .and_then(|message| message.get("content"))
        .and_then(Value::as_array)
        .and_then(|content| {
            content
                .iter()
                .find_map(|item| item.get("image").and_then(Value::as_str))
        })
        .map(str::trim)
        .filter(|url| !url.is_empty())
}

fn image_usage(value: &Value) -> UsageStats {
    let _ = value;
    UsageStats::default()
}

fn decode_data_url(url: &str) -> Option<(Vec<u8>, Option<String>)> {
    let rest = url.strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    let mime = meta
        .split(';')
        .next()
        .map(str::trim)
        .filter(|mime| mime.starts_with("image/"))
        .map(str::to_string);
    let encoded = payload.strip_prefix("base64,").unwrap_or(payload);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    Some((bytes, mime))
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
        base: Arc<Mutex<String>>,
    }

    async fn generate(State(mock): State<Mock>, Json(body): Json<Value>) -> Json<Value> {
        mock.submitted.lock().unwrap().push(body);
        let base = mock.base.lock().unwrap().clone();
        Json(json!({
            "output": {"choices": [{"message": {"role": "assistant", "content": [
                {"image": format!("{base}/out.png")}
            ]}}]},
            "usage": {"image_count": 1}
        }))
    }

    async fn image_out() -> ([(&'static str, &'static str); 1], Vec<u8>) {
        (
            [("content-type", "image/png")],
            vec![
                0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, b'i', b'm', b'g',
            ],
        )
    }

    async fn server() -> (String, Arc<Mock>) {
        let mock = Arc::new(Mock::default());
        let app = Router::new()
            .route(
                "/api/v1/services/aigc/multimodal-generation/generation",
                post(generate),
            )
            .route("/out.png", get(image_out))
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

    fn route(base: &str, env: &str) -> ModelRoute {
        ModelRoute {
            provider: "bailian".into(),
            base_url: format!("{base}/compatible-mode/v1"),
            model: "qwen-image-2.0".into(),
            api_key_env: Some(env.into()),
            timeout_secs: 30,
            options: json!({}),
        }
    }

    #[tokio::test]
    async fn generate_image_uses_native_dashscope_endpoint() {
        std::env::set_var("SDW_TEST_BAILIAN_KEY", "test-key");
        let (base, mock) = server().await;
        let request = MediaRequest {
            kind: JobKind::Image,
            prompt: "雨夜城市".into(),
            count: 1,
            width: 1024,
            height: 768,
            fps: 0,
            duration_s: 0.0,
            options: json!({"negative": "文字"}),
        };
        let media = BailianGateway::new()
            .media(&route(&base, "SDW_TEST_BAILIAN_KEY"), &request)
            .await
            .unwrap();
        assert_eq!(media.mime, "image/png");
        assert!(media.bytes.starts_with(&[0x89, b'P', b'N', b'G']));
        let submitted = mock.submitted.lock().unwrap();
        let body = &submitted[0];
        assert_eq!(body["model"], "qwen-image-2.0");
        assert_eq!(
            body["input"]["messages"][0]["content"][0]["text"],
            "雨夜城市"
        );
        assert_eq!(body["parameters"]["size"], "1024*768");
        assert_eq!(body["parameters"]["negative_prompt"], "文字");
        assert_eq!(body["parameters"]["prompt_extend"], true);
        assert_eq!(body["parameters"]["watermark"], false);
    }

    #[tokio::test]
    async fn unsupported_bailian_image_model_falls_back_without_network() {
        let route = ModelRoute {
            provider: "bailian".into(),
            base_url: "http://127.0.0.1:1/compatible-mode/v1".into(),
            model: "wan2.2-t2i-flash".into(),
            api_key_env: Some("SDW_TEST_BAILIAN_KEY_MISSING".into()),
            timeout_secs: 1,
            options: json!({}),
        };
        let request = MediaRequest {
            kind: JobKind::Image,
            prompt: "雨夜城市".into(),
            count: 1,
            width: 1024,
            height: 1024,
            fps: 0,
            duration_s: 0.0,
            options: json!({}),
        };
        let error = BailianGateway::new()
            .media(&route, &request)
            .await
            .unwrap_err();
        assert!(matches!(error, GatewayError::Unavailable(_)));
        assert!(error.to_string().contains("qwen-image"));
    }

    #[tokio::test]
    async fn edit_image_sends_base_image_in_multimodal_content() {
        std::env::set_var("SDW_TEST_BAILIAN_EDIT_KEY", "test-key");
        let (base, mock) = server().await;
        let request = ImageEditRequest {
            bytes: vec![0xff, 0xd8, 0xff, b'i', b'm', b'g'],
            mime: "image/jpeg".into(),
            mask: None,
            prompt: "二次元化，保持人物姿势".into(),
            width: 768,
            height: 1024,
            options: json!({}),
        };
        let media = BailianGateway::new()
            .edit_image(&route(&base, "SDW_TEST_BAILIAN_EDIT_KEY"), &request)
            .await
            .unwrap();
        assert_eq!(media.mime, "image/png");
        let submitted = mock.submitted.lock().unwrap();
        let content = &submitted[0]["input"]["messages"][0]["content"];
        assert!(content[0]["image"]
            .as_str()
            .unwrap()
            .starts_with("data:image/jpeg;base64,"));
        assert_eq!(content[1]["text"], "二次元化，保持人物姿势");
        assert_eq!(submitted[0]["parameters"]["size"], "768*1024");
        assert_eq!(submitted[0]["parameters"]["prompt_extend"], false);
    }

    #[test]
    fn qwen_parameters_clamp_size_seed_negative_and_allow_prompt_extend_override() {
        let route = route("https://dashscope.aliyuncs.com/v1", "SDW_TEST_BAILIAN_KEY");
        let negative = "坏".repeat(600);
        let options = json!({
            "seed": 9_999_999_999u64,
            "negative": negative,
            "prompt_extend": true
        });
        // 尺寸过小：按比例放大到 >= 512*512。
        let small = BailianGateway::parameters(&route, 100, 100, &options, true);
        assert_eq!(small["size"], "512*512");
        assert_eq!(small["prompt_extend"], true);
        assert_eq!(small["seed"], 2_147_483_647u64);
        assert_eq!(
            small["negative_prompt"].as_str().unwrap().chars().count(),
            500
        );
        // 尺寸过大：按比例缩小到 <= 2048*2048。
        let large = BailianGateway::parameters(&route, 4096, 4096, &json!({}), false);
        assert_eq!(large["size"], "2048*2048");
        assert_eq!(large["prompt_extend"], true);
        // 保持比例：竖图 1024x2048 已是合法总像素。
        let portrait = BailianGateway::parameters(&route, 1024, 2048, &json!({}), false);
        assert_eq!(portrait["size"], "1024*2048");
        assert_eq!(portrait["watermark"], false);
        let marked =
            BailianGateway::parameters(&route, 1024, 1024, &json!({"watermark": true}), false);
        assert_eq!(marked["watermark"], true);
    }
    #[tokio::test]
    async fn edit_image_sends_multiple_reference_images_in_order() {
        std::env::set_var("SDW_TEST_BAILIAN_MULTI_KEY", "test-key");
        let (base, mock) = server().await;
        let request = ImageEditRequest {
            bytes: b"base".to_vec(),
            mime: "image/png".into(),
            mask: None,
            prompt: "图1角色换到图2场景".into(),
            width: 1024,
            height: 1024,
            options: json!({
                "reference_images": [
                    {"label": "图1", "role": "base", "image_url": "data:image/png;base64,YmFzZQ=="},
                    {"label": "图2", "role": "scene", "image_url": "data:image/png;base64,c2NlbmU="}
                ]
            }),
        };
        BailianGateway::new()
            .edit_image(&route(&base, "SDW_TEST_BAILIAN_MULTI_KEY"), &request)
            .await
            .unwrap();
        let submitted = mock.submitted.lock().unwrap();
        let content = submitted[0]["input"]["messages"][0]["content"]
            .as_array()
            .unwrap();
        assert_eq!(content.len(), 3);
        assert_eq!(content[0]["image"], "data:image/png;base64,YmFzZQ==");
        assert_eq!(content[1]["image"], "data:image/png;base64,c2NlbmU=");
        assert_eq!(content[2]["text"], "图1角色换到图2场景");
    }
}
