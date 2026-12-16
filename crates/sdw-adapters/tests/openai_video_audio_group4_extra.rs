//! 第 4 组补测：OpenAiGateway 视频同步/异步错误路径、视频内容下载与音频生成错误/MIME 分支。

use std::sync::{Arc, Mutex};

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use serde_json::{json, Value};

use sdw_adapters::openai::OpenAiGateway;
use sdw_app::ports::{GatewayError, MediaRequest, ModelGateway, ModelRoute};
use sdw_domain::job::JobKind;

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

fn video_request() -> MediaRequest {
    MediaRequest {
        kind: JobKind::Video,
        prompt: "海浪".into(),
        count: 1,
        width: 1280,
        height: 720,
        fps: 24,
        duration_s: 2.0,
        options: json!({}),
    }
}

fn audio_request(prompt: &str, options: Value) -> MediaRequest {
    MediaRequest {
        kind: JobKind::Audio,
        prompt: prompt.into(),
        count: 1,
        width: 0,
        height: 0,
        fps: 0,
        duration_s: 0.0,
        options,
    }
}

async fn bind(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}/v1")
}

// ---------------------------------------------------------------------------
// 1) openai.rs:435 generate_video Ok(media)：sync 协议成功返回媒体
// ---------------------------------------------------------------------------
#[tokio::test]
async fn openai_generate_video_line435_sync_success_returns_media() {
    async fn handler(Json(_body): Json<Value>) -> Json<Value> {
        let encoded = base64::engine::general_purpose::STANDARD.encode(b"mp4-sync");
        Json(json!({"data":[{"b64_json": encoded, "mime_type": "video/mp4"}]}))
    }
    let base = bind(Router::new().route("/v1/videos/generations", post(handler))).await;
    let mut r = route(&base);
    r.options = json!({"video_protocol": "sync"});
    let video = OpenAiGateway::new()
        .media(&r, &video_request())
        .await
        .unwrap();
    assert_eq!(video.bytes, b"mp4-sync");
    assert_eq!(video.mime, "video/mp4");
    assert_eq!(video.usage.media_seconds, 2.0);
}

// ---------------------------------------------------------------------------
// 2) openai.rs:470 generate_video_sync 非 404/405 的失败响应
// ---------------------------------------------------------------------------
#[tokio::test]
async fn openai_generate_video_sync_line470_non_2xx_is_failed() {
    async fn handler() -> (StatusCode, &'static str) {
        (StatusCode::INTERNAL_SERVER_ERROR, "sync boom")
    }
    let base = bind(Router::new().route("/v1/videos/generations", post(handler))).await;
    let mut r = route(&base);
    r.options = json!({"video_protocol": "sync"});
    let error = OpenAiGateway::new()
        .media(&r, &video_request())
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    let message = format!("{error:?}");
    assert!(message.contains("模型 HTTP 500"), "{message}");
    assert!(message.contains("sync boom"), "{message}");
}

// ---------------------------------------------------------------------------
// 3) openai.rs:512 generate_video_async 视频提交非 2xx
// ---------------------------------------------------------------------------
#[tokio::test]
async fn openai_generate_video_async_line512_submit_non_2xx_is_failed() {
    async fn submit() -> (StatusCode, &'static str) {
        (StatusCode::INTERNAL_SERVER_ERROR, "submit boom")
    }
    let base = bind(Router::new().route("/v1/videos", post(submit))).await;
    let mut r = route(&base);
    r.options = json!({"video_protocol": "async", "video_poll_interval_ms": 250});
    let error = OpenAiGateway::new()
        .media(&r, &video_request())
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    let message = format!("{error:?}");
    assert!(message.contains("视频提交 HTTP 500"), "{message}");
    assert!(message.contains("submit boom"), "{message}");
}

// ---------------------------------------------------------------------------
// 4) openai.rs:543 generate_video_async 状态查询非 2xx
// ---------------------------------------------------------------------------
#[tokio::test]
async fn openai_generate_video_async_line543_poll_non_2xx_is_failed() {
    async fn submit() -> Json<Value> {
        Json(json!({"id": "vid-g4", "status": "queued"}))
    }
    async fn poll(Path(_id): Path<String>) -> (StatusCode, &'static str) {
        (StatusCode::SERVICE_UNAVAILABLE, "poll boom")
    }
    let base = bind(
        Router::new()
            .route("/v1/videos", post(submit))
            .route("/v1/videos/:id", get(poll)),
    )
    .await;
    let mut r = route(&base);
    r.options = json!({"video_protocol": "async", "video_poll_interval_ms": 250});
    let error = OpenAiGateway::new()
        .media(&r, &video_request())
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    let message = format!("{error:?}");
    assert!(message.contains("视频状态查询 HTTP 503"), "{message}");
    assert!(message.contains("poll boom"), "{message}");
}

// ---------------------------------------------------------------------------
// 异步视频下载辅助服务器
// ---------------------------------------------------------------------------
#[derive(Clone)]
struct AsyncMock {
    mode: &'static str,
    env_to_remove: Option<String>,
    content_headers: Arc<Mutex<Vec<HeaderMap>>>,
}

async fn async_submit(State(mock): State<AsyncMock>) -> (StatusCode, Json<Value>) {
    if mock.mode == "submit_500" {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": "submit boom"})),
        );
    }
    (
        StatusCode::OK,
        Json(json!({"id": "vid-g4", "status": "queued"})),
    )
}

async fn async_poll(State(mock): State<AsyncMock>, Path(id): Path<String>) -> Json<Value> {
    if let Some(env_name) = &mock.env_to_remove {
        std::env::remove_var(env_name);
    }
    Json(json!({"id": id, "status": "completed", "seconds": 3}))
}

async fn async_content(State(mock): State<AsyncMock>, headers: HeaderMap) -> impl IntoResponse {
    mock.content_headers.lock().unwrap().push(headers);
    if mock.mode == "content_500" {
        return (StatusCode::INTERNAL_SERVER_ERROR, Vec::<u8>::new());
    }
    (StatusCode::OK, b"mp4-content".to_vec())
}

async fn async_server(mode: &'static str, env_to_remove: Option<String>) -> (String, AsyncMock) {
    let mock = AsyncMock {
        mode,
        env_to_remove,
        content_headers: Arc::new(Mutex::new(Vec::new())),
    };
    let app = Router::new()
        .route("/v1/videos", post(async_submit))
        .route("/v1/videos/:id", get(async_poll))
        .route("/v1/videos/:id/content", get(async_content))
        .with_state(mock.clone());
    let base = bind(app).await;
    (base, mock)
}

// ---------------------------------------------------------------------------
// 5) openai.rs:605 download_video_content 缺少密钥环境变量
// ---------------------------------------------------------------------------
#[tokio::test]
async fn openai_download_video_content_line605_missing_env_is_failed() {
    let env_name = format!("SDW_G4_DL_MISSING_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&env_name, "dl-secret");
    // 提交与轮询阶段密钥存在，轮询处理器在返回 completed 前移除该变量，
    // 使得后续 download_video_content 读取时环境变量已缺失。
    let (base, _mock) = async_server("complete", Some(env_name.clone())).await;
    let mut r = route(&base);
    r.api_key_env = Some(env_name.clone());
    r.options = json!({"video_protocol": "async", "video_poll_interval_ms": 250});
    let error = OpenAiGateway::new()
        .media(&r, &video_request())
        .await
        .unwrap_err();
    std::env::remove_var(&env_name);
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    assert!(
        format!("{error:?}").contains("缺少模型密钥环境变量"),
        "{error:?}"
    );
}

// ---------------------------------------------------------------------------
// 6) openai.rs:608 download_video_content 携带 bearer 密钥
// ---------------------------------------------------------------------------
#[tokio::test]
async fn openai_download_video_content_line608_sends_bearer_auth() {
    let env_name = format!("SDW_G4_DL_BEARER_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&env_name, "dl-secret");
    let (base, mock) = async_server("complete", None).await;
    let mut r = route(&base);
    r.api_key_env = Some(env_name.clone());
    r.options = json!({"video_protocol": "async", "video_poll_interval_ms": 250});
    let result = OpenAiGateway::new().media(&r, &video_request()).await;
    std::env::remove_var(&env_name);
    let video = result.unwrap();
    assert_eq!(video.bytes, b"mp4-content");
    let headers = mock.content_headers.lock().unwrap();
    assert_eq!(
        headers[0]
            .get("authorization")
            .unwrap()
            .to_str()
            .unwrap(),
        "Bearer dl-secret"
    );
}

// ---------------------------------------------------------------------------
// 7) openai.rs:616 download_video_content 非 2xx
// ---------------------------------------------------------------------------
#[tokio::test]
async fn openai_download_video_content_line616_non_success_is_failed() {
    let (base, _mock) = async_server("content_500", None).await;
    let mut r = route(&base);
    r.options = json!({"video_protocol": "async", "video_poll_interval_ms": 250});
    let error = OpenAiGateway::new()
        .media(&r, &video_request())
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    assert!(
        format!("{error:?}").contains("视频下载 HTTP 500"),
        "{error:?}"
    );
}

// ---------------------------------------------------------------------------
// 8) openai.rs:675 generate_audio 缺少密钥环境变量
// ---------------------------------------------------------------------------
#[tokio::test]
async fn openai_generate_audio_line675_missing_env_is_failed() {
    let env_name = format!("SDW_G4_AUDIO_MISSING_{}", uuid::Uuid::new_v4().simple());
    let mut r = route("http://127.0.0.1:1/v1");
    r.api_key_env = Some(env_name);
    let error = OpenAiGateway::new()
        .media(&r, &audio_request("读这句话", json!({})))
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    assert!(
        format!("{error:?}").contains("缺少模型密钥环境变量"),
        "{error:?}"
    );
}

// ---------------------------------------------------------------------------
// 音频辅助服务器
// ---------------------------------------------------------------------------
#[derive(Clone)]
struct AudioMock {
    status: StatusCode,
    content_type: &'static str,
    body: &'static [u8],
    headers: Arc<Mutex<Vec<HeaderMap>>>,
}

async fn audio_handler(
    State(mock): State<AudioMock>,
    headers: HeaderMap,
    Json(_body): Json<Value>,
) -> (StatusCode, HeaderMap, Vec<u8>) {
    mock.headers.lock().unwrap().push(headers);
    let mut out = HeaderMap::new();
    out.insert(
        axum::http::header::CONTENT_TYPE,
        mock.content_type.parse().unwrap(),
    );
    (mock.status, out, mock.body.to_vec())
}

async fn audio_server(
    status: StatusCode,
    content_type: &'static str,
    body: &'static [u8],
) -> (String, AudioMock) {
    let mock = AudioMock {
        status,
        content_type,
        body,
        headers: Arc::new(Mutex::new(Vec::new())),
    };
    let app = Router::new()
        .route("/v1/audio/speech", post(audio_handler))
        .with_state(mock.clone());
    let base = bind(app).await;
    (base, mock)
}

// ---------------------------------------------------------------------------
// 9) openai.rs:678 generate_audio 携带 bearer 密钥
// ---------------------------------------------------------------------------
#[tokio::test]
async fn openai_generate_audio_line678_sends_bearer_auth() {
    let env_name = format!("SDW_G4_AUDIO_BEARER_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&env_name, "audio-secret");
    let (base, mock) = audio_server(StatusCode::OK, "audio/mpeg", b"mp3-bytes").await;
    let mut r = route(&base);
    r.api_key_env = Some(env_name.clone());
    let result = OpenAiGateway::new()
        .media(&r, &audio_request("读这句话", json!({})))
        .await;
    std::env::remove_var(&env_name);
    let audio = result.unwrap();
    assert_eq!(audio.bytes, b"mp3-bytes");
    let headers = mock.headers.lock().unwrap();
    assert_eq!(
        headers[0]
            .get("authorization")
            .unwrap()
            .to_str()
            .unwrap(),
        "Bearer audio-secret"
    );
}

// ---------------------------------------------------------------------------
// 10-12) openai.rs:686-688 generate_audio 非 2xx 读取状态、文本并失败
// ---------------------------------------------------------------------------
#[tokio::test]
async fn openai_generate_audio_line686_688_non_2xx_is_failed() {
    let (base, _mock) = audio_server(StatusCode::BAD_GATEWAY, "text/plain", b"tts boom").await;
    let error = OpenAiGateway::new()
        .media(&route(&base), &audio_request("读这句话", json!({})))
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    let message = format!("{error:?}");
    assert!(message.contains("模型 HTTP 502"), "{message}");
    assert!(message.contains("tts boom"), "{message}");
}

// ---------------------------------------------------------------------------
// 13) openai.rs:782 audio_mime "wav" -> "audio/wav"
// ---------------------------------------------------------------------------
#[tokio::test]
async fn openai_audio_mime_line782_wav_format_falls_back_to_wav_mime() {
    let (base, _mock) =
        audio_server(StatusCode::OK, "application/octet-stream", b"wav-bytes").await;
    let audio = OpenAiGateway::new()
        .media(
            &route(&base),
            &audio_request("读这句话", json!({"format": "wav"})),
        )
        .await
        .unwrap();
    assert_eq!(audio.bytes, b"wav-bytes");
    assert_eq!(audio.mime, "audio/wav");
}

// ---------------------------------------------------------------------------
// 14) openai.rs:783 audio_mime "opus" -> "audio/ogg"
// ---------------------------------------------------------------------------
#[tokio::test]
async fn openai_audio_mime_line783_opus_format_falls_back_to_ogg_mime() {
    let (base, _mock) = audio_server(
        StatusCode::OK,
        "application/octet-stream",
        b"opus-bytes",
    )
    .await;
    let audio = OpenAiGateway::new()
        .media(
            &route(&base),
            &audio_request("读这句话", json!({"format": "opus"})),
        )
        .await
        .unwrap();
    assert_eq!(audio.bytes, b"opus-bytes");
    assert_eq!(audio.mime, "audio/ogg");
}

// ---------------------------------------------------------------------------
// 15) openai.rs:784 audio_mime "ogg" -> "audio/ogg"
// ---------------------------------------------------------------------------
#[tokio::test]
async fn openai_audio_mime_line784_ogg_format_falls_back_to_ogg_mime() {
    let (base, _mock) = audio_server(StatusCode::OK, "application/octet-stream", b"ogg-bytes").await;
    let audio = OpenAiGateway::new()
        .media(
            &route(&base),
            &audio_request("读这句话", json!({"format": "ogg"})),
        )
        .await
        .unwrap();
    assert_eq!(audio.bytes, b"ogg-bytes");
    assert_eq!(audio.mime, "audio/ogg");
}
