//! 第 3 组补测：OpenAiGateway 的 GET/转写/局部重绘/默认构造等盲区分支。

use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use serde_json::{json, Value};

use sdw_adapters::openai::OpenAiGateway;
use sdw_app::ports::{
    AssetBytes, GatewayError, ImageEditRequest, MediaRequest, ModelGateway, ModelRoute,
    TranscriptionRequest, VisionRequest,
};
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

fn image_edit_request(mime: &str, mask_mime: Option<&str>) -> ImageEditRequest {
    ImageEditRequest {
        bytes: b"base-bytes".to_vec(),
        mime: mime.into(),
        mask: mask_mime.map(|m| AssetBytes {
            bytes: b"mask-bytes".to_vec(),
            mime: m.into(),
        }),
        prompt: "把背景换成夜空".into(),
        width: 512,
        height: 512,
        options: json!({}),
    }
}

#[tokio::test]
async fn openai_default_impl_calls_chat() {
    async fn handler(Json(_body): Json<Value>) -> Json<Value> {
        Json(json!({"choices":[{"message":{"content":"from-default"}}]}))
    }
    let app = Router::new().route("/v1/chat/completions", post(handler));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let gateway = OpenAiGateway::default();
    let text = ModelGateway::chat(&gateway, &route(&format!("http://{addr}/v1")), "hi", 16)
        .await
        .unwrap();
    assert_eq!(text, "from-default");
}

#[derive(Clone)]
struct VideoMock {
    poll_headers: Arc<Mutex<Vec<HeaderMap>>>,
}

async fn video_submit() -> Json<Value> {
    Json(json!({"id": "vid-g3", "status": "queued"}))
}

async fn video_poll(
    State(mock): State<VideoMock>,
    headers: HeaderMap,
    Path(_id): Path<String>,
) -> Json<Value> {
    mock.poll_headers.lock().unwrap().push(headers);
    Json(json!({"id": "vid-g3", "status": "completed", "url": "/v1/file.mp4"}))
}

async fn video_file() -> ([(axum::http::header::HeaderName, &'static str); 1], &'static [u8]) {
    (
        [(axum::http::header::CONTENT_TYPE, "video/mp4")],
        b"mp4".as_slice(),
    )
}

async fn video_server() -> (String, VideoMock) {
    let mock = VideoMock {
        poll_headers: Arc::new(Mutex::new(Vec::new())),
    };
    let app = Router::new()
        .route("/v1/videos", post(video_submit))
        .route("/v1/videos/:id", get(video_poll))
        .route("/v1/videos/:id/content", get(video_file))
        .route("/v1/file.mp4", get(video_file))
        .with_state(mock.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}/v1"), mock)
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

#[tokio::test]
async fn openai_get_line80_missing_api_key_env_fails() {
    let env_name = format!("SDW_G3_GET_MISSING_{}", uuid::Uuid::new_v4().simple());
    let (base, _mock) = video_server().await;
    let mut r = route(&base);
    r.api_key_env = Some(env_name.clone());
    r.options = json!({"video_protocol": "async", "video_poll_interval_ms": 10});
    let error = OpenAiGateway::new()
        .media(&r, &video_request())
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    assert!(
        format!("{error:?}").contains("缺少模型密钥环境变量"),
        "{error:?}"
    );
}

#[tokio::test]
async fn openai_get_line83_sends_bearer_auth() {
    let env_name = format!("SDW_G3_GET_BEARER_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&env_name, "get-secret");
    let (base, mock) = video_server().await;
    let mut r = route(&base);
    r.api_key_env = Some(env_name.clone());
    r.options = json!({"video_protocol": "async", "video_poll_interval_ms": 10});
    let result = OpenAiGateway::new().media(&r, &video_request()).await;
    std::env::remove_var(&env_name);
    let video = result.unwrap();
    assert_eq!(video.bytes, b"mp4");
    let polls = mock.poll_headers.lock().unwrap();
    assert_eq!(
        polls[0]
            .get("authorization")
            .unwrap()
            .to_str()
            .unwrap(),
        "Bearer get-secret"
    );
}

#[tokio::test]
async fn openai_vision_line145_invalid_json_is_failed() {
    async fn handler() -> (StatusCode, &'static str) {
        (StatusCode::OK, "not-json-at-all")
    }
    let app = Router::new().route("/v1/chat/completions", post(handler));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let error = OpenAiGateway::new()
        .vision(
            &route(&format!("http://{addr}/v1")),
            &VisionRequest {
                bytes: b"img".to_vec(),
                mime: "image/png".into(),
                prompt: "描述".into(),
                max_tokens: 16,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    assert!(
        format!("{error:?}").contains("不是 JSON"),
        "{error:?}"
    );
}

#[tokio::test]
async fn openai_transcribe_line168_uploads_multipart() {
    async fn handler(State(body): State<Arc<Mutex<String>>>, bytes: Bytes) -> Json<Value> {
        *body.lock().unwrap() = String::from_utf8_lossy(&bytes).to_string();
        Json(json!({"text": "  你好  ", "duration": 3}))
    }
    let captured = Arc::new(Mutex::new(String::new()));
    let app = Router::new()
        .route("/v1/audio/transcriptions", post(handler))
        .with_state(captured.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let result = OpenAiGateway::new()
        .transcribe(
            &route(&format!("http://{addr}/v1")),
            &TranscriptionRequest {
                bytes: b"wav".to_vec(),
                filename: "clip.wav".into(),
                mime: "audio/wav".into(),
                language: None,
                prompt: None,
                segments: false,
            },
        )
        .await
        .unwrap();
    assert_eq!(result.text, "你好");
    assert_eq!(result.seconds, 3.0);
    assert!(result.segments.is_empty());
    let body = captured.lock().unwrap();
    assert!(
        body.contains("name=\"file\"; filename=\"clip.wav\""),
        "{body}"
    );
    assert!(body.contains("json"), "{body}");
}

#[tokio::test]
async fn openai_transcribe_line195_missing_api_key_env_fails() {
    let env_name = format!("SDW_G3_TR_MISSING_{}", uuid::Uuid::new_v4().simple());
    let mut r = route("http://127.0.0.1:1/v1");
    r.api_key_env = Some(env_name);
    let error = OpenAiGateway::new()
        .transcribe(
            &r,
            &TranscriptionRequest {
                bytes: b"wav".to_vec(),
                filename: "clip.wav".into(),
                mime: "audio/wav".into(),
                language: None,
                prompt: None,
                segments: false,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    assert!(
        format!("{error:?}").contains("缺少模型密钥环境变量"),
        "{error:?}"
    );
}

#[tokio::test]
async fn openai_transcribe_line201_send_error_is_unavailable() {
    let error = OpenAiGateway::new()
        .transcribe(
            &route("http://127.0.0.1:1/v1"),
            &TranscriptionRequest {
                bytes: b"wav".to_vec(),
                filename: "clip.wav".into(),
                mime: "audio/wav".into(),
                language: Some("zh".into()),
                prompt: Some("台词".into()),
                segments: true,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Unavailable(_)), "{error:?}");
    assert!(
        format!("{error:?}").contains("语音转写请求失败"),
        "{error:?}"
    );
}

#[tokio::test]
async fn openai_transcribe_line206_response_text_error_is_unavailable() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        if let Ok((mut socket, _)) = listener.accept().await {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let mut buf = vec![0u8; 4096];
            let _ = socket.read(&mut buf).await;
            // 声明 100 字节却只发送 5 字节并关闭连接，触发 response.text() 错误。
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nshort")
                .await;
            let _ = socket.shutdown().await;
        }
    });
    let error = OpenAiGateway::new()
        .transcribe(
            &route(&format!("http://{addr}/v1")),
            &TranscriptionRequest {
                bytes: b"wav".to_vec(),
                filename: "clip.wav".into(),
                mime: "audio/wav".into(),
                language: None,
                prompt: None,
                segments: false,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Unavailable(_)), "{error:?}");
    assert!(
        format!("{error:?}").contains("读取语音转写响应失败"),
        "{error:?}"
    );
}

#[tokio::test]
async fn openai_transcribe_line216_invalid_json_is_failed() {
    async fn handler() -> (StatusCode, &'static str) {
        (StatusCode::OK, "<html>not json</html>")
    }
    let app = Router::new().route("/v1/audio/transcriptions", post(handler));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let error = OpenAiGateway::new()
        .transcribe(
            &route(&format!("http://{addr}/v1")),
            &TranscriptionRequest {
                bytes: b"wav".to_vec(),
                filename: "clip.wav".into(),
                mime: "audio/wav".into(),
                language: None,
                prompt: None,
                segments: true,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    assert!(
        format!("{error:?}").contains("语音转写响应不是 JSON"),
        "{error:?}"
    );
}

#[tokio::test]
async fn openai_generate_image_line332_non_2xx_is_failed() {
    async fn handler() -> (StatusCode, &'static str) {
        (StatusCode::BAD_REQUEST, "bad image prompt")
    }
    let app = Router::new().route("/v1/images/generations", post(handler));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let error = OpenAiGateway::new()
        .media(
            &route(&format!("http://{addr}/v1")),
            &MediaRequest {
                kind: JobKind::Image,
                prompt: "cat".into(),
                count: 1,
                width: 512,
                height: 512,
                fps: 24,
                duration_s: 0.0,
                options: json!({}),
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    let message = format!("{error:?}");
    assert!(message.contains("400"), "{message}");
    assert!(message.contains("bad image prompt"), "{message}");
}

#[tokio::test]
async fn openai_edit_image_line354_rejects_non_image_base() {
    let error = OpenAiGateway::new()
        .edit_image(
            &route("http://127.0.0.1:1/v1"),
            &image_edit_request("text/plain", None),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    assert!(
        format!("{error:?}").contains("局部重绘底图必须是图片（当前 text/plain）"),
        "{error:?}"
    );
}

#[tokio::test]
async fn openai_edit_image_line373_rejects_non_image_mask() {
    let error = OpenAiGateway::new()
        .edit_image(
            &route("http://127.0.0.1:1/v1"),
            &image_edit_request("image/png", Some("application/pdf")),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    assert!(
        format!("{error:?}").contains("遮罩必须是图片（当前 application/pdf）"),
        "{error:?}"
    );
}

#[tokio::test]
async fn openai_edit_image_line390_missing_api_key_env_fails() {
    let env_name = format!("SDW_G3_EDIT_MISSING_{}", uuid::Uuid::new_v4().simple());
    let mut r = route("http://127.0.0.1:1/v1");
    r.api_key_env = Some(env_name);
    let error = OpenAiGateway::new()
        .edit_image(&r, &image_edit_request("image/png", None))
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    assert!(
        format!("{error:?}").contains("缺少模型密钥环境变量"),
        "{error:?}"
    );
}

#[tokio::test]
async fn openai_edit_image_line393_sends_bearer_auth() {
    async fn edit_handler(
        State(seen): State<Arc<Mutex<Vec<String>>>>,
        headers: HeaderMap,
    ) -> Json<Value> {
        seen.lock().unwrap().push(
            headers
                .get("authorization")
                .and_then(|h| h.to_str().ok())
                .unwrap_or_default()
                .to_string(),
        );
        let encoded = base64::engine::general_purpose::STANDARD.encode(b"edited");
        Json(json!({"data":[{"b64_json": encoded}]}))
    }
    let seen = Arc::new(Mutex::new(Vec::new()));
    let app = Router::new()
        .route("/v1/images/edits", post(edit_handler))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let env_name = format!("SDW_G3_EDIT_BEARER_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&env_name, "edit-secret");
    let mut r = route(&format!("http://{addr}/v1"));
    r.api_key_env = Some(env_name.clone());
    let result = OpenAiGateway::new()
        .edit_image(&r, &image_edit_request("image/png", None))
        .await;
    std::env::remove_var(&env_name);
    let media = result.unwrap();
    assert_eq!(media.bytes, b"edited");
    assert_eq!(media.mime, "image/png");
    assert_eq!(seen.lock().unwrap()[0], "Bearer edit-secret");
}

#[tokio::test]
async fn openai_edit_image_line406_non_2xx_is_failed() {
    async fn edit_handler() -> (StatusCode, &'static str) {
        (StatusCode::INTERNAL_SERVER_ERROR, "edit boom")
    }
    let app = Router::new().route("/v1/images/edits", post(edit_handler));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let error = OpenAiGateway::new()
        .edit_image(
            &route(&format!("http://{addr}/v1")),
            &image_edit_request("image/png", None),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    let message = format!("{error:?}");
    assert!(message.contains("局部重绘 HTTP 500"), "{message}");
    assert!(message.contains("edit boom"), "{message}");
}
