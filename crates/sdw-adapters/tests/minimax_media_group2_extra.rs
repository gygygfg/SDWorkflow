//! 第 2 组补测：MiniMaxGateway 的轮询/下载分支，以及 SSRF 安全边界探针。

use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use sdw_adapters::minimax::MiniMaxGateway;
use sdw_app::ports::{GatewayError, MediaRequest, ModelGateway, ModelRoute};
use sdw_domain::job::JobKind;

#[derive(Clone, Default)]
struct Mock {
    base: Arc<Mutex<String>>,
    download_status: Arc<Mutex<u16>>,
    download_body: Arc<Mutex<Vec<u8>>>,
    query_mode: Arc<Mutex<String>>,
}

async fn submit(State(_mock): State<Mock>, Json(_body): Json<Value>) -> Json<Value> {
    Json(json!({ "task_id": "task-group2" }))
}

async fn query(State(mock): State<Mock>) -> Response {
    let mode = mock.query_mode.lock().unwrap().clone();
    let base = mock.base.lock().unwrap().clone();
    match mode.as_str() {
        "http_error" => (StatusCode::INTERNAL_SERVER_ERROR, "upstream boom").into_response(),
        "invalid_json" => (StatusCode::OK, "not-json").into_response(),
        "missing_url" => Json(json!({
            "task": { "id": "task-group2", "status": "succeeded", "content": {} }
        }))
        .into_response(),
        "probe_url" => Json(json!({
            "task": {
                "id": "task-group2",
                "status": "succeeded",
                "content": { "url": "http://127.0.0.1:1/__CR_PROBE_SSRF__" }
            }
        }))
        .into_response(),
        _ => Json(json!({
            "task": {
                "id": "task-group2",
                "status": "succeeded",
                "content": { "url": format!("{base}/out.mp4") },
                "duration": 5
            }
        }))
        .into_response(),
    }
}

async fn download(State(mock): State<Mock>) -> Response {
    let status = *mock.download_status.lock().unwrap();
    let body = mock.download_body.lock().unwrap().clone();
    (
        StatusCode::from_u16(status).unwrap(),
        axum::body::Body::from(body),
    )
        .into_response()
}

async fn serve(mock: Mock) -> (String, Mock) {
    let app = Router::new()
        .route("/v2/video_generation", post(submit))
        .route("/v2/query/video_generation/:id", get(query))
        .route("/out.mp4", get(download))
        .with_state(mock.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");
    *mock.base.lock().unwrap() = base.clone();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (base, mock)
}

fn route(base: &str, env: &str, timeout_secs: u64) -> ModelRoute {
    ModelRoute {
        provider: "minimax".into(),
        base_url: base.into(),
        model: "MiniMax-H3".into(),
        api_key_env: Some(env.into()),
        timeout_secs,
        options: json!({ "video_poll_interval_ms": 10 }),
    }
}

fn request() -> MediaRequest {
    MediaRequest {
        kind: JobKind::Video,
        prompt: "海边的少年打球".into(),
        count: 1,
        width: 1280,
        height: 720,
        fps: 24,
        duration_s: 5.0,
        options: json!({}),
    }
}

fn ready_mock() -> Mock {
    let mock = Mock::default();
    *mock.download_status.lock().unwrap() = 200;
    *mock.download_body.lock().unwrap() = b"mp4".to_vec();
    mock
}

#[tokio::test]
async fn minimax_media_poll_http_error_reports_status() {
    std::env::set_var("SDW_G2_MINIMAX_POLL_500", "sk-test");
    let mock = ready_mock();
    *mock.query_mode.lock().unwrap() = "http_error".into();
    let (base, _mock) = serve(mock).await;

    let error = MiniMaxGateway::new()
        .media(&route(&base, "SDW_G2_MINIMAX_POLL_500", 5), &request())
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    assert!(format!("{error:?}").contains("500"), "{error:?}");
}

#[tokio::test]
async fn minimax_media_poll_invalid_json_is_failed() {
    std::env::set_var("SDW_G2_MINIMAX_BAD_JSON", "sk-test");
    let mock = ready_mock();
    *mock.query_mode.lock().unwrap() = "invalid_json".into();
    let (base, _mock) = serve(mock).await;

    let error = MiniMaxGateway::new()
        .media(&route(&base, "SDW_G2_MINIMAX_BAD_JSON", 5), &request())
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    assert!(
        format!("{error:?}").contains("不是 JSON"),
        "unexpected error: {error:?}"
    );
}

#[tokio::test]
async fn minimax_media_succeeded_without_url_is_failed() {
    std::env::set_var("SDW_G2_MINIMAX_NO_URL", "sk-test");
    let mock = ready_mock();
    *mock.query_mode.lock().unwrap() = "missing_url".into();
    let (base, _mock) = serve(mock).await;

    let error = MiniMaxGateway::new()
        .media(&route(&base, "SDW_G2_MINIMAX_NO_URL", 5), &request())
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    assert!(format!("{error:?}").contains("url"), "{error:?}");
}

#[tokio::test]
async fn minimax_media_download_http_error_is_failed() {
    std::env::set_var("SDW_G2_MINIMAX_DL_500", "sk-test");
    let mock = ready_mock();
    *mock.download_status.lock().unwrap() = 503;
    *mock.download_body.lock().unwrap() = b"err".to_vec();
    let (base, _mock) = serve(mock).await;

    let error = MiniMaxGateway::new()
        .media(&route(&base, "SDW_G2_MINIMAX_DL_500", 5), &request())
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    assert!(format!("{error:?}").contains("503"), "{error:?}");
}

#[tokio::test]
async fn minimax_media_download_empty_body_is_failed() {
    std::env::set_var("SDW_G2_MINIMAX_DL_EMPTY", "sk-test");
    let mock = ready_mock();
    *mock.download_body.lock().unwrap() = Vec::new();
    let (base, _mock) = serve(mock).await;

    let error = MiniMaxGateway::new()
        .media(&route(&base, "SDW_G2_MINIMAX_DL_EMPTY", 5), &request())
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    assert!(format!("{error:?}").contains("为空"), "{error:?}");
}

/// 安全边界探针：非 HTTP(S) 协议（file://）的下载地址必须被拒绝，
/// 不得读取本地探针路径内容。
#[tokio::test]
async fn ssrf_probe_non_http_scheme_download_is_rejected() {
    std::env::set_var("SDW_G2_MINIMAX_SSRF_SCHEME", "sk-test");
    async fn file_query() -> Json<Value> {
        Json(json!({
            "task": {
                "id": "task-group2",
                "status": "succeeded",
                "content": { "url": "file:///__CR_PROBE_PATH__" }
            }
        }))
    }
    async fn submit() -> Json<Value> {
        Json(json!({ "task_id": "task-group2" }))
    }
    let app = Router::new()
        .route("/v2/video_generation", post(submit))
        .route("/v2/query/video_generation/:id", get(file_query));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let base = format!("http://{addr}");

    let error = MiniMaxGateway::new()
        .media(&route(&base, "SDW_G2_MINIMAX_SSRF_SCHEME", 5), &request())
        .await
        .unwrap_err();
    let message = format!("{error:?}");
    assert!(
        matches!(error, GatewayError::Unavailable(_) | GatewayError::Failed(_)),
        "{message}"
    );
    assert!(!message.contains("PROBE-LEAK"), "{message}");
}

/// 安全边界探针：指向回环地址的下载 url（探针字面量）不得被当作成功媒体返回。
#[tokio::test]
async fn ssrf_probe_loopback_download_url_is_not_success() {
    std::env::set_var("SDW_G2_MINIMAX_SSRF_LOOPBACK", "sk-test");
    let mock = ready_mock();
    *mock.query_mode.lock().unwrap() = "probe_url".into();
    let (base, _mock) = serve(mock).await;

    let result = MiniMaxGateway::new()
        .media(&route(&base, "SDW_G2_MINIMAX_SSRF_LOOPBACK", 5), &request())
        .await;
    match result {
        Ok(media) => panic!(
            "回环下载地址 http://127.0.0.1:1/__CR_PROBE_SSRF__ 不应成功返回媒体，实际字节数 {}",
            media.bytes.len()
        ),
        Err(error) => {
            assert!(
                matches!(error, GatewayError::Unavailable(_) | GatewayError::Failed(_)),
                "{error:?}"
            );
        }
    }
}
