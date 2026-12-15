//! MiniMax 云端视频网关（H3 原生 v2 协议）。
//!
//! 与 OpenAI-compatible 不同，MiniMax 的 H3 是「提交任务 → 轮询任务 → 下载 url」：
//! - 提交：`POST {base}/v2/video_generation`（Bearer key，content 数组带 text/image）
//! - 轮询：`GET  {base}/v2/query/video_generation/{task_id}`
//! - 成功：`task.content.url` 是**有时效**的下载地址，必须立刻取回字节。
//!
//! key 只从 `api_key_env` 指向的环境变量读，不落库、不回显。

use std::time::Duration;

use async_trait::async_trait;
use serde_json::{json, Value};

use sdw_app::ports::{
    GatewayError, GeneratedMedia, MediaRequest, ModelGateway, ModelRoute, UsageStats,
};
use sdw_domain::job::JobKind;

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

    async fn request_body(route: &ModelRoute, request: &MediaRequest) -> Value {
        let resolution = route
            .options
            .get("resolution")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| resolution_for(request.height).to_string());
        let duration = route
            .options
            .get("duration")
            .and_then(Value::as_u64)
            .unwrap_or_else(|| request.duration_s.round().max(0.0) as u64)
            .clamp(4, 15);
        let has_frame = first_frame(route, request).is_some();
        let ratio = match route.options.get("ratio").and_then(Value::as_str) {
            Some(value) if !value.trim().is_empty() => value.trim().to_string(),
            // 图生视频的比例由输入图决定，官方要求传 adaptive。
            _ if has_frame => "adaptive".to_string(),
            _ => ratio_for(request.width, request.height).to_string(),
        };
        let mut content = vec![json!({ "type": "text", "text": request.prompt })];
        if let Some(url) = first_frame(route, request) {
            content.push(json!({
                "type": "image_url",
                "image_url": { "url": url },
                "role": "first_frame"
            }));
        }
        if let Some(url) = option_string(route, request, "last_frame_image") {
            content.push(json!({
                "type": "image_url",
                "image_url": { "url": url },
                "role": "last_frame"
            }));
        }
        let generate_audio = route
            .options
            .get("generate_audio")
            .and_then(Value::as_bool)
            .or_else(|| {
                request
                    .options
                    .get("generate_audio")
                    .and_then(Value::as_bool)
            })
            .unwrap_or(true);
        json!({
            "model": route.model,
            "content": content,
            "resolution": resolution,
            "duration": duration,
            "ratio": ratio,
            "generate_audio": generate_audio
        })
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

/// 分辨率档位：MiniMax-H3 只认 480P / 768P / 2K。
fn resolution_for(height: u32) -> &'static str {
    if height >= 1080 {
        "2K"
    } else if height >= 720 {
        "768P"
    } else {
        "480P"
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
        Err(GatewayError::Unavailable("MiniMax 网关只做视频生成".into()))
    }

    async fn media(
        &self,
        route: &ModelRoute,
        request: &MediaRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        if request.kind != JobKind::Video {
            return Err(GatewayError::Unavailable(
                "MiniMax 网关只支持视频作业".into(),
            ));
        }
        let key = Self::key(route)?;
        let base = route.base_url.trim_end_matches('/');
        let body = Self::request_body(route, request).await;

        let response = self
            .http
            .post(format!("{base}/v2/video_generation"))
            .timeout(Duration::from_secs(route.timeout_secs))
            .bearer_auth(&key)
            .json(&body)
            .send()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("MiniMax 提交失败: {e}")))?;
        let status = response.status().as_u16();
        let text = response
            .text()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("读取 MiniMax 响应失败: {e}")))?;
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!(
                "MiniMax 提交 HTTP {status}: {}",
                brief(&text)
            )));
        }
        let created: Value = serde_json::from_str(&text)
            .map_err(|e| GatewayError::Failed(format!("MiniMax 提交响应不是 JSON: {e}")))?;
        let task_id = created
            .get("task_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| GatewayError::Failed("MiniMax 提交响应缺少 task_id".into()))?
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
                    "MiniMax 视频生成超时（{} 秒）：{task_id}",
                    route.timeout_secs
                )));
            }
            tokio::time::sleep(Duration::from_millis(poll_ms)).await;
            let response = self
                .http
                .get(format!("{base}/v2/query/video_generation/{task_id}"))
                .timeout(Duration::from_secs(route.timeout_secs))
                .bearer_auth(&key)
                .send()
                .await
                .map_err(|e| GatewayError::Unavailable(format!("MiniMax 轮询失败: {e}")))?;
            let status = response.status().as_u16();
            let text = response
                .text()
                .await
                .map_err(|e| GatewayError::Unavailable(format!("读取 MiniMax 状态失败: {e}")))?;
            if !(200..300).contains(&status) {
                return Err(GatewayError::Failed(format!(
                    "MiniMax 状态查询 HTTP {status}: {}",
                    brief(&text)
                )));
            }
            let value: Value = serde_json::from_str(&text)
                .map_err(|e| GatewayError::Failed(format!("MiniMax 状态响应不是 JSON: {e}")))?;
            // 官方默认 `{"task": {...}}`；也兼容 `response_format=flat`。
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
                // queued / running / 其它中间态
                _ => {}
            }
        }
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
    fn ratio_and_resolution_mapping() {
        assert_eq!(ratio_for(1920, 1080), "16:9");
        assert_eq!(ratio_for(1080, 1920), "9:16");
        assert_eq!(ratio_for(1024, 1024), "1:1");
        assert_eq!(ratio_for(1440, 1080), "4:3");
        assert_eq!(ratio_for(2560, 1080), "21:9");
        assert_eq!(resolution_for(1080), "2K");
        assert_eq!(resolution_for(720), "768P");
        assert_eq!(resolution_for(480), "480P");
    }
}
