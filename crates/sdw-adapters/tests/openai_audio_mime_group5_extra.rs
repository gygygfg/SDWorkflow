//! 第 5 组补测：OpenAiGateway::generate_audio 中 audio_mime 的 aac / flac 分支
//! （src/openai.rs:785 / :786）。当 provider 响应缺少 audio/* Content-Type 时，
//! MIME 回退到请求格式映射。

use std::sync::{Arc, Mutex};

use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};

use sdw_adapters::openai::OpenAiGateway;
use sdw_app::ports::{MediaRequest, ModelGateway, ModelRoute};
use sdw_domain::job::JobKind;

#[derive(Clone)]
struct AudioMock {
    requests: Arc<Mutex<Vec<Value>>>,
}

async fn speech_handler(
    axum::extract::State(mock): axum::extract::State<AudioMock>,
    Json(body): Json<Value>,
) -> (StatusCode, HeaderMap, Vec<u8>) {
    mock.requests.lock().unwrap().push(body);
    let mut headers = HeaderMap::new();
    // 非 audio/* 的 Content-Type，触发 audio_mime 回退。
    headers.insert(
        axum::http::header::CONTENT_TYPE,
        "application/octet-stream".parse().unwrap(),
    );
    (StatusCode::OK, headers, b"audio-bytes".to_vec())
}

async fn audio_server() -> (String, AudioMock) {
    let mock = AudioMock {
        requests: Arc::new(Mutex::new(Vec::new())),
    };
    let app = Router::new()
        .route("/v1/audio/speech", post(speech_handler))
        .with_state(mock.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}/v1"), mock)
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
async fn openai_audio_mime_line785_aac_maps_to_audio_aac() {
    let (base, mock) = audio_server().await;
    let gateway = OpenAiGateway::new();
    let request = MediaRequest {
        kind: JobKind::Audio,
        prompt: "读这句话".into(),
        count: 1,
        width: 0,
        height: 0,
        fps: 0,
        duration_s: 0.0,
        options: json!({"format": "aac"}),
    };
    let media = gateway.media(&route(&base), &request).await.unwrap();
    assert_eq!(media.bytes, b"audio-bytes");
    assert_eq!(media.mime, "audio/aac");
    assert_eq!(media.usage.characters, 4);
    let requests = mock.requests.lock().unwrap();
    assert_eq!(requests[0]["response_format"], "aac");
}

#[tokio::test]
async fn openai_audio_mime_line786_flac_maps_to_audio_flac() {
    let (base, mock) = audio_server().await;
    let gateway = OpenAiGateway::new();
    let request = MediaRequest {
        kind: JobKind::Audio,
        prompt: "读这句话".into(),
        count: 1,
        width: 0,
        height: 0,
        fps: 0,
        duration_s: 0.0,
        options: json!({"format": "flac", "voice": "alloy"}),
    };
    let media = gateway.media(&route(&base), &request).await.unwrap();
    assert_eq!(media.bytes, b"audio-bytes");
    assert_eq!(media.mime, "audio/flac");
    let requests = mock.requests.lock().unwrap();
    assert_eq!(requests[0]["response_format"], "flac");
}
