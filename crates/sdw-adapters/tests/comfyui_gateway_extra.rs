//! ComfyUI 网关补测：Default、上传/提交/下载的 HTTP 错误、空输出、无输出超时、
//! edit_image 的 seed 覆盖。

use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use sdw_adapters::ComfyUiGateway;
use sdw_app::ports::{GatewayError, ImageEditRequest, MediaRequest, ModelGateway, ModelRoute};
use sdw_domain::job::JobKind;

async fn spawn(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

async fn ok_prompt() -> Json<Value> {
    Json(json!({"prompt_id": "p1"}))
}

async fn ok_history() -> Json<Value> {
    Json(json!({
        "p1": {
            "outputs": {
                "9": { "images": [{"filename": "out.png", "subfolder": "", "type": "output"}] }
            }
        }
    }))
}

async fn ok_view() -> Vec<u8> {
    b"png-bytes".to_vec()
}

async fn ok_upload() -> Json<Value> {
    Json(json!({"name": "up.png", "subfolder": "", "type": "input"}))
}

fn route(base: &str, timeout_secs: u64) -> ModelRoute {
    ModelRoute {
        provider: "comfyui".into(),
        base_url: base.into(),
        model: "local".into(),
        api_key_env: None,
        timeout_secs,
        options: json!({
            "workflow": {
                "3": {"inputs": {"text": "__PROMPT__", "seed": "__SEED__"}}
            }
        }),
    }
}

fn media_request() -> MediaRequest {
    MediaRequest {
        kind: JobKind::Image,
        prompt: "a cat".into(),
        count: 1,
        width: 512,
        height: 512,
        fps: 24,
        duration_s: 0.0,
        options: json!({}),
    }
}

#[test]
fn gateway_default_builds_comfyui_gateway_comfyui_rs_25() {
    let _gateway: ComfyUiGateway = Default::default();
    let _also = ComfyUiGateway::new();
}

#[tokio::test]
async fn upload_http_error_is_failed_comfyui_rs_207() {
    let app = Router::new().route(
        "/upload/image",
        post(|| async { (axum::http::StatusCode::INTERNAL_SERVER_ERROR, "upload boom") }),
    );
    let base = spawn(app).await;
    let gateway = ComfyUiGateway::new();
    let edit = ImageEditRequest {
        bytes: b"img".to_vec(),
        mime: "image/png".into(),
        mask: None,
        prompt: "p".into(),
        width: 64,
        height: 64,
        options: json!({}),
    };
    let error = gateway
        .edit_image(&route(&base, 5), &edit)
        .await
        .unwrap_err();
    match error {
        GatewayError::Failed(message) => {
            assert!(message.contains("ComfyUI 上传 HTTP 500"), "{message}");
            assert!(message.contains("upload boom"), "{message}");
        }
        other => panic!("期望 Failed，实际 {other:?}"),
    }
}

#[tokio::test]
async fn prompt_http_error_is_failed_comfyui_rs_254() {
    let app = Router::new().route(
        "/prompt",
        post(|| async { (axum::http::StatusCode::BAD_GATEWAY, "prompt down") }),
    );
    let base = spawn(app).await;
    let gateway = ComfyUiGateway::new();
    let error = gateway
        .media(&route(&base, 5), &media_request())
        .await
        .unwrap_err();
    match error {
        GatewayError::Failed(message) => {
            assert!(message.contains("ComfyUI HTTP 502"), "{message}");
            assert!(message.contains("prompt down"), "{message}");
        }
        other => panic!("期望 Failed，实际 {other:?}"),
    }
}

#[tokio::test]
async fn view_http_error_is_failed_comfyui_rs_307() {
    let app = Router::new()
        .route("/prompt", post(ok_prompt))
        .route("/history/:id", get(ok_history))
        .route(
            "/view",
            get(|| async { (axum::http::StatusCode::NOT_FOUND, "no view") }),
        );
    let base = spawn(app).await;
    let gateway = ComfyUiGateway::new();
    let error = gateway
        .media(&route(&base, 5), &media_request())
        .await
        .unwrap_err();
    match error {
        GatewayError::Failed(message) => {
            assert!(message.contains("ComfyUI 下载 HTTP 404"), "{message}");
        }
        other => panic!("期望 Failed，实际 {other:?}"),
    }
}

#[tokio::test]
async fn empty_view_body_is_failed_comfyui_rs_315() {
    let app = Router::new()
        .route("/prompt", post(ok_prompt))
        .route("/history/:id", get(ok_history))
        .route("/view", get(|| async { Vec::<u8>::new() }));
    let base = spawn(app).await;
    let gateway = ComfyUiGateway::new();
    let error = gateway
        .media(&route(&base, 5), &media_request())
        .await
        .unwrap_err();
    match error {
        GatewayError::Failed(message) => {
            assert!(message.contains("ComfyUI 输出为空"), "{message}");
        }
        other => panic!("期望 Failed，实际 {other:?}"),
    }
}

#[tokio::test]
async fn find_output_none_polls_until_timeout_comfyui_rs_368() {
    let app = Router::new()
        .route("/prompt", post(ok_prompt))
        .route(
            "/history/:id",
            get(|| async {
                Json(json!({
                    "p1": {
                        "outputs": {
                            "9": {"text": ["no media keys here"]}
                        }
                    }
                }))
            }),
        )
        .route("/view", get(ok_view));
    let base = spawn(app).await;
    let gateway = ComfyUiGateway::new();
    let error = gateway
        .media(&route(&base, 1), &media_request())
        .await
        .unwrap_err();
    match error {
        GatewayError::Failed(message) => {
            assert!(message.contains("ComfyUI 生成超时"), "{message}");
        }
        other => panic!("期望 Failed，实际 {other:?}"),
    }
}

#[tokio::test]
async fn edit_image_seed_from_options_comfyui_rs_141() {
    let submitted = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let sink = submitted.clone();
    let app = Router::new()
        .route("/upload/image", post(ok_upload))
        .route(
            "/prompt",
            post(move |Json(body): Json<Value>| {
                let sink = sink.clone();
                async move {
                    sink.lock().unwrap().push(body);
                    Json(json!({"prompt_id": "p1"}))
                }
            }),
        )
        .route("/history/:id", get(ok_history))
        .route("/view", get(ok_view));
    let base = spawn(app).await;
    let gateway = ComfyUiGateway::new();
    let mut r = route(&base, 5);
    r.options["seed"] = json!(5);
    let edit = ImageEditRequest {
        bytes: b"img".to_vec(),
        mime: "image/png".into(),
        mask: None,
        prompt: "p".into(),
        width: 64,
        height: 64,
        options: json!({"seed": 321}),
    };
    let media = gateway.edit_image(&r, &edit).await.unwrap();
    assert_eq!(media.bytes, b"png-bytes");
    assert_eq!(media.mime, "image/png");
    let submitted = submitted.lock().unwrap();
    assert_eq!(submitted.len(), 1);
    assert_eq!(submitted[0]["prompt"]["3"]["inputs"]["seed"], "321");
}
