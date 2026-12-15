//! ComfyUI 网关补测：下载输出的 MIME 推断（所有扩展名与兜底种类）
//! 以及 edit_image 的 seed 从 route.options 回退。

use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use sdw_adapters::ComfyUiGateway;
use sdw_app::ports::{ImageEditRequest, MediaRequest, ModelGateway, ModelRoute};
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

async fn ok_view() -> Vec<u8> {
    b"media-bytes".to_vec()
}

async fn ok_upload() -> Json<Value> {
    Json(json!({"name": "up.png", "subfolder": "", "type": "input"}))
}

fn route(base: &str) -> ModelRoute {
    ModelRoute {
        provider: "comfyui".into(),
        base_url: base.into(),
        model: "local".into(),
        api_key_env: None,
        timeout_secs: 5,
        options: json!({
            "workflow": {
                "3": {"inputs": {"text": "__PROMPT__", "seed": "__SEED__"}}
            }
        }),
    }
}

fn request(kind: JobKind) -> MediaRequest {
    MediaRequest {
        kind,
        prompt: "x".into(),
        count: 1,
        width: 64,
        height: 64,
        fps: 24,
        duration_s: 1.0,
        options: json!({}),
    }
}

#[tokio::test]
async fn mime_for_all_known_extensions_comfyui_rs_540() {
    let filename = Arc::new(Mutex::new(String::from("out.png")));
    let state = filename.clone();
    let app = Router::new()
        .route("/prompt", post(ok_prompt))
        .route(
            "/history/:id",
            get(move || {
                let state = state.clone();
                async move {
                    let name = state.lock().unwrap().clone();
                    Json(json!({
                        "p1": {
                            "outputs": {
                                "9": {"images": [{"filename": name, "subfolder": "", "type": "output"}]}
                            }
                        }
                    }))
                }
            })
        )
        .route("/view", get(ok_view));
    let base = spawn(app).await;
    let gateway = ComfyUiGateway::new();
    let cases = [
        ("a.png", JobKind::Image, "image/png"),
        ("a.jpg", JobKind::Image, "image/jpeg"),
        ("a.jpeg", JobKind::Image, "image/jpeg"),
        ("a.webp", JobKind::Image, "image/webp"),
        ("a.gif", JobKind::Image, "image/gif"),
        ("a.mp4", JobKind::Video, "video/mp4"),
        ("a.webm", JobKind::Video, "video/webm"),
        ("a.wav", JobKind::Audio, "audio/wav"),
        ("a.mp3", JobKind::Audio, "audio/mpeg"),
        ("a.flac", JobKind::Audio, "audio/flac"),
        ("a.ogg", JobKind::Audio, "audio/ogg"),
        ("a.oga", JobKind::Audio, "audio/ogg"),
        ("a.m4a", JobKind::Audio, "audio/mp4"),
    ];
    for (name, kind, expected) in cases {
        *filename.lock().unwrap() = name.to_string();
        let media = gateway.media(&route(&base), &request(kind)).await.unwrap();
        assert_eq!(media.mime, expected, "filename={name}");
        assert_eq!(media.bytes, b"media-bytes");
    }
}

#[tokio::test]
async fn mime_for_falls_back_to_kind_comfyui_rs_551() {
    let filename = Arc::new(Mutex::new(String::from("out.bin")));
    let state = filename.clone();
    let app = Router::new()
        .route("/prompt", post(ok_prompt))
        .route(
            "/history/:id",
            get(move || {
                let state = state.clone();
                async move {
                    let name = state.lock().unwrap().clone();
                    Json(json!({
                        "p1": {
                            "outputs": {
                                "9": {"videos": [{"filename": name, "subfolder": "", "type": "output"}]}
                            }
                        }
                    }))
                }
            })
        )
        .route("/view", get(ok_view));
    let base = spawn(app).await;
    let gateway = ComfyUiGateway::new();
    let cases = [
        (JobKind::Video, "video/mp4"),
        (JobKind::Audio, "audio/wav"),
        (JobKind::Image, "image/png"),
    ];
    for (kind, expected) in cases {
        *filename.lock().unwrap() = "out.bin".to_string();
        let media = gateway.media(&route(&base), &request(kind)).await.unwrap();
        assert_eq!(media.mime, expected, "kind={kind:?}");
    }
}

#[tokio::test]
async fn edit_image_seed_falls_back_to_route_option_comfyui_rs_141() {
    let submitted = Arc::new(Mutex::new(Vec::<Value>::new()));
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
        .route(
            "/history/:id",
            get(|| async {
                Json(json!({
                    "p1": {
                        "outputs": {
                            "9": {"images": [{"filename": "out.png", "subfolder": "", "type": "output"}]}
                        }
                    }
                }))
            }),
        )
        .route("/view", get(ok_view));
    let base = spawn(app).await;
    let gateway = ComfyUiGateway::new();
    let mut r = route(&base);
    r.options["seed"] = json!(77);
    let edit = ImageEditRequest {
        bytes: b"png".to_vec(),
        mime: "image/png".into(),
        mask: None,
        prompt: "p".into(),
        width: 64,
        height: 64,
        options: json!({}),
    };
    gateway.edit_image(&r, &edit).await.unwrap();
    let submitted = submitted.lock().unwrap();
    assert_eq!(submitted.len(), 1);
    // 作业没给 seed 时回退到 route.options.seed。
    assert_eq!(submitted[0]["prompt"]["3"]["inputs"]["seed"], "77");
}
