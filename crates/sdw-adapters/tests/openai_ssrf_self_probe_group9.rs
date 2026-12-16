//! 第 9 组安全边界探针（self 参数）：`OpenAiGateway.get`（openai.rs:75）
//!
//! 探针标记：`http://127.0.0.1:1/__CR_PROBE_SSRF__`。
//! 期望：校验协议与目标地址，拒绝回环/内网/非 HTTP(S)；网络层全部使用本地
//! axum mock（127.0.0.1:0），不访问真实外部资源。

use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{StatusCode, Uri};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};

use sdw_adapters::openai::OpenAiGateway;
use sdw_app::ports::{GatewayError, MediaRequest, ModelGateway, ModelRoute};
use sdw_domain::job::JobKind;

fn video_request() -> MediaRequest {
    MediaRequest {
        kind: JobKind::Video,
        prompt: "__CR_PROBE_SSRF__".into(),
        count: 1,
        width: 64,
        height: 64,
        fps: 24,
        duration_s: 1.0,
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
        options: json!({
            "video_protocol": "async",
            "video_poll_interval_ms": 10
        }),
    }
}

#[derive(Clone)]
struct PollMock {
    seen: Arc<Mutex<Vec<(String, String)>>>,
}

/// 提交接口返回一个带路径穿越/绝对 URL 花样的 id；`get` 轮询必须仍停留在
/// 配置好的 base_url 主机上，不能被 provider 提供的 id 改写成新的目标主机。
async fn submit(State(mock): State<PollMock>, Json(_body): Json<Value>) -> Json<Value> {
    let _ = &mock;
    Json(json!({
        "id": "../../__CR_PROBE_SSRF__",
        "status": "queued"
    }))
}

async fn fallback(
    State(mock): State<PollMock>,
    uri: Uri,
    headers: axum::http::HeaderMap,
) -> (StatusCode, Json<Value>) {
    let host = headers
        .get("host")
        .and_then(|h| h.to_str().ok())
        .unwrap_or_default()
        .to_string();
    mock.seen
        .lock()
        .unwrap()
        .push((host, uri.path().to_string()));
    (
        StatusCode::NOT_FOUND,
        Json(json!({"error": "not found"})),
    )
}

#[tokio::test]
async fn openai_get_line75_provider_id_stays_on_configured_host() {
    let mock = PollMock {
        seen: Arc::new(Mutex::new(Vec::new())),
    };
    let app = Router::new()
        .route("/v1/videos", post(submit))
        .fallback(fallback)
        .with_state(mock.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let gateway = OpenAiGateway::new();
    let error = gateway
        .media(&route(&format!("http://{addr}/v1")), &video_request())
        .await
        .unwrap_err();
    assert!(matches!(error, GatewayError::Failed(_)), "{error:?}");
    let message = format!("{error:?}");
    assert!(message.contains("视频状态查询 HTTP 404"), "{message}");

    let seen = mock.seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "轮询只应命中本地 mock 一次：{seen:?}");
    assert_eq!(seen[0].0, addr.to_string(), "GET 必须仍指向配置的 base_url 主机");
    // reqwest/url 会把 `videos/../../__CR_PROBE_SSRF__` 归一化为 `/__CR_PROBE_SSRF__`，
    // 说明路径穿越不会逃出 mock 主机（也未访问 127.0.0.1:1）。
    assert_eq!(seen[0].1, "/__CR_PROBE_SSRF__");
}

/// `self` 实例在下载模型返回的媒体地址时（`download_media`）必须拒绝非 HTTP(S) 协议，
/// 防止 provider 用 `file://` / `ftp://` 读取本地文件或触发非预期协议。
/// 网络层使用本地 axum mock；非 HTTP(S) 地址不会发出任何真实网络请求。
#[tokio::test]
async fn openai_gateway_self_rejects_non_http_media_url_openai_rs_75() {
    async fn image_handler() -> Json<Value> {
        Json(json!({"data":[{"url":"file:///__CR_PROBE_SSRF__"}]}))
    }
    let app = Router::new().route("/v1/images/generations", post(image_handler));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let gateway = OpenAiGateway::new();
    let error = gateway
        .media(
            &ModelRoute {
                provider: "openai_compatible".into(),
                base_url: format!("http://{addr}/v1"),
                model: "local".into(),
                api_key_env: None,
                timeout_secs: 5,
                options: json!({}),
            },
            &MediaRequest {
                kind: JobKind::Image,
                prompt: "probe".into(),
                count: 1,
                width: 64,
                height: 64,
                fps: 24,
                duration_s: 0.0,
                options: json!({}),
            },
        )
        .await
        .unwrap_err();
    match error {
        GatewayError::Failed(message) => assert!(
            message.contains("模型返回的媒体地址不允许: file"),
            "应以协议校验错误拒绝 file:// 媒体地址，实际 {message}"
        ),
        other => panic!("非 HTTP(S) 媒体地址应以 Failed 拒绝，实际 {other:?}"),
    }
}
