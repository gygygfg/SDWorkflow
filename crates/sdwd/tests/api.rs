use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{header, Method, Request, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use futures_util::StreamExt;
use serde_json::{json, Value};
use tower::ServiceExt;

use sdw_app::ports::AgentRepo;
use sdw_app::worker::{JobTerminalHook, WorkerOutcome};
use sdw_domain::config::ConfigScope;
use sdw_domain::events::EventTopic;
use sdw_tools::ToolRegistry;
use sdwd::AppState;

const PNG_1X1: &[u8] = include_bytes!("../../../fixtures/v2/one.png");
const PNG_2X2_RED: &[u8] = include_bytes!("../../../fixtures/v2/two.png");
const PNG_BIG: &[u8] = include_bytes!("../../../fixtures/v2/big.png");

fn app() -> (Router, Arc<AppState>) {
    let state = sdwd::bootstrap::test_state();
    (sdwd::http::router(state.clone()), state)
}

fn app_with_token(token: &str) -> (Router, Arc<AppState>) {
    let state = sdwd::bootstrap::test_state_with_token(Some(token));
    (sdwd::http::router(state.clone()), state)
}

fn get(uri: &str) -> Request<Body> {
    Request::builder()
        .method(Method::GET)
        .uri(uri)
        .body(Body::empty())
        .unwrap()
}

fn post_json(uri: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn post_bytes(uri: &str, bytes: &[u8]) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from(bytes.to_vec()))
        .unwrap()
}

fn patch_json(uri: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(Method::PATCH)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn put_json(uri: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(Method::PUT)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn delete(uri: &str) -> Request<Body> {
    Request::builder()
        .method(Method::DELETE)
        .uri(uri)
        .body(Body::empty())
        .unwrap()
}

async fn json_body(resp: axum::response::Response) -> Value {
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

async fn create_project(router: &Router, name: &str) -> Value {
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/projects",
            json!({"name": name, "root_path": format!("/tmp/{name}")}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    json_body(resp).await["data"].clone()
}

#[tokio::test]
async fn health_is_public_and_returns_contract_shape() {
    let (router, _) = app();
    for uri in ["/health", "/api/v1/health"] {
        let resp = router.clone().oneshot(get(uri)).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(resp.headers().get("x-request-id").is_some());
        let body = json_body(resp).await;
        assert_eq!(body["data"]["status"], "ok");
        assert_eq!(body["data"]["schema_version"], sdw_store::SCHEMA_VERSION);
        assert!(body["meta"]["request_id"]
            .as_str()
            .unwrap()
            .starts_with("req_"));
    }
}

#[tokio::test]
async fn model_list_is_read_only_and_requires_auth() {
    let (router, state) = app();
    let resp = router.clone().oneshot(get("/api/v1/models")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(
        body["data"]["root"].as_str().unwrap(),
        state.models.root().to_string_lossy()
    );
    let items = body["data"]["items"].as_array().unwrap();
    assert!(!items.is_empty(), "真实清单不能为空");
    for item in items {
        for field in [
            "id",
            "title",
            "size_bytes",
            "installed_bytes",
            "target",
            "installed",
            "verified",
            "sha256",
            "state",
            "group_id",
            "group_label",
            "downloading",
        ] {
            assert!(!item[field].is_null(), "缺少字段 {field}");
        }
        assert!(item.get("error").is_some(), "缺少字段 error");
        assert!(!item["group_label"].as_str().unwrap().is_empty());
        assert!(item["target"]
            .as_str()
            .unwrap()
            .starts_with(|c: char| c.is_ascii_alphanumeric()));
        assert!(!item["target"].as_str().unwrap().starts_with('/'));
    }
    // 只读：不产生 .part，也不创建模型目录。
    assert!(!state.models.root().join("diffusion_models").exists());

    let (router, _) = app_with_token("secret");
    let resp = router.clone().oneshot(get("/api/v1/models")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    let body = json_body(resp).await;
    assert_eq!(body["error"]["code"], "unauthorized");

    let req = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/models")
        .header(header::AUTHORIZATION, "Bearer secret")
        .body(Body::empty())
        .unwrap();
    let resp = router.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert!(!body["data"]["items"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn model_install_queues_background_work_and_reports_failure() {
    struct FailingFetcher;

    #[async_trait::async_trait]
    impl sdw_app::models::ModelFetcher for FailingFetcher {
        async fn fetch(
            &self,
            _url: &str,
            _dest: &Path,
            _expected_size: u64,
        ) -> Result<u64, String> {
            Err("offline test".into())
        }
    }

    let base = sdwd::bootstrap::test_state();
    let mut state = Arc::try_unwrap(base).unwrap_or_else(|_| panic!("test state is unique"));
    let manifest = sdw_app::models::parse_manifest(
        r#"
version: 1
models:
  - id: tiny-test
    title: 小模型
    target: diffusion_models/tiny.safetensors
    size_bytes: 4
    presets: [test]
    huggingface:
      repo: demo/tiny
      path: diffusion_models/tiny.safetensors
      revision: main
"#,
    )
    .expect("tiny manifest");
    state.models = Arc::new(
        sdw_app::models::ModelService::new(manifest, state.home.join("models"))
            .with_fetcher(Arc::new(FailingFetcher)),
    );
    let state = Arc::new(state);
    let router = sdwd::http::router(state.clone());

    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/models/install",
            json!({ "id": "tiny-test" }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::ACCEPTED);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["status"], "queued");

    let mut failed = false;
    for _ in 0..100 {
        let resp = router.clone().oneshot(get("/api/v1/models")).await.unwrap();
        let body = json_body(resp).await;
        let item = &body["data"]["items"][0];
        if item["downloading"] == false
            && item["error"]
                .as_str()
                .is_some_and(|error| error.contains("offline test"))
        {
            assert_eq!(item["state"], "failed");
            failed = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(failed, "后台下载失败没有回写到模型清单");

    let resp = router
        .oneshot(post_json(
            "/api/v1/models/install",
            json!({ "id": "not-a-model" }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn remote_lan_requests_require_a_paired_device_token() {
    let fingerprint = "a".repeat(64);
    let base = sdwd::bootstrap::test_state_with_device(
        None,
        Some(&fingerprint),
        Some("https://192.168.1.8:8443"),
    );
    let mut app_state = Arc::try_unwrap(base).unwrap_or_else(|_| panic!("test state is unique"));
    app_state.require_device_auth_remote = true;
    let state = Arc::new(app_state);
    let grant = state.devices.issue_pairing_code().expect("pairing code");
    let paired = state
        .devices
        .pair(&grant.code, "测试手机", "android")
        .expect("paired device");
    let router = sdwd::http::router(state);
    let remote = ConnectInfo(SocketAddr::from(([192, 168, 1, 50], 40000)));

    let mut req = get("/api/v1/devices");
    req.extensions_mut().insert(remote);
    let resp = router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    let mut req = get("/api/v1/devices");
    req.headers_mut().insert(
        header::AUTHORIZATION,
        format!("Bearer {}", paired.token).parse().unwrap(),
    );
    req.extensions_mut().insert(remote);
    let resp = router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let req = get("/api/v1/devices");
    let resp = router.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn client_request_id_is_echoed_in_header_and_body() {
    let (router, _) = app();
    let req = Request::builder()
        .method(Method::GET)
        .uri("/health")
        .header("x-request-id", "req_client_1")
        .body(Body::empty())
        .unwrap();
    let resp = router.oneshot(req).await.unwrap();
    assert_eq!(resp.headers()["x-request-id"], "req_client_1");
    let body = json_body(resp).await;
    assert_eq!(body["meta"]["request_id"], "req_client_1");
}

#[tokio::test]
async fn update_status_without_config_is_explicit() {
    // 更新源只从 .env / 环境变量读取；显式空值表示关闭。
    std::env::set_var("SDW_UPDATE_URL", "");
    std::env::remove_var("SDW_UPDATE_PUBKEY");
    let (router, _) = app();

    let resp = router
        .clone()
        .oneshot(get("/api/v1/update/status"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["configured"], false);
    assert_eq!(body["data"]["available"], false);
    assert_eq!(body["data"]["current_version"], sdwd::bootstrap::VERSION);

    let resp = router
        .oneshot(post_json("/api/v1/update/check", json!({})))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["configured"], false);
    assert!(body["data"]["error"].is_null());
}

#[tokio::test]
async fn log_upload_without_config_is_explicit() {
    std::env::remove_var("SDW_LOG_UPLOAD_URL");
    std::env::remove_var("SDW_LOG_UPLOAD_TOKEN");
    let (router, _) = app();
    let resp = router
        .oneshot(post_json(
            "/api/v1/logs/upload",
            json!({ "note": "需要上传的说明" }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json_body(resp).await;
    let message = body["error"]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("日志上传未配置"),
        "unexpected message: {message}"
    );
}

#[tokio::test]
async fn log_upload_settings_roundtrip_masks_token_and_can_clear() {
    std::env::remove_var("SDW_LOG_UPLOAD_URL");
    std::env::remove_var("SDW_LOG_UPLOAD_TOKEN");
    let (router, _state) = app();

    let resp = router
        .clone()
        .oneshot(get("/api/v1/diagnostics/log-upload"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["configured"], false);
    assert_eq!(body["data"]["source"], "none");
    assert_eq!(body["data"]["editable"], true);
    assert_eq!(body["data"]["token_set"], false);

    let resp = router
        .clone()
        .oneshot(put_json(
            "/api/v1/diagnostics/log-upload",
            json!({ "url": "ftp://logs.example.com/upload", "token": "secret" }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let resp = router
        .clone()
        .oneshot(put_json(
            "/api/v1/diagnostics/log-upload",
            json!({ "url": "https://logs.example.com/upload/", "token": "sdw_secret_123456" }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let text = serde_json::to_string(&json_body(resp).await).unwrap();
    assert!(!text.contains("sdw_secret_123456"), "token leaked: {text}");
    let body: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(body["data"]["configured"], true);
    assert_eq!(body["data"]["url"], "https://logs.example.com/upload");
    assert_eq!(body["data"]["token_set"], true);
    assert_eq!(body["data"]["token_hint"], "sdw_…");
    assert_eq!(body["data"]["source"], "file");
    assert_eq!(body["data"]["editable"], true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(_state.home.join("log_upload.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    // 留空 Token = 保留已保存的 Token，只更新地址。
    let resp = router
        .clone()
        .oneshot(put_json(
            "/api/v1/diagnostics/log-upload",
            json!({ "url": "https://logs.example.com/v2", "token": "" }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["url"], "https://logs.example.com/v2");
    assert_eq!(body["data"]["token_set"], true);

    let resp = router
        .clone()
        .oneshot(delete("/api/v1/diagnostics/log-upload"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["configured"], false);
    assert_eq!(body["data"]["source"], "none");
}

#[tokio::test]
async fn diagnostics_reports_counts_and_checks() {
    let (router, _) = app();
    let project = create_project(&router, "diag").await;
    assert!(project["id"].is_string());

    let resp = router.oneshot(get("/api/v1/diagnostics")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["version"], sdwd::bootstrap::VERSION);
    assert_eq!(body["data"]["counts"]["projects"], 1);
    assert!(body["data"]["db_path"]
        .as_str()
        .unwrap()
        .ends_with("sdw.db"));
    let checks = body["data"]["checks"].as_array().unwrap();
    let database = checks
        .iter()
        .find(|check| check["name"] == "database")
        .expect("database check");
    assert_eq!(database["ok"], true);
}

#[tokio::test]
async fn create_project_returns_201_and_trimmed_name() {
    let (router, _) = app();
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/projects",
            json!({"name": "  新工程  ", "root_path": "/tmp/p"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["name"], "新工程");
    assert_eq!(body["data"]["status"], "active");
    assert_eq!(body["data"]["revision"], 1);
    assert!(body["data"]["id"].as_str().is_some());
}

#[tokio::test]
async fn list_projects_paginates_with_cursor() {
    let (router, _) = app();
    for i in 0..3 {
        create_project(&router, &format!("p{i}")).await;
    }

    let first = router
        .clone()
        .oneshot(get("/api/v1/projects?limit=2"))
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let first = json_body(first).await;
    assert_eq!(first["data"].as_array().unwrap().len(), 2);
    let cursor = first["meta"]["next_cursor"].as_str().unwrap().to_string();

    let second = router
        .clone()
        .oneshot(get(&format!("/api/v1/projects?limit=2&cursor={cursor}")))
        .await
        .unwrap();
    let second = json_body(second).await;
    assert_eq!(second["data"].as_array().unwrap().len(), 1);
    assert!(second["meta"].get("next_cursor").is_none());
}

#[tokio::test]
async fn invalid_id_and_missing_project_have_distinct_errors() {
    let (router, _) = app();

    let resp = router
        .clone()
        .oneshot(get("/api/v1/projects/not-a-uuid"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json_body(resp).await;
    assert_eq!(body["error"]["code"], "validation_error");

    let resp = router
        .clone()
        .oneshot(get("/api/v1/projects/0190f000-0000-7000-8000-000000000000"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let body = json_body(resp).await;
    assert_eq!(body["error"]["code"], "not_found");
    assert!(body["error"]["request_id"].as_str().is_some());
}

#[tokio::test]
async fn blank_project_name_is_422() {
    let (router, _) = app();
    let resp = router
        .oneshot(post_json(
            "/api/v1/projects",
            json!({"name": "   ", "root_path": "/tmp/p"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json_body(resp).await;
    assert_eq!(body["error"]["code"], "validation_error");
    assert!(body["error"]["message"]
        .as_str()
        .unwrap()
        .contains("不能为空"));
}

#[tokio::test]
async fn update_and_delete_project_roundtrip() {
    let (router, _) = app();
    let project = create_project(&router, "旧名字").await;
    let id = project["id"].as_str().unwrap().to_string();

    let resp = router
        .clone()
        .oneshot(patch_json(
            &format!("/api/v1/projects/{id}"),
            json!({"name": "新名字"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["name"], "新名字");
    assert_eq!(body["data"]["revision"], 2);

    let resp = router
        .clone()
        .oneshot(delete(&format!("/api/v1/projects/{id}")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);

    let resp = router
        .oneshot(get(&format!("/api/v1/projects/{id}")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn auth_is_enforced_when_token_configured() {
    let (router, _) = app_with_token("secret");

    let resp = router
        .clone()
        .oneshot(get("/api/v1/projects"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    let body = json_body(resp).await;
    assert_eq!(body["error"]["code"], "unauthorized");

    let req = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/projects")
        .header(header::AUTHORIZATION, "Bearer secret")
        .body(Body::empty())
        .unwrap();
    let resp = router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let req = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/projects")
        .header(header::COOKIE, "sdw_token=secret")
        .body(Body::empty())
        .unwrap();
    let resp = router.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn loopback_ui_issues_token_cookie() {
    use axum::extract::ConnectInfo;
    use std::net::SocketAddr;

    let (router, _) = app_with_token("secret");

    let mut req = get("/ui/");
    req.extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 40001))));
    let resp = router.clone().oneshot(req).await.unwrap();
    let cookie = resp
        .headers()
        .get(header::SET_COOKIE)
        .expect("回环打开 UI 应下发 token Cookie")
        .to_str()
        .unwrap()
        .to_string();
    assert!(cookie.starts_with("sdw_token=secret;"));
    assert!(cookie.contains("HttpOnly"));
    assert_eq!(
        resp.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );

    // 带着这个 Cookie 访问业务接口应放行。
    let req = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/projects")
        .header(header::COOKIE, "sdw_token=secret")
        .body(Body::empty())
        .unwrap();
    let resp = router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    // 非回环连接（例如 LAN 上的手机）不下发，仍然要求显式 token。
    let mut req = get("/ui/");
    req.extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([192, 168, 1, 20], 40002))));
    let resp = router.clone().oneshot(req).await.unwrap();
    assert!(resp.headers().get(header::SET_COOKIE).is_none());

    // 已经带正确 Cookie 时不重复下发。
    let req = Request::builder()
        .method(Method::GET)
        .uri("/ui/")
        .header(header::COOKIE, "sdw_token=secret")
        .body(Body::empty())
        .unwrap();
    let mut req = req;
    req.extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 40003))));
    let resp = router.oneshot(req).await.unwrap();
    assert!(resp.headers().get(header::SET_COOKIE).is_none());
}

#[tokio::test]
async fn job_flow_and_project_filter() {
    let (router, _) = app();
    let project = create_project(&router, "p").await;
    let project_id = project["id"].as_str().unwrap().to_string();

    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/jobs",
            json!({"project_id": project_id, "kind": "image", "input": {"prompt": "cat"}}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let job = json_body(resp).await["data"].clone();
    assert_eq!(job["state"], "queued");
    let job_id = job["id"].as_str().unwrap().to_string();

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/jobs/{job_id}/claim"),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(json_body(resp).await["data"]["state"], "running");

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/jobs/{job_id}/complete"),
            json!({"output": {"asset_id": "a"}}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(json_body(resp).await["data"]["state"], "succeeded");

    let resp = router
        .clone()
        .oneshot(get(&format!(
            "/api/v1/jobs?project_id={project_id}&limit=50"
        )))
        .await
        .unwrap();
    let body = json_body(resp).await;
    assert_eq!(body["data"].as_array().unwrap().len(), 1);
    assert_eq!(body["data"][0]["id"], job_id);
}

#[tokio::test]
async fn delete_job_requires_confirmation_and_rejects_running() {
    let (router, _) = app();
    let project = create_project(&router, "delete-job").await;
    let project_id = project["id"].as_str().unwrap().to_string();

    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/jobs",
            json!({"project_id": project_id, "kind": "text", "input": {"prompt": "queued"}}),
        ))
        .await
        .unwrap();
    let queued_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let resp = router
        .clone()
        .oneshot(delete(&format!("/api/v1/jobs/{queued_id}")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let resp = router
        .clone()
        .oneshot(delete(&format!("/api/v1/jobs/{queued_id}?confirm=true")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/jobs/{queued_id}")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/jobs",
            json!({"project_id": project_id, "kind": "text", "input": {"prompt": "running"}}),
        ))
        .await
        .unwrap();
    let running_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/jobs/{running_id}/claim"),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = router
        .clone()
        .oneshot(delete(&format!("/api/v1/jobs/{running_id}?confirm=true")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);
    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/jobs/{running_id}")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/jobs/{running_id}/cancel"),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let resp = router
        .oneshot(delete(&format!("/api/v1/jobs/{running_id}?confirm=true")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn cancel_job_from_queue_and_running() {
    let (router, _) = app();
    let project = create_project(&router, "cancel").await;
    let project_id = project["id"].as_str().unwrap().to_string();

    // 排队中直接取消。
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/jobs",
            json!({"project_id": project_id, "kind": "text", "input": {"prompt": "a"}}),
        ))
        .await
        .unwrap();
    let queued = json_body(resp).await["data"].clone();
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/jobs/{}/cancel", queued["id"].as_str().unwrap()),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(json_body(resp).await["data"]["state"], "cancelled");

    // 终态再取消 -> 冲突。
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/jobs/{}/cancel", queued["id"].as_str().unwrap()),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);
    let body = json_body(resp).await;
    assert_eq!(body["error"]["code"], "conflict");

    // 运行中也可以取消（worker 之后的结果不能覆盖）。
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/jobs",
            json!({"project_id": project_id, "kind": "image", "input": {"prompt": "b"}}),
        ))
        .await
        .unwrap();
    let job = json_body(resp).await["data"].clone();
    let job_id = job["id"].as_str().unwrap();
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/jobs/{job_id}/claim"),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/jobs/{job_id}/cancel"),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(json_body(resp).await["data"]["state"], "cancelled");

    // 取消后 worker/手工完成不能再改回 succeeded。
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/jobs/{job_id}/complete"),
            json!({"output": {"ok": true}}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn batch_cancel_jobs_is_partial_and_validated() {
    let (router, _) = app();
    let project = create_project(&router, "batch-cancel").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let mut jobs = Vec::new();
    for prompt in ["a", "b", "c"] {
        let resp = router
            .clone()
            .oneshot(post_json(
                "/api/v1/jobs",
                json!({"project_id": project_id, "kind": "text", "input": {"prompt": prompt}}),
            ))
            .await
            .unwrap();
        jobs.push(
            json_body(resp).await["data"]["id"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }

    // 先单独取消第一个，批量里再取消它 → 该项失败。
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/jobs/{}/cancel", jobs[0]),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/jobs/batch/cancel",
            json!({"job_ids": jobs}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["ok_count"], 2);
    assert_eq!(body["data"]["failed_count"], 1);
    let items = body["data"]["items"].as_array().unwrap();
    assert_eq!(items[0]["job_id"], jobs[0].as_str());
    assert_eq!(items[0]["ok"], false);
    assert!(items[0]["error"].is_string());
    assert_eq!(items[1]["ok"], true);
    assert_eq!(items[2]["ok"], true);

    for id in &jobs {
        let resp = router
            .clone()
            .oneshot(get(&format!("/api/v1/jobs/{id}")))
            .await
            .unwrap();
        assert_eq!(json_body(resp).await["data"]["state"], "cancelled");
    }

    // 不存在的作业只记在该项。
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/jobs/batch/cancel",
            json!({"job_ids": ["0190f000-0000-7000-8000-000000000000"]}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["failed_count"], 1);

    for case in [
        json!({"job_ids": []}),
        json!({"job_ids": [jobs[0].clone(), jobs[0].clone()]}),
        json!({"job_ids": (0..101)
            .map(|_| "0190f000-0000-7000-8000-000000000000")
            .collect::<Vec<_>>()}),
    ] {
        let resp = router
            .clone()
            .oneshot(post_json("/api/v1/jobs/batch/cancel", case.clone()))
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "case={case}"
        );
    }
}

#[tokio::test]
async fn audio_and_video_jobs_are_accepted() {
    let (router, _) = app();
    let project = create_project(&router, "media").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    for kind in ["audio", "video"] {
        let resp = router
            .clone()
            .oneshot(post_json(
                "/api/v1/jobs",
                json!({
                    "project_id": project_id,
                    "kind": kind,
                    "input": {"prompt": "hello", "voice": "alloy", "seconds": 3}
                }),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::CREATED, "{kind}");
        let job = json_body(resp).await["data"].clone();
        assert_eq!(job["kind"], kind);
        assert_eq!(job["state"], "queued");
    }

    // 图生视频直接建作业：首帧/末帧参数都可以传图片 ID 或视频 ID，系统执行时自动抽帧。
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/jobs",
            json!({
                "project_id": project_id,
                "kind": "video",
                "input": {
                    "prompt": "承接上个镜头继续",
                    "first_frame_asset_id": "0190f000-0000-7000-8000-000000000011",
                    "last_frame_asset_id": "0190f000-0000-7000-8000-000000000012"
                }
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let video_job = json_body(resp).await["data"].clone();
    assert_eq!(video_job["state"], "queued");
    assert_eq!(
        video_job["input"]["first_frame_asset_id"],
        "0190f000-0000-7000-8000-000000000011"
    );
    assert_eq!(
        video_job["input"]["last_frame_asset_id"],
        "0190f000-0000-7000-8000-000000000012"
    );

    // 图生图直接建作业：asset_id 可传任意版本素材 ID 作为模板底图。
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/jobs",
            json!({
                "project_id": project_id,
                "kind": "image",
                "input": {
                    "prompt": "换成雪景",
                    "asset_id": "0190f000-0000-7000-8000-000000000021"
                }
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let image_job = json_body(resp).await["data"].clone();
    assert_eq!(image_job["state"], "queued");
    assert_eq!(
        image_job["input"]["asset_id"],
        "0190f000-0000-7000-8000-000000000021"
    );

    // ASR 作业只需要音频素材 id，不需要 prompt。
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/jobs",
            json!({
                "project_id": project_id,
                "kind": "asr",
                "input": {"asset_id": "0190f000-0000-7000-8000-000000000001"}
            }),
        ))
        .await
        .unwrap();
    let status = resp.status();
    let body = json_body(resp).await;
    assert_eq!(body["data"]["kind"], "asr", "status={status} body={body}");

    // 逐镜头 VLM：视频素材 + shots 标记同样是一个 vision 作业。
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/jobs",
            json!({
                "project_id": project_id,
                "kind": "vision",
                "input": {
                    "asset_id": "0190f000-0000-7000-8000-000000000002",
                    "prompt": "描述这个镜头",
                    "shots": true
                }
            }),
        ))
        .await
        .unwrap();
    let status = resp.status();
    let body = json_body(resp).await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    assert_eq!(body["data"]["kind"], "vision");
    assert_eq!(body["data"]["input"]["shots"], true);

    // 白模 AI：text 作业 + format=blockout（由 worker 调文本模型）。
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/jobs",
            json!({
                "project_id": project_id,
                "kind": "text",
                "input": {
                    "prompt": "两个人隔着长桌对峙",
                    "format": "blockout",
                    "max_objects": 20
                }
            }),
        ))
        .await
        .unwrap();
    let status = resp.status();
    let body = json_body(resp).await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    assert_eq!(body["data"]["kind"], "text");
    assert_eq!(body["data"]["input"]["format"], "blockout");

    // 图片局部重绘：image 作业 + 底图/遮罩素材。
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/jobs",
            json!({
                "project_id": project_id,
                "kind": "image",
                "input": {
                    "prompt": "把背景换成夜空",
                    "asset_id": "0190f000-0000-7000-8000-000000000003",
                    "mask_asset_id": "0190f000-0000-7000-8000-000000000004"
                }
            }),
        ))
        .await
        .unwrap();
    let status = resp.status();
    let body = json_body(resp).await;
    assert_eq!(status, StatusCode::CREATED, "body={body}");
    assert_eq!(body["data"]["kind"], "image");
    assert_eq!(
        body["data"]["input"]["mask_asset_id"],
        "0190f000-0000-7000-8000-000000000004"
    );
}

#[tokio::test]
async fn video_shots_reject_non_video_and_missing_assets() {
    let (router, _) = app();
    let project = create_project(&router, "shots").await;
    let project_id = project["id"].as_str().unwrap();
    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename=one.png"),
            PNG_1X1,
        ))
        .await
        .unwrap();
    let asset_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{asset_id}/shots"),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let missing = sdw_domain::ids::AssetId::new();
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{missing}/shots"),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn video_shots_returns_deterministic_motion_evidence() {
    if !ffmpeg_available() {
        return;
    }
    let (router, _) = app();
    let project = create_project(&router, "shots-evidence").await;
    let project_id = project["id"].as_str().unwrap();
    let dir =
        std::env::temp_dir().join(format!("sdw-api-shots-{}", sdw_domain::ids::AssetId::new()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("static.mp4");
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=gray:duration=2:size=128x72:rate=10",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&path)
        .status()
        .unwrap();
    assert!(status.success());
    let bytes = std::fs::read(&path).unwrap();
    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename=static.mp4"),
            &bytes,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let asset_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let resp = router
        .oneshot(post_json(
            &format!("/api/v1/assets/{asset_id}/shots"),
            json!({}),
        ))
        .await
        .unwrap();
    let status = resp.status();
    let body = json_body(resp).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["shots"].as_array().unwrap().len(), 1);
    assert_eq!(
        body["data"]["shots"][0]["evidence"]["motion_hint"],
        "frozen"
    );
    assert_ne!(
        body["data"]["shots"][0]["evidence"]["sampled_frames"],
        json!(0)
    );
    assert!(body["data"]["evidence_error"].is_null());
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn asr_segments_apply_to_timeline() {
    let (router, _) = app();
    let project = create_project(&router, "asr-apply").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/jobs",
            json!({
                "project_id": project_id,
                "kind": "asr",
                "input": {"asset_id": "0190f000-0000-7000-8000-000000000001"}
            }),
        ))
        .await
        .unwrap();
    let job_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    for (path, body) in [
        ("claim", json!({})),
        (
            "complete",
            json!({"output": {"segments": [
                {"start": 0.0, "end": 1.2, "text": "第一句"},
                {"start": 1.2, "end": 2.4, "text": "第二句"}
            ]}}),
        ),
    ] {
        let resp = router
            .clone()
            .oneshot(post_json(&format!("/api/v1/jobs/{job_id}/{path}"), body))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{path}");
    }

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/jobs/{job_id}/asr/apply"),
            json!({"expected_revision": 0, "mode": "replace"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let timeline = json_body(resp).await["data"].clone();
    assert_eq!(timeline["revision"], 1);
    let text_track = timeline["doc"]["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|track| track["kind"] == "text")
        .unwrap();
    assert_eq!(text_track["clips"].as_array().unwrap().len(), 2);
    assert_eq!(text_track["clips"][0]["text"], "第一句");
    assert_eq!(text_track["clips"][0]["start_ms"], 0);
    assert_eq!(text_track["clips"][0]["duration_ms"], 1200);

    // 旧 revision 不能覆盖。
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/jobs/{job_id}/asr/apply"),
            json!({"expected_revision": 0}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/jobs/{job_id}/asr/apply"),
            json!({"expected_revision": 1, "mode": "bad"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn completing_queued_job_is_conflict() {
    let (router, _) = app();
    let project = create_project(&router, "p").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/jobs",
            json!({"project_id": project_id, "kind": "text", "input": {}}),
        ))
        .await
        .unwrap();
    let job_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let resp = router
        .oneshot(post_json(
            &format!("/api/v1/jobs/{job_id}/complete"),
            json!({"output": {}}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);
    let body = json_body(resp).await;
    assert_eq!(body["error"]["code"], "conflict");
}

#[tokio::test]
async fn assets_list_is_empty_for_new_project() {
    let (router, _) = app();
    let project = create_project(&router, "p").await;
    let id = project["id"].as_str().unwrap();
    let resp = router
        .oneshot(get(&format!("/api/v1/projects/{id}/assets")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"], json!([]));
}

#[tokio::test]
async fn upload_records_auto_quality_labels() {
    let (router, _) = app();
    let project = create_project(&router, "quality").await;
    let id = project["id"].as_str().unwrap();

    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{id}/assets?filename=big.png"),
            PNG_BIG,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let asset = json_body(resp).await["data"].clone();
    assert_eq!(asset["quality"], "pass");
    let asset_id = asset["id"].as_str().unwrap().to_string();
    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/assets/{asset_id}/labels")))
        .await
        .unwrap();
    let labels = json_body(resp).await["data"].as_array().unwrap().clone();
    assert!(labels
        .iter()
        .any(|label| label["key"] == "quality" && label["value"] == "pass"));
    assert!(!labels.iter().any(|label| label["key"] == "quality_reason"));

    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{id}/assets?filename=small.png"),
            PNG_1X1,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let small = json_body(resp).await["data"].clone();
    assert_eq!(small["quality"], "fail");
    let small_id = small["id"].as_str().unwrap().to_string();
    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/assets/{small_id}/labels")))
        .await
        .unwrap();
    let labels = json_body(resp).await["data"].as_array().unwrap().clone();
    assert!(labels
        .iter()
        .any(|label| label["key"] == "quality" && label["value"] == "fail"));
    assert!(labels
        .iter()
        .any(|label| label["key"] == "quality_reason" && label["value"] == "too_small"));

    // 去重命中不会重复打标签。
    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{id}/assets?filename=copy.png"),
            PNG_1X1,
        ))
        .await
        .unwrap();
    let copy = json_body(resp).await["data"].clone();
    assert_eq!(copy["id"], small["id"]);
    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/assets/{small_id}/labels")))
        .await
        .unwrap();
    let body = json_body(resp).await;
    let labels = body["data"].as_array().unwrap();
    assert_eq!(
        labels
            .iter()
            .filter(|label| label["key"] == "quality")
            .count(),
        1
    );
}

#[tokio::test]
async fn upload_asset_dedupes_by_content_hash() {
    let (router, _) = app();
    let project = create_project(&router, "p").await;
    let id = project["id"].as_str().unwrap();
    let png = PNG_1X1;

    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{id}/assets?filename=cat.png"),
            png,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let first = json_body(resp).await;
    assert_eq!(first["data"]["kind"], "image");
    assert!(first["data"]["rel_path"]
        .as_str()
        .unwrap()
        .ends_with(".png"));
    assert_eq!(first["data"]["size_bytes"], png.len() as u64);
    let asset_id = first["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(first["data"]["hash"].as_str().unwrap().len(), 64);

    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{id}/assets?filename=copy.png"),
            png,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let second = json_body(resp).await;
    assert_eq!(second["data"]["id"], asset_id);

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/projects/{id}/assets")))
        .await
        .unwrap();
    let body = json_body(resp).await;
    assert_eq!(body["data"].as_array().unwrap().len(), 1);

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/assets/{asset_id}/file")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()[header::CONTENT_TYPE].to_str().unwrap(),
        "image/png"
    );
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(bytes.as_ref(), png);

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/assets/{asset_id}/thumb?w=16")))
        .await
        .unwrap();
    if resp.status() != StatusCode::OK {
        let status = resp.status();
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        panic!("thumb {status}: {}", String::from_utf8_lossy(&body));
    }
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()[header::CONTENT_TYPE].to_str().unwrap(),
        "image/jpeg"
    );
    let thumb = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(&thumb[..2], &[0xFF, 0xD8]);

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/assets/{asset_id}/thumb?w=16")))
        .await
        .unwrap();
    let cached = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(cached, thumb);

    let missing = "0190f000-0000-7000-8000-000000000000";
    let resp = router
        .oneshot(get(&format!("/api/v1/assets/{missing}/file")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn upload_asset_validates_filename_body_and_project() {
    let (router, _) = app();
    let project = create_project(&router, "p").await;
    let id = project["id"].as_str().unwrap();
    let png = PNG_1X1;

    let resp = router
        .clone()
        .oneshot(post_bytes(&format!("/api/v1/projects/{id}/assets"), png))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json_body(resp).await["error"]["code"], "validation_error");

    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{id}/assets?filename=empty.png"),
            b"",
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let missing = "0190f000-0000-7000-8000-000000000000";
    let resp = router
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{missing}/assets?filename=a.png"),
            png,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn oversized_upload_is_413() {
    let (router, _) = app();
    let project = create_project(&router, "p").await;
    let id = project["id"].as_str().unwrap().to_string();
    let body = vec![0u8; 65 * 1024 * 1024];
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/v1/projects/{id}/assets?filename=big.bin"))
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, body.len())
        .body(Body::from(body))
        .unwrap();
    let resp = router.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(json_body(resp).await["error"]["code"], "payload_too_large");
}

#[tokio::test]
async fn unknown_route_returns_json_404() {
    let (router, _) = app();
    let resp = router.oneshot(get("/api/v1/nope")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let body = json_body(resp).await;
    assert_eq!(body["error"]["code"], "not_found");
}

#[tokio::test]
async fn config_global_crud_and_history() {
    let (router, _) = app();
    let path = "/api/v1/config/models/default";

    let resp = router
        .clone()
        .oneshot(put_json(path, json!({"value": {"id": "a"}})))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let first = json_body(resp).await;
    assert_eq!(first["data"]["revision"], 1);
    assert_eq!(first["data"]["value"]["id"], "a");

    let resp = router
        .clone()
        .oneshot(put_json(path, json!({"value": {"id": "b"}})))
        .await
        .unwrap();
    let second = json_body(resp).await;
    assert_eq!(second["data"]["revision"], 2);

    let resp = router
        .clone()
        .oneshot(get(&format!("{path}/versions")))
        .await
        .unwrap();
    let versions = json_body(resp).await;
    assert_eq!(versions["data"].as_array().unwrap().len(), 2);
    assert_eq!(versions["data"][0]["revision"], 1);

    let resp = router
        .clone()
        .oneshot(get("/api/v1/config/models"))
        .await
        .unwrap();
    let list = json_body(resp).await;
    assert_eq!(list["data"].as_array().unwrap().len(), 1);

    let resp = router.clone().oneshot(delete(path)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    let resp = router.clone().oneshot(get(path)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn cost_confirmation_setting_is_persisted_for_desktop_config_page() {
    let (router, _) = app();
    let path = "/api/v1/config/cost/confirmation?scope=global";
    let resp = router
        .clone()
        .oneshot(put_json(path, json!({"value": {"enabled": false}})))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let saved = json_body(resp).await;
    assert_eq!(saved["data"]["value"]["enabled"], false);

    let resp = router
        .oneshot(get("/api/v1/config/cost/confirmation/resolve?scope=global"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let resolved = json_body(resp).await;
    assert_eq!(resolved["data"]["value"]["enabled"], false);
}

#[tokio::test]
async fn config_project_scope_is_separate_and_requires_project() {
    let (router, _) = app();
    let project = create_project(&router, "p").await;
    let pid = project["id"].as_str().unwrap();
    let path = format!("/api/v1/config/routing/default?scope=project&project_id={pid}");

    let resp = router
        .clone()
        .oneshot(put_json(&path, json!({"value": {"mode": "cloud"}})))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["scope"], "project");
    assert_eq!(body["data"]["project_id"], pid);

    let resp = router
        .clone()
        .oneshot(get("/api/v1/config/routing/default"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    let missing = "0190f000-0000-7000-8000-000000000000";
    let resp = router
        .clone()
        .oneshot(get(&format!(
            "/api/v1/config/routing/default?scope=project&project_id={missing}"
        )))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    let resp = router
        .oneshot(get("/api/v1/config/routing?scope=project"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn config_rejects_null_value_and_bad_key() {
    let (router, _) = app();
    let resp = router
        .clone()
        .oneshot(put_json(
            "/api/v1/config/models/default",
            json!({"value": null}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let resp = router
        .oneshot(put_json(
            "/api/v1/config/bad%20kind/default",
            json!({"value": {}}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn timeline_save_checks_revision_and_reloads() {
    let (router, _) = app();
    let project = create_project(&router, "p").await;
    let id = project["id"].as_str().unwrap();
    let path = format!("/api/v1/projects/{id}/timeline");

    let resp = router.clone().oneshot(get(&path)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let empty = json_body(resp).await;
    assert_eq!(empty["data"]["revision"], 0);
    assert_eq!(empty["data"]["doc"]["fps"], 30);

    let doc = json!({
        "fps": 30,
        "width": 1920,
        "height": 1080,
        "tracks": [{
            "id": "v1",
            "kind": "video",
            "clips": [{
                "id": "c1",
                "asset_id": null,
                "start_ms": 0,
                "duration_ms": 1000,
                "label": "first"
            }]
        }]
    });
    let resp = router
        .clone()
        .oneshot(put_json(&path, json!({"doc": doc, "expected_revision": 0})))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let saved = json_body(resp).await;
    assert_eq!(saved["data"]["revision"], 1);
    assert_eq!(saved["data"]["doc"]["tracks"][0]["clips"][0]["id"], "c1");

    let resp = router
        .clone()
        .oneshot(put_json(&path, json!({"doc": doc, "expected_revision": 0})))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);
    let conflict = json_body(resp).await;
    assert_eq!(conflict["error"]["code"], "revision_conflict");
    assert_eq!(conflict["error"]["details"]["current_revision"], 1);

    let resp = router.clone().oneshot(get(&path)).await.unwrap();
    let loaded = json_body(resp).await;
    assert_eq!(loaded["data"]["revision"], 1);
    assert_eq!(
        loaded["data"]["doc"]["tracks"][0]["clips"][0]["label"],
        "first"
    );
}

#[tokio::test]
async fn timeline_rejects_invalid_doc_and_missing_project() {
    let (router, _) = app();
    let project = create_project(&router, "p").await;
    let id = project["id"].as_str().unwrap();

    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/projects/{id}/timeline"),
            json!({
                "doc": {"fps": 0, "width": 1920, "height": 1080, "tracks": []},
                "expected_revision": 0
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let missing = "0190f000-0000-7000-8000-000000000000";
    let resp = router
        .oneshot(get(&format!("/api/v1/projects/{missing}/timeline")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn branches_create_copy_switch_and_isolate_revisions() {
    let (router, _) = app();
    let project = create_project(&router, "branches").await;
    let project_id = project["id"].as_str().unwrap();
    let branches_path = format!("/api/v1/projects/{project_id}/branches");

    let resp = router.clone().oneshot(get(&branches_path)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let list = json_body(resp).await["data"].clone();
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["name"], "main");
    assert_eq!(list[0]["is_current"], true);
    let main_id = list[0]["id"].as_str().unwrap().to_string();

    let main_doc = json!({
        "fps": 30,
        "width": 1920,
        "height": 1080,
        "tracks": [{
            "id": "v1",
            "kind": "video",
            "clips": [{
                "id": "c1",
                "asset_id": null,
                "start_ms": 0,
                "duration_ms": 1000,
                "label": "main"
            }]
        }]
    });
    let timeline_path = format!("/api/v1/projects/{project_id}/timeline");
    let resp = router
        .clone()
        .oneshot(put_json(
            &timeline_path,
            json!({"doc": main_doc, "expected_revision": 0}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    // 默认复制父/当前分支时间轴，且不自动切 current。
    let resp = router
        .clone()
        .oneshot(post_json(
            &branches_path,
            json!({"name": "alt", "color": "#abcdef"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let alt = json_body(resp).await["data"].clone();
    assert_eq!(alt["name"], "alt");
    assert_eq!(alt["is_current"], false);
    assert_eq!(alt["parent_branch_id"], main_id);
    assert_eq!(alt["color"], "#abcdef");
    let alt_id = alt["id"].as_str().unwrap().to_string();

    let resp = router.clone().oneshot(get(&branches_path)).await.unwrap();
    let list = json_body(resp).await["data"].clone();
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert_eq!(
        list.as_array()
            .unwrap()
            .iter()
            .filter(|item| item["is_current"] == true)
            .count(),
        1
    );

    // 分支时间轴独立 revision；复制后从 1 开始。
    let resp = router
        .clone()
        .oneshot(get(&format!("{timeline_path}?branch_id={alt_id}")))
        .await
        .unwrap();
    let copied = json_body(resp).await["data"].clone();
    assert_eq!(copied["branch_id"], alt_id);
    assert_eq!(copied["revision"], 1);
    assert_eq!(copied["doc"]["tracks"][0]["clips"][0]["label"], "main");

    let mut alt_doc = main_doc.clone();
    alt_doc["tracks"][0]["clips"][0]["label"] = json!("alt");
    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("{timeline_path}?branch_id={alt_id}"),
            json!({"doc": alt_doc, "expected_revision": 1}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(json_body(resp).await["data"]["revision"], 2);

    let resp = router
        .clone()
        .oneshot(get(&format!("{timeline_path}?branch_id={main_id}")))
        .await
        .unwrap();
    let main_now = json_body(resp).await["data"].clone();
    assert_eq!(main_now["revision"], 1);
    assert_eq!(main_now["doc"]["tracks"][0]["clips"][0]["label"], "main");

    // 切 current 后，不传 branch_id 的旧接口读 alt。
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/projects/{project_id}/current-branch"),
            json!({"branch_id": alt_id}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(json_body(resp).await["data"]["is_current"], true);
    let resp = router.clone().oneshot(get(&timeline_path)).await.unwrap();
    let current = json_body(resp).await["data"].clone();
    assert_eq!(current["branch_id"], alt_id);
    assert_eq!(current["revision"], 2);
    assert_eq!(current["doc"]["tracks"][0]["clips"][0]["label"], "alt");

    // 同名 409；别的工程的分支 404。
    let resp = router
        .clone()
        .oneshot(post_json(&branches_path, json!({"name": "main"})))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);
    let missing = "0190f000-0000-7000-8000-000000000000";
    let resp = router
        .clone()
        .oneshot(get(&format!("{timeline_path}?branch_id={missing}")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn export_check_and_create_accept_branch_query() {
    let (router, _) = app();
    let project = create_project(&router, "branch-export").await;
    let project_id = project["id"].as_str().unwrap();
    let branches_path = format!("/api/v1/projects/{project_id}/branches");
    let list =
        json_body(router.clone().oneshot(get(&branches_path)).await.unwrap()).await["data"].clone();
    let main_id = list[0]["id"].as_str().unwrap().to_string();
    let timeline_path = format!("/api/v1/projects/{project_id}/timeline");
    // 主分支保存一个空时间轴：导出检查会报 no_video_clips 而不是 no_timeline。
    let resp = router
        .clone()
        .oneshot(put_json(
            &timeline_path,
            json!({
                "doc": {"fps": 30, "width": 1920, "height": 1080, "tracks": []},
                "expected_revision": 0
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let alt = json_body(
        router
            .clone()
            .oneshot(post_json(
                &branches_path,
                json!({"name": "empty", "copy_timeline": false}),
            ))
            .await
            .unwrap(),
    )
    .await["data"]
        .clone();
    let alt_id = alt["id"].as_str().unwrap().to_string();

    let check = |branch: &str| {
        let router = router.clone();
        let path = format!(
            "/api/v1/projects/{project_id}/export-check{}",
            if branch.is_empty() {
                String::new()
            } else {
                format!("?branch_id={branch}")
            }
        );
        async move { json_body(router.oneshot(get(&path)).await.unwrap()).await["data"].clone() }
    };
    let main_check = check(&main_id).await;
    let codes: Vec<_> = main_check["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["code"].as_str().unwrap().to_string())
        .collect();
    assert!(
        codes.contains(&"no_video_clips".to_string()),
        "{main_check}"
    );
    assert!(!codes.contains(&"no_timeline".to_string()), "{main_check}");

    let alt_check = check(&alt_id).await;
    let codes: Vec<_> = alt_check["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["code"].as_str().unwrap().to_string())
        .collect();
    assert!(codes.contains(&"no_timeline".to_string()), "{alt_check}");

    // 导出记录带分支。
    if std::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok()
    {
        let resp = router
            .clone()
            .oneshot(post_bytes(
                &format!("/api/v1/projects/{project_id}/assets?filename=shot.png"),
                PNG_1X1,
            ))
            .await
            .unwrap();
        let asset_id = json_body(resp).await["data"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let doc = json!({
            "fps": 10,
            "width": 64,
            "height": 36,
            "tracks": [{
                "id": "v1",
                "kind": "video",
                "clips": [{
                    "id": "c1",
                    "asset_id": asset_id,
                    "start_ms": 0,
                    "duration_ms": 300
                }]
            }]
        });
        let resp = router
            .clone()
            .oneshot(put_json(
                &format!("{timeline_path}?branch_id={main_id}"),
                json!({"doc": doc, "expected_revision": 1}),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let resp = router
            .clone()
            .oneshot(post_json(
                &format!("/api/v1/projects/{project_id}/exports?branch_id={main_id}"),
                json!({}),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::CREATED);
        let export = json_body(resp).await["data"].clone();
        assert_eq!(export["branch_id"], main_id);
    }
}

#[tokio::test]
async fn prompt_compile_returns_plan_and_validates() {
    let (router, _) = app();
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/prompts/compile",
            json!({
                "provider": "generic",
                "language": "en",
                "subject": "a cat",
                "action": "sitting",
                "camera": "close-up",
                "characters": [{"name": "Momo", "appearance": "orange fur"}],
                "dialogue": [{"speaker": "Momo", "text": "meow", "start_ms": 500}]
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    let positive = body["data"]["positive"].as_str().unwrap();
    assert!(positive.contains("【Shot】") || positive.contains("[Shot]"));
    assert!(positive.contains("a cat"));
    assert!(positive.contains("sitting"));
    assert!(positive.contains("Momo"));
    assert!(positive.contains("[0.5s] Momo: meow"));
    assert!(body["data"]["negative"]
        .as_str()
        .unwrap()
        .contains("low quality"));
    assert!(!body["data"]["sections"].as_array().unwrap().is_empty());

    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/prompts/compile",
            json!({"provider": "generic", "language": "en", "subject": " "}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let resp = router
        .oneshot(post_json(
            "/api/v1/prompts/compile",
            json!({"provider": "nope", "language": "en", "subject": "a cat"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn style_cards_are_listed_and_compiled_into_prompts() {
    let (router, _) = app();
    let resp = router.clone().oneshot(get("/api/v1/styles")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    let styles = body["data"].as_array().unwrap();
    assert!(styles.len() >= 10);
    assert!(styles.iter().any(|style| style["id"] == "flat-vector"));
    assert!(styles.iter().any(|style| style["id"] == "ink-cinema"));

    let resp = router
        .clone()
        .oneshot(get("/api/v1/styles/ink-cinema"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let card = json_body(resp).await["data"].clone();
    assert_eq!(card["name"], "国风影视");
    assert_eq!(card["family"], "chinese");
    assert_eq!(card["palette"]["accent"], "#b23a2e");
    assert!(card["image_prompt"]
        .as_str()
        .unwrap()
        .contains("国风电影感"));

    let resp = router
        .clone()
        .oneshot(get("/api/v1/styles/nope"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    // style_id 展开到 style，negative 合并进负面词。
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/prompts/compile",
            json!({
                "provider": "generic",
                "language": "zh",
                "subject": "雨夜对峙",
                "style_id": "ink-cinema"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert!(body["data"]["positive"]
        .as_str()
        .unwrap()
        .contains("国风电影感画面"));
    assert!(body["data"]["negative"]
        .as_str()
        .unwrap()
        .contains("高饱和"));

    // 自由文本 + 风格卡会拼接。
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/prompts/compile",
            json!({
                "provider": "generic",
                "language": "zh",
                "subject": "产品开箱",
                "style": "自定义风格",
                "style_id": "flat-vector"
            }),
        ))
        .await
        .unwrap();
    let body = json_body(resp).await;
    let positive = body["data"]["positive"].as_str().unwrap();
    assert!(positive.contains("自定义风格"));
    assert!(positive.contains("扁平矢量插画"));

    // 未知风格卡 → 422。
    let resp = router
        .oneshot(post_json(
            "/api/v1/prompts/compile",
            json!({
                "provider": "generic",
                "language": "zh",
                "subject": "x",
                "style_id": "nope"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn modifying_cards_auto_manages_tags_and_requests_thumbnail_redraw() {
    let (router, state) = app();
    let project = create_project(&router, "card-redraw").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let image = upload_png(&router, &project_id, "thumb.png", PNG_BIG).await;

    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/styles",
            json!({
                "scope": "project",
                "project_id": project_id,
                "card": {
                    "name": "自动标签风格",
                    "image_prompt": "冷蓝霓虹的写实电影画面",
                    "image_model_order": [
                        "ark:doubao-seedream-5-0-pro-260628",
                        "ark:doubao-seedream-5-0-flash-260915"
                    ],
                    "video_model_order": [
                        "minimax:MiniMax-H3",
                        "ark:doubao-seedance-2-0-fast-260128"
                    ],
                    "thumbnail_asset_id": image,
                    "tags": ["用户手填标签"]
                }
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let style = json_body(resp).await["data"].clone();
    let style_id = style["id"].as_str().unwrap().to_string();
    let style_tags = style["tags"].as_array().unwrap();
    assert!(style_tags.iter().any(|tag| tag == "style.render:photo"));
    assert!(!style_tags.iter().any(|tag| tag == "用户手填标签"));
    assert_eq!(
        style["image_model_order"][0],
        "ark:doubao-seedream-5-0-pro-260628"
    );
    assert_eq!(style["video_model_order"][0], "minimax:MiniMax-H3");

    let jobs_before = state
        .jobs
        .list(Some(project_id.parse().unwrap()), 100, None)
        .unwrap()
        .items
        .len();
    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/styles/{style_id}"),
            json!({
                "name": "自动标签风格",
                "image_prompt": "暖色纸面插画风格",
                "image_model_order": [
                    "ark:doubao-seedream-5-5-261028",
                    "ark:doubao-seedream-5-0-pro-260628"
                ],
                "video_model_order": [
                    "ark:doubao-seedance-2-0-260128",
                    "minimax:MiniMax-Hailuo-2.3-Fast"
                ],
                "thumbnail_asset_id": image,
                "tags": ["仍应忽略"]
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let updated = json_body(resp).await["data"].clone();
    assert!(updated["tags"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tag| tag == "style.render:illustration"));
    assert!(!updated["tags"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tag| tag == "仍应忽略"));
    assert_eq!(
        updated["image_model_order"][0],
        "ark:doubao-seedream-5-5-261028"
    );
    assert_eq!(
        updated["video_model_order"][0],
        "ark:doubao-seedance-2-0-260128"
    );
    let style_jobs = state
        .jobs
        .list(Some(project_id.parse().unwrap()), 100, None)
        .unwrap()
        .items;
    assert_eq!(style_jobs.len(), jobs_before + 1);
    assert!(style_jobs.iter().any(|job| {
        job.kind == sdw_domain::job::JobKind::Image
            && job.input["source"] == "card-redraw"
            && job.input["redraw_card"]["kind"] == "style"
            && job.input["redraw_card"]["id"] == style_id.as_str()
    }));

    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/characters",
            json!({
                "scope": "project",
                "project_id": project_id,
                "card": {
                    "name": "重绘角色",
                    "appearance": "黑色风衣",
                    "thumbnail_asset_id": image
                }
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let character = json_body(resp).await["data"].clone();
    let character_id = character["id"].as_str().unwrap().to_string();
    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/characters/{character_id}"),
            json!({
                "name": "重绘角色",
                "appearance": "银发白衬衫",
                "thumbnail_asset_id": image
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let character_jobs = state
        .jobs
        .list(Some(project_id.parse().unwrap()), 100, None)
        .unwrap()
        .items;
    assert!(character_jobs.iter().any(|job| {
        job.kind == sdw_domain::job::JobKind::Image
            && job.input["source"] == "card-redraw"
            && job.input["redraw_card"]["kind"] == "character"
            && job.input["redraw_card"]["id"] == character_id.as_str()
    }));
}

#[tokio::test]
async fn character_cards_crud_and_validation() {
    let (router, _) = app();
    let project = create_project(&router, "characters").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let url = format!("/api/v1/projects/{project_id}/characters");

    let resp = router
        .clone()
        .oneshot(post_json(
            &url,
            json!({
                "name": "  林昭 ",
                "appearance": "28 岁女性，黑色风衣",
                "wardrobe": "湿发贴脸",
                "consistency": "左眉有疤"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let card = json_body(resp).await["data"].clone();
    assert_eq!(card["name"], "林昭");
    assert_eq!(card["project_id"], project_id.as_str());
    let card_id = card["id"].as_str().unwrap().to_string();

    // 同工程重名 → 409。
    let resp = router
        .clone()
        .oneshot(post_json(
            &url,
            json!({"name": "林昭", "appearance": "另一个人"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);

    // 空名字 → 422。
    let resp = router
        .clone()
        .oneshot(post_json(&url, json!({"name": "  "})))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let resp = router.clone().oneshot(get(&url)).await.unwrap();
    assert_eq!(json_body(resp).await["data"].as_array().unwrap().len(), 1);

    // 参考素材必须是本工程图片。
    let image = upload_png(&router, &project_id, "ref.png", PNG_BIG).await;
    let audio = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename=voice.wav"),
            &wav_silence(100),
        ))
        .await
        .unwrap();
    let audio_id = json_body(audio).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    for (refs, expected) in [
        (vec![image.clone()], StatusCode::OK),
        (vec![audio_id.clone()], StatusCode::UNPROCESSABLE_ENTITY),
        (
            vec!["0190f000-0000-7000-8000-000000000000".into()],
            StatusCode::NOT_FOUND,
        ),
    ] {
        let resp = router
            .clone()
            .oneshot(put_json(
                &format!("/api/v1/characters/{card_id}"),
                json!({"name": "林昭", "appearance": "28 岁女性", "ref_asset_ids": refs}),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), expected, "refs={refs:?}");
    }

    // 跨工程参考素材 → 422。
    let other = create_project(&router, "characters-other").await;
    let other_id = other["id"].as_str().unwrap().to_string();
    let other_asset = upload_png(&router, &other_id, "ref.png", PNG_1X1).await;
    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/characters/{card_id}"),
            json!({"name": "林昭", "ref_asset_ids": [other_asset]}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // 改名 + 更新成功。
    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/characters/{card_id}"),
            json!({"name": "林昭（老年）", "appearance": "60 岁", "ref_asset_ids": [image]}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(json_body(resp).await["data"]["name"], "林昭（老年）");

    let resp = router
        .clone()
        .oneshot(delete(&format!("/api/v1/characters/{card_id}")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    assert!(
        json_body(router.clone().oneshot(get(&url)).await.unwrap()).await["data"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let resp = router
        .oneshot(delete(&format!("/api/v1/characters/{card_id}")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn prompt_compile_expands_character_cards() {
    let (router, _) = app();
    let project = create_project(&router, "characters-prompt").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/projects/{project_id}/characters"),
            json!({
                "name": "林昭",
                "appearance": "28 岁女性，黑色风衣",
                "wardrobe": "湿发贴脸",
                "consistency": "左眉有疤"
            }),
        ))
        .await
        .unwrap();
    let card_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/prompts/compile",
            json!({
                "provider": "generic",
                "language": "zh",
                "subject": "雨夜对峙",
                "project_id": project_id,
                "character_ids": [card_id]
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    let positive = body["data"]["positive"].as_str().unwrap();
    assert!(positive.contains("林昭"));
    assert!(positive.contains("黑色风衣"));
    assert!(positive.contains("湿发贴脸"));
    assert!(positive.contains("左眉有疤"));
    assert!(body["data"]["sections"]
        .as_array()
        .unwrap()
        .iter()
        .any(|section| section["key"] == "characters"));

    // 没给 project_id → 422。
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/prompts/compile",
            json!({
                "provider": "generic",
                "language": "zh",
                "subject": "雨夜对峙",
                "character_ids": [card_id]
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // 别的工程的卡 → 422。
    let other = create_project(&router, "characters-prompt-other").await;
    let other_id = other["id"].as_str().unwrap().to_string();
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/prompts/compile",
            json!({
                "provider": "generic",
                "language": "zh",
                "subject": "雨夜对峙",
                "project_id": other_id,
                "character_ids": [card_id]
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn config_resolve_merges_global_and_project() {
    let (router, _) = app();
    let project = create_project(&router, "p").await;
    let pid = project["id"].as_str().unwrap();

    let resp = router
        .clone()
        .oneshot(put_json(
            "/api/v1/config/models/text",
            json!({"value": {"enabled": true, "model": "global-model"}}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/config/models/text?scope=project&project_id={pid}"),
            json!({"value": {"model": "project-model"}}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = router
        .clone()
        .oneshot(get("/api/v1/config/models/text/resolve"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let global = json_body(resp).await;
    assert_eq!(global["data"]["sources"], json!(["global"]));
    assert_eq!(global["data"]["value"]["enabled"], true);
    assert_eq!(global["data"]["value"]["model"], "global-model");

    let resp = router
        .clone()
        .oneshot(get(&format!(
            "/api/v1/config/models/text/resolve?project_id={pid}"
        )))
        .await
        .unwrap();
    let resolved = json_body(resp).await;
    assert_eq!(resolved["data"]["sources"], json!(["global", "project"]));
    assert_eq!(resolved["data"]["value"]["enabled"], true);
    assert_eq!(resolved["data"]["value"]["model"], "project-model");

    let resp = router
        .oneshot(get("/api/v1/config/models/missing/resolve"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn model_worker_runs_text_job_through_config_and_mock_gateway() {
    let (state, _addr) = text_mock_state().await;

    let project = state
        .projects
        .create(sdw_app::project::NewProject {
            name: "model".into(),
            root_path: "/tmp/model".into(),
        })
        .unwrap();
    let job = state
        .jobs
        .create(sdw_app::job::NewJob {
            project_id: project.id,
            kind: sdw_domain::job::JobKind::Text,
            input: json!({"prompt": "hello model"}),
        })
        .unwrap();

    let outcome = state.worker.run_once().await.unwrap();
    let WorkerOutcome::Succeeded(completed) = outcome else {
        panic!("expected success, got {outcome:?}");
    };
    assert_eq!(completed.id, job.id);
    assert_eq!(completed.state, sdw_domain::job::JobState::Succeeded);
    assert_eq!(completed.output.unwrap()["text"], "from-mock");

    let loaded = state.jobs.get(job.id).unwrap();
    assert_eq!(loaded.state, sdw_domain::job::JobState::Succeeded);
}

#[tokio::test]
async fn agent_chat_runs_tool_calls_and_persists_conversation() {
    let state = agent_mock_state().await;
    let router = sdwd::http::router(state.clone());
    let project = create_project(&router, "agent-chat-project").await;
    let project_id = project["id"].as_str().unwrap().to_string();

    // 工具清单是只读的，前端可直接展示。
    let resp = router
        .clone()
        .oneshot(get("/api/v1/agent/tools"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let tools = json_body(resp).await;
    let names: Vec<_> = tools["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect();
    assert!(!names.contains(&"project_create".to_string()));
    assert!(names.contains(&"workspace".to_string()));
    assert!(names.contains(&"job".to_string()));
    assert!(!names.contains(&"db_query".to_string()));
    assert!(!names.contains(&"workspace_list".to_string()));
    assert!(!names.contains(&"workspace_read".to_string()));
    assert!(!names.contains(&"workspace_write".to_string()));
    assert!(names.contains(&"ask_user".to_string()));
    let workspace_tool = tools["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "workspace")
        .unwrap();
    assert!(workspace_tool["parameters"]["properties"]
        .get("sql")
        .is_none());
    assert!(workspace_tool["parameters"]["properties"]
        .get("action")
        .is_some());
    for tool in tools["data"].as_array().unwrap() {
        let exposes_project_id = tool["parameters"]["properties"]
            .as_object()
            .is_some_and(|properties| properties.contains_key("project_id"));
        assert!(
            !exposes_project_id,
            "Agent 工具 {} 不应暴露 project_id",
            tool["name"]
        );
    }

    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/agent/sessions",
            json!({"project_id": project_id}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let session = json_body(resp).await["data"].clone();
    let session_id = session["id"].as_str().unwrap();

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/agent/sessions/{session_id}/messages"),
            json!({"content": "帮我看看有哪些分支"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    let messages = body["data"]["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 4);
    assert_eq!(messages[0]["role"], "user");
    assert_eq!(messages[1]["role"], "assistant");
    assert_eq!(messages[1]["tool_calls"][0]["name"], "workspace");
    assert_eq!(messages[2]["role"], "tool");
    assert!(messages[2]["content"].as_str().unwrap().contains("main"));
    assert_eq!(messages[3]["role"], "assistant");
    assert_eq!(body["data"]["session"]["title"], "帮我看看有哪些分支");

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/agent/sessions/{session_id}/execute"),
            json!({"language": "sql", "code": "SELECT 1 AS n"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let executed = json_body(resp).await;
    assert_eq!(executed["data"]["language"], "sql");
    assert_eq!(executed["data"]["result"]["database_merged"], true);
    let stdout = executed["data"]["result"]["stdout"].as_str().unwrap();
    let sql_result: Value = serde_json::from_str(stdout).unwrap();
    assert_eq!(sql_result["rows"][0][0], 1);

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/agent/sessions/{session_id}/execute"),
            json!({"language": "shell", "code": "rm -rf /"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // Agent 没有任何创建工程的入口。
    let resp = router
        .clone()
        .oneshot(get("/api/v1/projects"))
        .await
        .unwrap();
    let projects = json_body(resp).await;
    assert_eq!(projects["data"].as_array().unwrap().len(), 1);
    assert_eq!(projects["data"][0]["name"], "agent-chat-project");

    // 会话详情能重新加载完整对话。
    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/agent/sessions/{session_id}")))
        .await
        .unwrap();
    let detail = json_body(resp).await;
    assert_eq!(detail["data"]["messages"].as_array().unwrap().len(), 4);

    let resp = router
        .clone()
        .oneshot(get(&format!(
            "/api/v1/agent/sessions?project_id={project_id}&limit=10"
        )))
        .await
        .unwrap();
    let sessions = json_body(resp).await;
    assert_eq!(sessions["data"].as_array().unwrap().len(), 1);
    assert_eq!(sessions["data"][0]["project_id"], project_id);

    // 另一个工程的会话列表不会混入当前工程会话。
    let other = create_project(&router, "agent-chat-other").await;
    let other_id = other["id"].as_str().unwrap();
    let resp = router
        .oneshot(get("/api/v1/agent/sessions?limit=10"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let resp = sdwd::http::router(state)
        .oneshot(get(&format!(
            "/api/v1/agent/sessions?project_id={other_id}&limit=10"
        )))
        .await
        .unwrap();
    let other_sessions = json_body(resp).await;
    assert!(other_sessions["data"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn agent_uses_fixed_assistant_identity_and_has_no_switch_api() {
    let (router, _) = app();
    let project = create_project(&router, "agent-identity").await;
    let project_id = project["id"].as_str().unwrap();

    let resp = router
        .clone()
        .oneshot(get("/api/v1/agent/identities"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/agent/sessions",
            json!({"project_id": project_id, "identity": "screenwriter"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let session = json_body(resp).await["data"].clone();
    assert_eq!(session["identity"], "assistant");
    let session_id = session["id"].as_str().unwrap();

    let resp = router
        .clone()
        .oneshot(patch_json(
            &format!("/api/v1/agent/sessions/{session_id}"),
            json!({"identity": "director", "title": "固定身份会话"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let updated = json_body(resp).await;
    assert_eq!(updated["data"]["identity"], "assistant");
    assert_eq!(updated["data"]["title"], "固定身份会话");
}

#[tokio::test]
async fn agent_chat_without_model_is_503_and_missing_session_is_404() {
    let (router, state) = app();
    // 测试机可能配置了真实云端 Key；本用例明确验证“模型被禁用”的 503 路径。
    state
        .config
        .set(
            "models",
            "text",
            ConfigScope::Global,
            None,
            json!({"enabled": false}),
        )
        .unwrap();
    let project = create_project(&router, "agent-no-model").await;
    let project_id = project["id"].as_str().unwrap();
    let parsed_project_id = project_id.parse().unwrap();
    state
        .config
        .set(
            "models",
            "video",
            ConfigScope::Project,
            Some(parsed_project_id),
            json!({
                "provider": "ark",
                "base_url": "https://ark.cn-beijing.volces.com/api/v3",
                "model": "unavailable-video-model",
                "api_key_env": "SDW_TEST_DEFINITELY_MISSING_KEY",
                "enabled": true
            }),
        )
        .unwrap();
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/agent/sessions",
            json!({"project_id": project_id}),
        ))
        .await
        .unwrap();
    let session = json_body(resp).await["data"].clone();
    let session_id = session["id"].as_str().unwrap();

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/agent/sessions/{session_id}/messages"),
            json!({"content": "hi"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = json_body(resp).await;
    assert_eq!(body["error"]["code"], "unavailable");

    let missing = sdw_domain::ids::AgentSessionId::new();
    let resp = router
        .oneshot(get(&format!("/api/v1/agent/sessions/{missing}")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn agent_session_delete_cascades_messages_and_model_config_is_sql_operable() {
    let (router, state) = app();
    let project = create_project(&router, "agent-session-delete").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let created = router
        .clone()
        .oneshot(post_json(
            "/api/v1/agent/sessions",
            json!({"project_id": project_id}),
        ))
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);
    let session_id = json_body(created).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let parsed_session = session_id.parse().unwrap();
    AgentRepo::append_message(
        state.db.as_ref(),
        &sdw_domain::agent::AgentMessage::user(parsed_session, "待删除消息").unwrap(),
    )
    .unwrap();

    let deleted = router
        .clone()
        .oneshot(delete(&format!("/api/v1/agent/sessions/{session_id}")))
        .await
        .unwrap();
    assert_eq!(deleted.status(), StatusCode::NO_CONTENT);
    let count = state
        .db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT count(*) FROM agent_message WHERE session_id = ?1",
                [session_id.clone()],
                |row| row.get::<_, i64>(0),
            )?)
        })
        .unwrap();
    assert_eq!(count, 0, "删除会话必须级联删除消息");
    let missing = router
        .oneshot(get(&format!("/api/v1/agent/sessions/{session_id}")))
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    let (_router, state) = app();
    let project = state
        .projects
        .create(sdw_app::project::NewProject {
            name: "agent-model-config".into(),
            root_path: "/tmp/agent-model-config".into(),
        })
        .unwrap()
        .id;
    let tools = ToolRegistry::new(
        state.projects.clone(),
        state.jobs.clone(),
        state.prompts.clone(),
        state.config.clone(),
        state.db.clone(),
        &state.home,
    );
    assert!(tools
        .execute(
            &project,
            "workspace",
            &json!({
                "action": "model_config_set",
                "role": "text",
                "api_key": "must-not-pass"
            })
        )
        .is_err());
    let updated = tools
        .execute(
            &project,
            "workspace",
            &json!({
                "action": "model_config_set",
                "role": "text",
                "provider": "openai_compatible",
                "base_url": "http://127.0.0.1:9001/v1",
                "model": "doubao-agent",
                "enabled": true,
                "timeout_secs": 90
            }),
        )
        .unwrap();
    assert_eq!(updated["role"], "text");
    assert_eq!(updated["stored"], true);
    assert_eq!(updated["synced_table"], "model_config");
    let rows = tools
        .execute(
            &project,
            "workspace",
            &json!({
                "action": "query",
                "table": "model_config",
                "columns": ["role", "provider", "model", "enabled", "timeout_secs"],
                "filters": {"role": "text"}
            }),
        )
        .unwrap();
    assert_eq!(rows["row_count"], 1);
    assert_eq!(rows["rows"][0][2], "doubao-agent");
    assert_eq!(rows["rows"][0][3], 1);
}

#[tokio::test]
async fn agent_views_hide_models_runtime_marked_unavailable() {
    let (_router, state) = app();
    let project = state
        .projects
        .create(sdw_app::project::NewProject {
            name: "agent-runtime-model-availability".into(),
            root_path: "/tmp/agent-runtime-model-availability".into(),
        })
        .unwrap();
    let base_url = "http://127.0.0.1:9001/v1";
    state
        .config
        .set(
            "models",
            "text",
            ConfigScope::Project,
            Some(project.id),
            json!({
                "provider": "openai_compatible",
                "base_url": base_url,
                "model": "runtime-blocked",
                "enabled": true
            }),
        )
        .unwrap();
    assert!(state.model_availability.record_failure(
        "openai_compatible",
        Some(base_url),
        "runtime-blocked",
        "ModelNotOpen",
    ));
    let tools = ToolRegistry::new(
        state.projects.clone(),
        state.jobs.clone(),
        state.prompts.clone(),
        state.config.clone(),
        state.db.clone(),
        &state.home,
    )
    .with_model_availability(state.model_availability.clone());

    let resolved = tools
        .execute(
            &project.id,
            "workspace",
            &json!({
                "action": "config_resolve",
                "kind": "models",
                "name": "text"
            }),
        )
        .unwrap();
    assert_eq!(resolved["available"], false);
    assert!(resolved["value"].is_null());

    let rows = tools
        .execute(
            &project.id,
            "workspace",
            &json!({
                "action": "query",
                "table": "model_config",
                "filters": {"role": "text"}
            }),
        )
        .unwrap();
    assert_eq!(rows["row_count"], 0);
}

#[tokio::test]
async fn agent_workspace_uses_copy_validation_and_revisable_jobs() {
    let (_router, state) = app();
    let project = state
        .projects
        .create(sdw_app::project::NewProject {
            name: "agent-workspace-copy".into(),
            root_path: "/tmp/agent-workspace-copy".into(),
        })
        .unwrap();
    let project_id = project.id;
    state
        .assets
        .import(project_id, "readonly.png", PNG_1X1)
        .unwrap();
    state
        .config
        .set(
            "models",
            "text",
            ConfigScope::Project,
            Some(project_id),
            json!({
                "provider": "openai_compatible",
                "base_url": "http://127.0.0.1:9001/v1",
                "model": "old-model",
                "api_key": "must-stay-local"
            }),
        )
        .unwrap();
    let tools = ToolRegistry::new(
        state.projects.clone(),
        state.jobs.clone(),
        state.prompts.clone(),
        state.config.clone(),
        state.db.clone(),
        &state.home,
    );

    let denied = tools
        .execute(
            &project_id,
            "workspace",
            &json!({
                "action": "query",
                "table": "branch",
                "project_id": project_id.to_string()
            }),
        )
        .unwrap_err()
        .to_string();
    assert!(denied.contains("作用域"));

    let resolved = tools
        .execute(
            &project_id,
            "workspace",
            &json!({
                "action": "config_resolve",
                "kind": "models",
                "name": "text"
            }),
        )
        .unwrap();
    assert_eq!(resolved["value"]["model"], "old-model");
    assert!(resolved["value"].get("api_key").is_none());

    let python = r#"
import json, os, sqlite3
connection = sqlite3.connect(os.environ["SDW_DATABASE"])
tables = [row[0] for row in connection.execute(
    "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name"
)]
assert all(not name.startswith("project_") for name in tables), tables
for table in tables:
    columns = [row[1] for row in connection.execute(f'PRAGMA table_info("{table}")')]
    assert "project_id" not in columns and "scope" not in columns, (table, columns)
model_roles = [row[0] for row in connection.execute(
    "SELECT role FROM model_config ORDER BY role"
)]
assert model_roles == ["text"], model_roles
connection.execute(
    "INSERT INTO episode (id, number, title, summary, status, created_at, updated_at) "
    "VALUES ('agent-episode-9', 9, '第九集', '', 'planned', 1, 1)"
)
connection.commit()
print(json.dumps({"tables": tables}, ensure_ascii=False))
"#;
    let merged = tools
        .execute(
            &project_id,
            "python_run",
            &json!({"code": python, "timeout_ms": 5_000}),
        )
        .unwrap();
    assert_eq!(merged["database_merged"], true);
    assert_eq!(
        merged["database_changes"]["tables"][0], "episode",
        "{merged}"
    );
    let episode_count = state
        .db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM episode WHERE project_id = ?1 AND id = 'agent-episode-9'",
                [project_id.to_string()],
                |row| row.get::<_, i64>(0),
            )?)
        })
        .unwrap();
    assert_eq!(episode_count, 1);

    let rejected = tools
        .execute(
            &project_id,
            "python_run",
            &json!({
                "code": r#"
import os, sqlite3
connection = sqlite3.connect(os.environ["SDW_DATABASE"])
connection.execute("UPDATE asset SET rel_path = 'changed.png'")
connection.execute(
    "INSERT INTO episode (id, number, title, summary, status, created_at, updated_at) "
    "VALUES ('agent-episode-10', 10, '不应写入', '', 'planned', 1, 1)"
)
connection.commit()
"#,
                "timeout_ms": 5_000
            }),
        )
        .unwrap_err()
        .to_string();
    assert!(rejected.contains("只读表"), "{rejected}");
    assert!(rejected.contains("未合并"), "{rejected}");
    let count = state
        .db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM episode WHERE project_id = ?1 AND id = 'agent-episode-10'",
                [project_id.to_string()],
                |row| row.get::<_, i64>(0),
            )?)
        })
        .unwrap();
    assert_eq!(count, 0, "任一表校验失败必须整批回滚");

    let rejected_model = tools
        .execute(
            &project_id,
            "python_run",
            &json!({
                "code": r#"
import os, sqlite3
connection = sqlite3.connect(os.environ["SDW_DATABASE"])
connection.execute(
    "INSERT INTO model_config "
    "(role, provider, base_url, model, key_env, enabled, timeout_secs, options_json, updated_at) "
    "VALUES ('video', 'ark', 'https://ark.cn-beijing.volces.com/api/v3', "
    "'unavailable-video-model', 'SDW_TEST_DEFINITELY_MISSING_KEY', 1, 60, '{}', 1)"
)
connection.commit()
"#,
                "timeout_ms": 5_000
            }),
        )
        .unwrap_err()
        .to_string();
    assert!(rejected_model.contains("不可用模型"), "{rejected_model}");
    assert!(rejected_model.contains("未合并"), "{rejected_model}");
    let unavailable_video_count = state
        .db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM model_config \
                 WHERE role = 'video' AND project_id = ?1",
                [project_id.to_string()],
                |row| row.get::<_, i64>(0),
            )?)
        })
        .unwrap();
    assert_eq!(unavailable_video_count, 0);

    let shell = tools
        .execute(
            &project_id,
            "workspace",
            &json!({
                "action": "shell",
                "command": "printf ok > outputs/shell-ok.txt",
                "timeout_ms": 5_000
            }),
        )
        .unwrap();
    assert_eq!(shell["database_merged"], true);
    let workspace = sdw_app::workspace::ProjectWorkspace::open(&state.home, &project_id).unwrap();
    assert_eq!(
        std::fs::read_to_string(workspace.root().join("outputs/shell-ok.txt")).unwrap(),
        "ok"
    );

    let updated = tools
        .execute(
            &project_id,
            "workspace",
            &json!({
                "action": "model_config_set",
                "role": "text",
                "model": "copy-model"
            }),
        )
        .unwrap();
    assert_eq!(updated["database_merged"], true);
    assert_eq!(updated["value"]["model"], "copy-model");
    assert!(updated["value"].get("api_key").is_none());
    let stored = state
        .config
        .get("models", "text", ConfigScope::Project, Some(project_id))
        .unwrap()
        .value;
    assert_eq!(stored["model"], "copy-model");
    assert_eq!(stored["api_key"], "must-stay-local");

    let created = tools
        .execute(
            &project_id,
            "job",
            &json!({"action": "create", "kind": "text", "prompt": "原始提示词"}),
        )
        .unwrap();
    let old_id: sdw_domain::ids::JobId = created["job"]["id"].as_str().unwrap().parse().unwrap();
    state.jobs.claim(old_id).unwrap();
    let revised = tools
        .execute(
            &project_id,
            "job",
            &json!({
                "action": "update",
                "job_id": old_id.to_string(),
                "prompt": "修改后的提示词"
            }),
        )
        .unwrap();
    assert_eq!(revised["queued"], true);
    assert_eq!(revised["previous_state"], "running");
    assert_eq!(revised["job"]["state"], "queued");
    assert_eq!(revised["job"]["input"]["prompt"], "修改后的提示词");
    assert_eq!(
        state.jobs.get(old_id).unwrap().state,
        sdw_domain::job::JobState::Cancelled
    );

    // Agent 创建媒体作业可用统一参数并可选指定模型/渠道；不指定时自动路由。
    let video = tools
        .execute(
            &project_id,
            "job",
            &json!({
                "action": "create",
                "kind": "video",
                "prompt": "海边日落，镜头缓慢推进",
                "width": 1280,
                "height": 720,
                "duration_s": 5,
                "fps": 24,
                "count": 2,
                "seed": 42,
                "negative": "模糊",
                "aspect_ratio": "16:9",
                "generate_audio": false,
                "watermark": true,
                "prompt_extend": false,
                "first_frame_asset_id": "01900000-0000-7000-8000-000000000201",
                "provider": "minimax",
                "model": "MiniMax-H3"
            }),
        )
        .unwrap();
    let input = &video["job"]["input"];
    assert_eq!(input["width"], 1280);
    assert_eq!(input["height"], 720);
    assert_eq!(input["duration_s"], 5.0);
    assert_eq!(input["fps"], 24);
    assert_eq!(input["count"], 2);
    assert_eq!(input["seed"], 42);
    assert_eq!(input["negative"], "模糊");
    assert_eq!(input["aspect_ratio"], "16:9");
    assert_eq!(input["generate_audio"], false);
    assert_eq!(input["watermark"], true);
    assert_eq!(input["prompt_extend"], false);
    assert_eq!(
        input["first_frame_asset_id"],
        "01900000-0000-7000-8000-000000000201"
    );
    assert_eq!(input["provider"], "minimax");
    assert_eq!(input["model"], "MiniMax-H3");

    let auto_video = tools
        .execute(
            &project_id,
            "job",
            &json!({
                "action": "create",
                "kind": "video",
                "prompt": "雨夜街景，镜头拉远",
                "width": 1280,
                "height": 720,
                "duration_s": 5
            }),
        )
        .unwrap();
    let auto_input = &auto_video["job"]["input"];
    assert!(auto_input.get("provider").is_none());
    assert!(auto_input.get("model").is_none());
}

#[tokio::test]
async fn tool_approval_endpoints_are_empty_and_reject_unknown() {
    let (router, _) = app();
    let resp = router
        .clone()
        .oneshot(get("/api/v1/agent/tool-approvals/pending"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(json_body(resp).await["data"].as_array().unwrap().len(), 0);

    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/agent/tool-approvals/missing/decision",
            json!({"decision": "approve"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(json_body(resp).await["data"]["accepted"], false);

    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/agent/tool-approvals/missing/decision",
            json!({"decision": "confirm"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn agent_generation_without_style_waits_for_ask_user_selection() {
    let app = Router::new().route(
        "/v1/chat/completions",
        post(|Json(body): Json<Value>| async move {
            let saw_tool = body["messages"]
                .as_array()
                .map(|messages| messages.iter().any(|m| m["role"] == "tool"))
                .unwrap_or(false);
            if saw_tool {
                Json(json!({"choices": [{"message": {"content": "生成作业已创建"}}]}))
            } else {
                Json(json!({"choices": [{"message": {
                    "content": null,
                    "tool_calls": [{
                        "id": "call-create-image",
                        "type": "function",
                        "function": {
                            "name": "job",
                            "arguments": json!({
                                "action": "create",
                                "kind": "image",
                                "prompt": "雨夜霓虹街景",
                                "ai_refine": false
                            }).to_string()
                        }
                    }]
                }}]}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let state = sdwd::bootstrap::test_state();
    state
        .config
        .set(
            "models",
            "text",
            ConfigScope::Global,
            None,
            json!({
                "enabled": true,
                "provider": "openai_compatible",
                "base_url": format!("http://{addr}/v1"),
                "model": "mock-style-agent",
                "timeout_secs": 5
            }),
        )
        .unwrap();
    let router = sdwd::http::router(state.clone());
    let project = create_project(&router, "agent-style-ask").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let created = router
        .clone()
        .oneshot(post_json(
            "/api/v1/agent/sessions",
            json!({"project_id": project_id}),
        ))
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);
    let session_id = json_body(created).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let chat_state = state.clone();
    let chat_session: sdw_domain::ids::AgentSessionId = session_id.parse().unwrap();
    let chat = tokio::spawn(async move {
        chat_state
            .agent
            .chat(chat_session, "帮我生成一张雨夜街景")
            .await
    });

    let mut ask = Value::Null;
    for _ in 0..120 {
        let resp = router
            .clone()
            .oneshot(get("/api/v1/agent/user-asks/pending"))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = json_body(resp).await;
        if let Some(first) = body["data"].as_array().and_then(|items| items.first()) {
            ask = first.clone();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(ask["kind"], "visual_style");
    assert_eq!(ask["session_id"], session_id);
    assert_eq!(ask["multiple"], false);
    let options = ask["options"].as_array().unwrap();
    assert!(options.iter().any(|option| option["value"] == "ink-cinema"));
    assert!(options.iter().any(|option| {
        option["value"] == "flat-vector"
            && option["preview_url"]
                .as_str()
                .is_some_and(|url| url.ends_with("/styles/flat-vector/frame"))
    }));
    let ask_id = ask["id"].as_str().unwrap();

    let invalid = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/agent/user-asks/{ask_id}/answer"),
            json!({"selected": ["not-a-style"]}),
        ))
        .await
        .unwrap();
    assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let answered = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/agent/user-asks/{ask_id}/answer"),
            json!({"selected": ["ink-cinema"], "cancelled": false}),
        ))
        .await
        .unwrap();
    assert_eq!(answered.status(), StatusCode::OK);
    assert_eq!(json_body(answered).await["data"]["accepted"], true);

    let outcome = chat.await.unwrap().unwrap();
    assert_eq!(
        outcome.messages.last().unwrap().role,
        sdw_domain::agent::AgentRole::Assistant
    );
    let tool_message = outcome
        .messages
        .iter()
        .find(|message| message.role == sdw_domain::agent::AgentRole::Tool)
        .expect("job tool result");
    assert!(tool_message.content.contains("\"job\""));

    let project_resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/projects/{project_id}")))
        .await
        .unwrap();
    let project_body = json_body(project_resp).await;
    assert_eq!(
        project_body["data"]["creative"]["visual_style_id"],
        "ink-cinema"
    );
    assert_eq!(
        state
            .jobs
            .list(Some(project_id.parse().unwrap()), 20, None)
            .unwrap()
            .items
            .len(),
        1
    );

    // 选择会写回项目；下一次生成不再弹窗，直接创建第二条作业。
    let created = router
        .clone()
        .oneshot(post_json(
            "/api/v1/agent/sessions",
            json!({"project_id": project_id}),
        ))
        .await
        .unwrap();
    let second_session = json_body(created).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let second = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/agent/sessions/{second_session}/messages"),
            json!({"content": "再生成一张"}),
        ))
        .await
        .unwrap();
    assert_eq!(second.status(), StatusCode::OK);
    assert_eq!(
        state
            .jobs
            .list(Some(project_id.parse().unwrap()), 20, None)
            .unwrap()
            .items
            .len(),
        2
    );
    let pending = router
        .oneshot(get("/api/v1/agent/user-asks/pending"))
        .await
        .unwrap();
    assert!(json_body(pending).await["data"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn agent_cancel_stops_pending_ask_and_route_reports_accepted() {
    let app = Router::new().route(
        "/v1/chat/completions",
        post(|Json(_body): Json<Value>| async move {
            Json(json!({"choices": [{"message": {
                "content": null,
                "tool_calls": [{
                    "id": "call-create-image",
                    "type": "function",
                    "function": {
                        "name": "job",
                        "arguments": json!({
                            "action": "create",
                            "kind": "image",
                            "prompt": "雨夜霓虹街景",
                            "ai_refine": false
                        }).to_string()
                    }
                }]
            }}]}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let state = sdwd::bootstrap::test_state();
    state
        .config
        .set(
            "models",
            "text",
            ConfigScope::Global,
            None,
            json!({
                "enabled": true,
                "provider": "openai_compatible",
                "base_url": format!("http://{addr}/v1"),
                "model": "mock-cancel-agent",
                "timeout_secs": 5
            }),
        )
        .unwrap();
    let router = sdwd::http::router(state.clone());
    let project = create_project(&router, "agent-cancel-ask").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let created = router
        .clone()
        .oneshot(post_json(
            "/api/v1/agent/sessions",
            json!({"project_id": project_id}),
        ))
        .await
        .unwrap();
    let session_id = json_body(created).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let chat_state = state.clone();
    let chat_session: sdw_domain::ids::AgentSessionId = session_id.parse().unwrap();
    let chat = tokio::spawn(async move {
        chat_state
            .agent
            .chat(chat_session, "帮我生成一张雨夜街景")
            .await
    });

    let mut saw_ask = false;
    for _ in 0..120 {
        let resp = router
            .clone()
            .oneshot(get("/api/v1/agent/user-asks/pending"))
            .await
            .unwrap();
        let body = json_body(resp).await;
        if body["data"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
        {
            saw_ask = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(saw_ask, "应当先进入 ask_user 等待");

    let cancelled = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/agent/sessions/{session_id}/cancel"),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(cancelled.status(), StatusCode::OK);
    assert_eq!(json_body(cancelled).await["data"]["accepted"], true);

    let outcome = tokio::time::timeout(std::time::Duration::from_secs(2), chat)
        .await
        .expect("取消应快速结束")
        .unwrap()
        .unwrap();
    assert_eq!(outcome.messages.last().unwrap().content, "已暂停本次运行。");

    let mut cleared = false;
    for _ in 0..40 {
        let resp = router
            .clone()
            .oneshot(get("/api/v1/agent/user-asks/pending"))
            .await
            .unwrap();
        if json_body(resp).await["data"]
            .as_array()
            .is_some_and(|items| items.is_empty())
        {
            cleared = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(cleared, "暂停后挂起的 ask_user 应被清理");

    let again = router
        .oneshot(post_json(
            &format!("/api/v1/agent/sessions/{session_id}/cancel"),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(json_body(again).await["data"]["accepted"], false);
}

async fn agent_mock_state() -> Arc<AppState> {
    let app = Router::new().route(
        "/v1/chat/completions",
        post(|Json(body): Json<Value>| async move {
            let saw_tool = body["messages"]
                .as_array()
                .map(|messages| messages.iter().any(|m| m["role"] == "tool"))
                .unwrap_or(false);
            if saw_tool {
                Json(json!({"choices": [{"message": {"content": "当前工作区主分支是 main"}}]}))
            } else {
                Json(json!({"choices": [{"message": {
                    "content": null,
                    "tool_calls": [{
                        "id": "call_1",
                        "type": "function",
                        "function": {
                            "name": "workspace",
                            "arguments": "{\"action\":\"query\",\"table\":\"branch\",\"columns\":[\"name\"],\"order_by\":\"name\",\"max_rows\":1}"
                        }
                    }]
                }}]}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let state = sdwd::bootstrap::test_state();
    state
        .config
        .set(
            "models",
            "text",
            ConfigScope::Global,
            None,
            json!({
                "enabled": true,
                "provider": "openai_compatible",
                "base_url": format!("http://{addr}/v1"),
                "model": "mock-agent",
                "timeout_secs": 5
            }),
        )
        .unwrap();
    state
}

#[tokio::test]
async fn agent_cloud_call_waits_for_cost_approval() {
    let (state, router, _) = cloud_mock_state().await;
    let project = state
        .projects
        .create(sdw_app::project::NewProject {
            name: "agent-cloud-cost".into(),
            root_path: "/tmp/agent-cloud-cost".into(),
        })
        .unwrap();
    let session = state
        .agent
        .create_session(sdw_app::agent::NewAgentSession {
            project_id: Some(project.id),
            title: None,
        })
        .unwrap();

    let chat_router = router.clone();
    let session_id = session.id;
    let chat = tokio::spawn(async move {
        chat_router
            .oneshot(post_json(
                &format!("/api/v1/agent/sessions/{session_id}/messages"),
                json!({"content": "走云端"}),
            ))
            .await
    });

    let ask = wait_cost_pending(&state).await;
    assert_eq!(
        ask.estimate.confidence,
        sdw_domain::cost::CostConfidence::Fallback
    );
    assert!(ask.estimate.total > 0.0);

    let resp = router
        .clone()
        .oneshot(get("/api/v1/cost/pending"))
        .await
        .unwrap();
    let body = json_body(resp).await;
    assert_eq!(body["data"][0]["id"], ask.id);
    assert_eq!(body["data"][0]["local_available"], false);

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/cost/{}/decision", ask.id),
            json!({"decision": "approve"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(json_body(resp).await["data"]["accepted"], true);

    let resp = chat.await.unwrap().unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    let messages = body["data"]["messages"].as_array().unwrap();
    assert_eq!(messages.last().unwrap()["content"], "云端回复");

    // 已处理的确认不能再次回答。
    let resp = router
        .oneshot(post_json(
            &format!("/api/v1/cost/{}/decision", ask.id),
            json!({"decision": "approve"}),
        ))
        .await
        .unwrap();
    assert_eq!(json_body(resp).await["data"]["accepted"], false);
}

#[tokio::test]
async fn agent_cloud_call_can_be_cancelled_without_calling_model() {
    let (state, _router, _) = cloud_mock_state().await;
    let project = state
        .projects
        .create(sdw_app::project::NewProject {
            name: "agent-cloud-cancel".into(),
            root_path: "/tmp/agent-cloud-cancel".into(),
        })
        .unwrap();
    let session = state
        .agent
        .create_session(sdw_app::agent::NewAgentSession {
            project_id: Some(project.id),
            title: None,
        })
        .unwrap();
    let chat_state = state.clone();
    let session_id = session.id;
    let chat = tokio::spawn(async move { chat_state.agent.chat(session_id, "取消").await });

    let ask = wait_cost_pending(&state).await;
    assert!(
        state
            .costs
            .answer(&ask.id, sdw_domain::cost::CostDecision::Cancel)
            .await
    );
    let error = chat.await.unwrap().unwrap_err();
    assert!(matches!(error, sdw_app::AppError::Unavailable(_)));
    assert!(state.costs.pending().await.is_none());
}

#[tokio::test]
async fn cloud_image_job_waits_for_cost_approval_and_records_usage() {
    let (state, router, _) = cloud_mock_state().await;
    let project = state
        .projects
        .create(sdw_app::project::NewProject {
            name: "cloud-job".into(),
            root_path: "/tmp/cloud-job".into(),
        })
        .unwrap();
    let job = state
        .jobs
        .create(sdw_app::job::NewJob {
            project_id: project.id,
            kind: sdw_domain::job::JobKind::Image,
            // 这条用例只验证图片作业本身的花费确认；AI 细化有独立用例。
            input: json!({
                "prompt": "云上图片主体清晰，光线、材质、镜头构图与色彩层次具体可观察，画面无文字和水印。".repeat(6),
                "width": 1024,
                "height": 1024,
                "ai_refine": false
            }),
        })
        .unwrap();

    let worker = state.worker.clone();
    let running = tokio::spawn(async move { worker.run_once().await });
    let ask = wait_cost_pending(&state).await;
    assert_eq!(ask.estimate.total, 0.2);
    assert!(ask.summary.contains("image 作业"));
    assert!(
        state
            .costs
            .answer(&ask.id, sdw_domain::cost::CostDecision::Approve)
            .await
    );

    let outcome = running.await.unwrap().unwrap();
    assert!(matches!(outcome, WorkerOutcome::Succeeded(_)));
    let assets = state.assets.list_by_project(project.id, 10, None).unwrap();
    assert_eq!(assets.items.len(), 1);
    assert_eq!(
        state.jobs.get(job.id).unwrap().state,
        sdw_domain::job::JobState::Succeeded
    );

    let resp = router.oneshot(get("/api/v1/cost/budget")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["currency"], "CNY");
    assert_eq!(body["data"]["monthly_cap"], 200.0);
    assert!(body["data"]["spent"].as_f64().unwrap() >= 0.2);
}

#[tokio::test]
async fn cloud_image_job_refines_prompt_through_cost_gateway_when_enabled() {
    let (state, _router, _) = cloud_mock_state().await;
    let project = state
        .projects
        .create_with_creative(
            sdw_app::project::NewProject {
                name: "cloud-refine".into(),
                root_path: "/tmp/cloud-refine".into(),
            },
            sdw_domain::project::ProjectCreative {
                genre: "赛博悬疑".into(),
                logline: "雨夜里的失忆侦探".into(),
                visual_style: "冷蓝霓虹".into(),
                ..Default::default()
            },
        )
        .unwrap();
    let job = state
        .jobs
        .create(sdw_app::job::NewJob {
            project_id: project.id,
            kind: sdw_domain::job::JobKind::Image,
            input: json!({"prompt": "雨夜天台", "width": 1024, "height": 1024, "ai_refine": true}),
        })
        .unwrap();

    let worker = state.worker.clone();
    let mut running = tokio::spawn(async move { worker.run_once().await });
    let mut approvals = 0;
    let outcome = loop {
        tokio::select! {
            result = &mut running => break result.unwrap().unwrap(),
            _ = tokio::time::sleep(std::time::Duration::from_millis(10)) => {
                if let Some(ask) = state.costs.pending().await {
                    approvals += 1;
                    assert!(approvals <= 5, "unexpected extra cost confirmations");
                    assert!(state
                        .costs
                        .answer(&ask.id, sdw_domain::cost::CostDecision::Approve)
                        .await);
                }
            }
        }
    };
    let WorkerOutcome::Succeeded(completed) = outcome else {
        panic!("expected success, got {outcome:?}");
    };
    assert_eq!(completed.id, job.id);
    // 显式开启 2 轮文本细化 + 1 次图片生成，每次付费调用都单独确认。
    assert_eq!(approvals, 3);
    let output = completed.output.expect("image job output");
    assert_eq!(output["ai_refine"]["rounds"], 2);
    assert_eq!(output["ai_refine"]["model"], "cloud-unknown");
    assert!(output["final_prompt"]
        .as_str()
        .is_some_and(|s| !s.is_empty()));
}

#[tokio::test]
async fn text_job_reconciles_real_token_usage() {
    let app = Router::new().route(
        "/v1/chat/completions",
        post(|Json(_body): Json<Value>| async {
            Json(json!({
                "choices": [{"message": {"content": "云端回复"}}],
                "usage": {"prompt_tokens": 10000, "completion_tokens": 5000}
            }))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.2:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let state = sdwd::bootstrap::test_state();
    state
        .config
        .set(
            "models",
            "text",
            ConfigScope::Global,
            None,
            json!({
                "enabled": true,
                "provider": "openai_compatible",
                "base_url": format!("http://{addr}/v1"),
                "model": "deepseek-chat",
                "timeout_secs": 5
            }),
        )
        .unwrap();
    let project = state
        .projects
        .create(sdw_app::project::NewProject {
            name: "usage".into(),
            root_path: "/tmp/usage".into(),
        })
        .unwrap();
    state
        .jobs
        .create(sdw_app::job::NewJob {
            project_id: project.id,
            kind: sdw_domain::job::JobKind::Text,
            input: json!({"prompt": "统计真实用量"}),
        })
        .unwrap();
    let outcome = state.worker.run_once().await.unwrap();
    let WorkerOutcome::Succeeded(job) = outcome else {
        panic!("expected success, got {outcome:?}");
    };
    assert_eq!(
        job.output.as_ref().unwrap()["usage"]["prompt_tokens"],
        10000
    );

    let router = sdwd::http::router(state.clone());
    let resp = router
        .oneshot(get("/api/v1/cost/usage?days=1"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    let data = &body["data"];
    assert_eq!(data["calls"], 1);
    assert_eq!(data["prompt_tokens"], 10000);
    assert_eq!(data["completion_tokens"], 5000);
    let row = &data["rows"][0];
    assert_eq!(row["provider"], "openai_compatible");
    assert_eq!(row["model"], "deepseek-chat");
    assert_eq!(row["kind"], "text");
    assert_eq!(row["unsettled_calls"], 0);
    // 刊例价：输入 2 元/百万 + 输出 8 元/百万。
    assert_eq!(row["actual_total"], 0.06);
}

#[tokio::test]
async fn cost_usage_days_are_clamped() {
    let (router, _) = app();
    for (url, expected) in [
        ("/api/v1/cost/usage?days=0", 1),
        ("/api/v1/cost/usage?days=999", 366),
        ("/api/v1/cost/usage", 30),
    ] {
        let resp = router.clone().oneshot(get(url)).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = json_body(resp).await;
        assert_eq!(body["data"]["days"], expected);
        assert_eq!(body["data"]["rows"].as_array().unwrap().len(), 0);
    }
}

#[tokio::test]
async fn cost_bills_crud_and_reconcile() {
    let (router, _) = app();
    let now = sdw_domain::time::now_ms();
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/cost/bills",
            json!({
                "provider": "deepseek",
                "model": "deepseek-chat",
                "currency": "cny",
                "period_start": now - 86_400_000,
                "period_end": now,
                "total": 12.5,
                "note": "2026-12"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let bill = json_body(resp).await["data"].clone();
    assert_eq!(bill["currency"], "CNY");
    assert_eq!(bill["total"], 12.5);
    let bill_id = bill["id"].as_str().unwrap().to_string();

    let resp = router
        .clone()
        .oneshot(get("/api/v1/cost/bills"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(json_body(resp).await["data"].as_array().unwrap().len(), 1);

    let resp = router
        .clone()
        .oneshot(get("/api/v1/cost/bills/reconcile?days=30&currency=cny"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let data = json_body(resp).await["data"].clone();
    assert_eq!(data["currency"], "CNY");
    assert_eq!(data["bills"].as_array().unwrap().len(), 1);
    assert_eq!(data["bills_total"], 12.5);
    assert_eq!(data["usage_actual"], 0.0);
    assert_eq!(data["diff"], 12.5);

    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/cost/bills",
            json!({
                "provider": "p",
                "currency": "CNY",
                "period_start": now,
                "period_end": now - 1000,
                "total": 1.0
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let resp = router
        .clone()
        .oneshot(delete(&format!("/api/v1/cost/bills/{bill_id}")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    let resp = router
        .clone()
        .oneshot(get("/api/v1/cost/bills"))
        .await
        .unwrap();
    assert_eq!(json_body(resp).await["data"].as_array().unwrap().len(), 0);
}

async fn wait_cost_pending(state: &Arc<AppState>) -> sdw_app::ports::CostAsk {
    for _ in 0..200 {
        if let Some(ask) = state.costs.pending().await {
            return ask;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("cost ask did not appear");
}

async fn cloud_mock_state() -> (Arc<AppState>, Router, std::net::SocketAddr) {
    let app = Router::new()
        .route(
            "/v1/chat/completions",
            post(|Json(body): Json<Value>| async move {
                let content = if body.to_string().contains("任务级提示词子会话") {
                    "霓虹雨夜中的失忆侦探站在天台边缘，深色风衣被潮湿夜风吹起，远处广告牌冷蓝反光落入积水，低机位广角镜头缓慢推近，浅景深保留前景雨滴与远景城市灯带，35mm电影颗粒、真实皮肤与布料材质清晰，环境层次、光线方向、主体动作和连续状态明确，画面无字幕、无水印、无多余肢体。".repeat(2)
                } else {
                    "云端回复".into()
                };
                Json(json!({"choices": [{"message": {"content": content}}]}))
            }),
        )
        .route(
            "/v1/images/generations",
            post(|Json(_body): Json<Value>| async {
                Json(json!({"data": [{
                    "b64_json": "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII="
                }]}))
            }),
        );
    // 绑定在 127.0.0.2：测试里既真实可连，又会被 loopback 安全门禁判为“云端”，
    // 从而走花费确认。
    let listener = tokio::net::TcpListener::bind("127.0.0.2:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let state = sdwd::bootstrap::test_state();
    for (name, model) in [("text", "cloud-unknown"), ("image", "cloud-unknown")] {
        state
            .config
            .set(
                "models",
                name,
                ConfigScope::Global,
                None,
                json!({
                    "enabled": true,
                    "provider": "openai_compatible",
                    "base_url": format!("http://{addr}/v1"),
                    "model": model,
                    "timeout_secs": 5
                }),
            )
            .unwrap();
    }
    let router = sdwd::http::router(state.clone());
    (state, router, addr)
}

async fn text_mock_state() -> (Arc<AppState>, std::net::SocketAddr) {
    let app = Router::new().route(
        "/v1/chat/completions",
        post(|Json(_body): Json<Value>| async {
            Json(json!({"choices": [{"message": {"content": "from-mock"}}]}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let state = sdwd::bootstrap::test_state();
    state
        .config
        .set(
            "models",
            "text",
            ConfigScope::Global,
            None,
            json!({
                "enabled": true,
                "provider": "openai_compatible",
                "base_url": format!("http://{addr}/v1"),
                "model": "mock-text",
                "timeout_secs": 5
            }),
        )
        .unwrap();
    (state, addr)
}

#[tokio::test]
async fn comfy_worker_generates_image_asset() {
    let state = comfy_mock_state().await;

    let project = state
        .projects
        .create(sdw_app::project::NewProject {
            name: "comfy".into(),
            root_path: "/tmp/comfy".into(),
        })
        .unwrap();
    let job = state
        .jobs
        .create(sdw_app::job::NewJob {
            project_id: project.id,
            kind: sdw_domain::job::JobKind::Image,
            // 本用例只验证 ComfyUI 图片生成，不依赖文本模型或外部 API Key。
            input: json!({
                "prompt": "一只橘猫坐在窗边，主体动作与环境层次清晰，光线、色彩、材质和镜头构图具体可观察，画面无多余文字、无水印、无畸形肢体。".repeat(4),
                "ai_refine": false
            }),
        })
        .unwrap();

    let outcome = state.worker.run_once().await.unwrap();
    let WorkerOutcome::Succeeded(completed) = outcome else {
        panic!("expected success, got {outcome:?}");
    };
    let asset_id = completed.output.unwrap()["asset_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let asset = state.assets.get(asset_id).unwrap();
    assert_eq!(asset.kind, sdw_domain::asset::AssetKind::Image);
    let file = state.assets.file(asset.id).unwrap();
    assert_eq!(file.bytes, PNG_1X1);
    let labels = state.assets.labels(asset.id).unwrap();
    let has_label = |key: &str, value: &str| {
        labels
            .iter()
            .any(|label| label.key == key && label.value == value)
    };
    assert!(has_label("origin", "generated"));
    assert!(has_label("provider", "comfyui"));
    assert!(has_label("model", "mock-comfy"));
    assert!(has_label("operation", "generate"));
    assert!(labels
        .iter()
        .any(|label| label.key == "seed" && !label.value.is_empty()));
    assert_eq!(job.state, sdw_domain::job::JobState::Queued);
}

#[tokio::test]
async fn openai_tts_worker_generates_audio_asset() {
    const WAV: &[u8] = b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x40\x1f\x00\x00\x80>\x00\x00\x02\x00\x10\x00data\x00\x00\x00\x00";
    let app = Router::new().route(
        "/v1/audio/speech",
        post(|Json(_body): Json<Value>| async {
            (
                [(axum::http::header::CONTENT_TYPE, "audio/wav")],
                WAV.to_vec(),
            )
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let state = sdwd::bootstrap::test_state();
    state
        .config
        .set(
            "models",
            "audio",
            ConfigScope::Global,
            None,
            json!({
                "enabled": true,
                "provider": "openai_compatible",
                "base_url": format!("http://{addr}/v1"),
                "model": "mock-tts",
                "timeout_secs": 5
            }),
        )
        .unwrap();
    let project = state
        .projects
        .create(sdw_app::project::NewProject {
            name: "tts".into(),
            root_path: "/tmp/tts".into(),
        })
        .unwrap();
    state
        .jobs
        .create(sdw_app::job::NewJob {
            project_id: project.id,
            kind: sdw_domain::job::JobKind::Audio,
            input: json!({"prompt": "你好", "voice": "alloy", "format": "wav"}),
        })
        .unwrap();

    let outcome = state.worker.run_once().await.unwrap();
    let WorkerOutcome::Succeeded(completed) = outcome else {
        panic!("expected success, got {outcome:?}");
    };
    let asset_id = completed.output.unwrap()["asset_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let asset = state.assets.get(asset_id).unwrap();
    assert_eq!(asset.kind, sdw_domain::asset::AssetKind::Audio);
    let file = state.assets.file(asset.id).unwrap();
    assert_eq!(file.bytes, WAV);
    assert_eq!(file.mime, "audio/wav");
}

#[tokio::test]
async fn openai_video_worker_generates_video_asset() {
    const MP4: &[u8] = b"\x00\x00\x00\x18ftypisom\x00\x00\x02\x00isomiso2avc1mp41";
    let app = Router::new()
        .route(
            "/v1/videos/generations",
            post(|Json(_body): Json<Value>| async {
                Json(json!({"data":[{"url": "/v1/file.mp4", "mime_type": "video/mp4"}]}))
            }),
        )
        .route(
            "/v1/file.mp4",
            axum::routing::get(|| async {
                (
                    [(axum::http::header::CONTENT_TYPE, "video/mp4")],
                    MP4.to_vec(),
                )
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let state = sdwd::bootstrap::test_state();
    state
        .config
        .set(
            "models",
            "video",
            ConfigScope::Global,
            None,
            json!({
                "enabled": true,
                "provider": "openai_compatible",
                "base_url": format!("http://{addr}/v1"),
                "model": "mock-video",
                "timeout_secs": 5
            }),
        )
        .unwrap();
    let project = state
        .projects
        .create(sdw_app::project::NewProject {
            name: "video".into(),
            root_path: "/tmp/video".into(),
        })
        .unwrap();
    state
        .jobs
        .create(sdw_app::job::NewJob {
            project_id: project.id,
            kind: sdw_domain::job::JobKind::Video,
            // 本用例只验证视频模型适配器，不依赖文本模型或外部 API Key。
            input: json!({
                "prompt": "海浪反复拍打礁石，主体动作与环境层次清晰，光线、色彩、材质和镜头构图具体可观察，画面无多余文字、无水印、无畸形肢体。".repeat(4),
                "seconds": 3,
                "width": 640,
                "height": 360,
                "ai_refine": false
            }),
        })
        .unwrap();

    let outcome = state.worker.run_once().await.unwrap();
    let WorkerOutcome::Succeeded(completed) = outcome else {
        panic!("expected success, got {outcome:?}");
    };
    let asset_id = completed.output.unwrap()["asset_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let asset = state.assets.get(asset_id).unwrap();
    assert_eq!(asset.kind, sdw_domain::asset::AssetKind::Video);
    let file = state.assets.file(asset.id).unwrap();
    assert_eq!(file.bytes, MP4);
    assert_eq!(file.mime, "video/mp4");
}

async fn comfy_mock_state() -> Arc<AppState> {
    let app = Router::new()
        .route(
            "/prompt",
            post(|Json(_body): Json<Value>| async { Json(json!({"prompt_id": "p1"})) }),
        )
        .route(
            "/history/:id",
            axum::routing::get(|| async {
                Json(json!({
                    "p1": {"outputs": {"9": {"images": [{
                        "filename": "out.png", "subfolder": "", "type": "output"
                    }]}}}
                }))
            }),
        )
        .route("/view", axum::routing::get(|| async { PNG_1X1.to_vec() }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let state = sdwd::bootstrap::test_state();
    state
        .config
        .set(
            "models",
            "image",
            ConfigScope::Global,
            None,
            json!({
                "enabled": true,
                "provider": "comfyui",
                "base_url": format!("http://{addr}"),
                "model": "mock-comfy",
                "timeout_secs": 5,
                "workflow": {
                    "3": {"inputs": {"text": "__PROMPT__"}}
                }
            }),
        )
        .unwrap();
    state
}

#[tokio::test]
async fn asset_labels_are_read_only_and_system_managed() {
    let (router, _) = app();
    let project = create_project(&router, "p").await;
    let project_id = project["id"].as_str().unwrap();
    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename=cat.png"),
            PNG_1X1,
        ))
        .await
        .unwrap();
    let asset_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let path = format!("/api/v1/assets/{asset_id}/labels");
    let resp = router.clone().oneshot(get(&path)).await.unwrap();
    let body = json_body(resp).await;
    // 1x1 PNG 自动体检 fail；除了 auto 标签外不应有别的标签。
    let labels = body["data"].as_array().unwrap();
    assert!(labels.iter().all(|label| label["source"] == "auto"));
    assert!(labels
        .iter()
        .any(|label| label["key"] == "quality" && label["value"] == "fail"));

    let resp = router
        .clone()
        .oneshot(post_json(
            &path,
            json!({"key": "review", "value": "approved"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::METHOD_NOT_ALLOWED);

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("{path}/remove"),
            json!({"key": "review", "value": "approved"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    let resp = router.clone().oneshot(get(&path)).await.unwrap();
    let body = json_body(resp).await;
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .all(|label| label["source"] == "auto"));
}

#[tokio::test]
async fn review_writes_label_and_note() {
    let (router, _) = app();
    let project = create_project(&router, "p").await;
    let project_id = project["id"].as_str().unwrap();
    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename=cat.png"),
            PNG_1X1,
        ))
        .await
        .unwrap();
    let asset_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{asset_id}/review"),
            json!({"action": "approve"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(json_body(resp).await["data"]["review_state"], "approved");

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/assets/{asset_id}/labels")))
        .await
        .unwrap();
    let labels = json_body(resp).await;
    assert!(labels["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|l| l["key"] == "review" && l["value"] == "approved"));

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{asset_id}/review"),
            json!({"action": "reject"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(json_body(resp).await["data"]["review_state"], "rejected");

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/assets/{asset_id}/labels")))
        .await
        .unwrap();
    let labels = json_body(resp).await;
    let active: Vec<_> = labels["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["removed_at"].is_null() && l["source"] != "auto")
        .collect();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0]["value"], "rejected");

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/assets/{asset_id}/reviews")))
        .await
        .unwrap();
    let notes = json_body(resp).await;
    assert_eq!(notes["data"].as_array().unwrap().len(), 2);
    assert_eq!(notes["data"][1]["note"], "");

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{asset_id}/review"),
            json!({"action": "rework", "parameters": {"fps": 0}}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let parameters = json!({
        "prompt": "fix hands",
        "width": 1280,
        "height": 720,
        "duration_s": 6,
        "fps": 24,
        "seed": 7,
        "steps": 30
    });
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{asset_id}/review"),
            json!({
                "action": "rework",
                "parameters": parameters
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(json_body(resp).await["data"]["review_state"], "rework");

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/assets/{asset_id}/reviews")))
        .await
        .unwrap();
    let notes = json_body(resp).await;
    assert_eq!(notes["data"].as_array().unwrap().len(), 3);
    assert_eq!(notes["data"][2]["note"], "");
    assert_eq!(notes["data"][2]["parameters"]["width"], 1280);
    assert_eq!(notes["data"][2]["parameters"]["prompt"], "fix hands");
}

#[tokio::test]
async fn review_rework_queues_job_with_selected_model_and_version() {
    let (router, state) = app();
    let project = create_project(&router, "rework-queue").await;
    let project_id: sdw_domain::ids::ProjectId = project["id"].as_str().unwrap().parse().unwrap();
    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{}/assets?filename=rework.png", project_id),
            PNG_2X2_RED,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let asset_id: sdw_domain::ids::AssetId = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let source = state
        .jobs
        .create_internal(sdw_app::job::NewJob {
            project_id,
            kind: sdw_domain::job::JobKind::Image,
            input: json!({
                "prompt": "雨夜天台上的原创画面",
                "provider": "ark",
                "model": "doubao-seedream-5-0-pro-260628",
                "width": 1024,
                "height": 1024,
                "seed": 111
            }),
        })
        .unwrap();
    let source_session = source.input["prompt_session_id"].clone();
    state
        .assets
        .add_system_labels(
            asset_id,
            "generation",
            &[
                ("job_id".into(), source.id.to_string()),
                ("provider".into(), "ark".into()),
                ("model".into(), "doubao-seedream-5-0-pro-260628".into()),
                ("width".into(), "1024".into()),
                ("height".into(), "1024".into()),
                ("seed".into(), "111".into()),
            ],
        )
        .unwrap();

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{asset_id}/review"),
            json!({
                "action": "rework",
                "note": "改成更紧的竖构图",
                "parameters": {
                    "provider": "bailian",
                    "model": "qwen-image-2.0",
                    "width": 768,
                    "seed": 999
                }
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(json_body(resp).await["data"]["review_state"], "rework");

    let jobs = state.jobs.list(Some(project_id), 10, None).unwrap().items;
    let queued = jobs
        .iter()
        .find(|job| job.id != source.id)
        .expect("rework 应创建新的修改作业");
    assert_eq!(queued.state, sdw_domain::job::JobState::Queued);
    assert_eq!(queued.kind, sdw_domain::job::JobKind::Image);
    assert_eq!(queued.input["provider"], "bailian");
    assert_eq!(queued.input["model"], "qwen-image-2.0");
    assert_eq!(queued.input["width"], 768);
    assert_eq!(queued.input["seed"], 999);
    assert_eq!(queued.input["revision_of"], source.id.to_string());
    assert_eq!(queued.input["revision_asset_id"], asset_id.to_string());
    assert_eq!(queued.input["revision_request"], "改成更紧的竖构图");
    assert_eq!(queued.input["prompt_session_id"], source_session);

    // 素材已经是 rework 状态时再次提交修改，也必须新建修订作业而不是 409。
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{asset_id}/review"),
            json!({
                "action": "rework",
                "note": "再收紧一点",
                "parameters": { "width": 960 }
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let jobs = state.jobs.list(Some(project_id), 10, None).unwrap().items;
    let revisions: Vec<_> = jobs.iter().filter(|job| job.id != source.id).collect();
    assert_eq!(revisions.len(), 2, "重复修改应各自生成一个修订作业");
    let second = revisions
        .iter()
        .find(|job| job.input["revision_request"] == "再收紧一点")
        .expect("应创建第二次修改作业");
    assert_eq!(second.state, sdw_domain::job::JobState::Queued);
    assert_eq!(second.input["width"], 960);
    assert_eq!(second.input["revision_asset_id"], asset_id.to_string());

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/jobs?project_id={project_id}")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|job| job["id"] == queued.id.to_string()
            && job["state"] == "queued"
            && job["input"]["revision_request"] == "改成更紧的竖构图"));
}

#[tokio::test]
async fn review_auto_check_schedules_hidden_session_and_clears_checking_on_finish() {
    let (router, state) = app();
    let project = create_project(&router, "auto-check").await;
    let project_id = project["id"].as_str().unwrap().to_string();

    // 默认关闭：普通上传不创建内部检查任务。
    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename=plain.png"),
            PNG_1X1,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    assert!(json_body(resp).await["data"]["ai_review"].is_null());
    assert!(state
        .jobs
        .list(None, 100, None)
        .unwrap()
        .items
        .iter()
        .all(|job| job.input.get("review_auto_check").is_none()));

    state
        .config
        .set(
            "review",
            "auto_check",
            ConfigScope::Global,
            None,
            json!({ "enabled": true }),
        )
        .unwrap();

    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename=checked.png"),
            PNG_2X2_RED,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let asset = json_body(resp).await;
    let asset_id = asset["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(asset["data"]["ai_review"], "checking");

    let check_job = state
        .jobs
        .list(None, 100, None)
        .unwrap()
        .items
        .into_iter()
        .find(|job| {
            job.input.get("asset_id").and_then(Value::as_str) == Some(asset_id.as_str())
                && job.input.get("review_auto_check").and_then(Value::as_bool) == Some(true)
        })
        .expect("应创建内部自动检查任务");
    assert_eq!(check_job.kind, sdw_domain::job::JobKind::Vision);

    let visible_sessions = state.db.list_visible_sessions(None, 100, None).unwrap();
    assert!(visible_sessions
        .iter()
        .all(|session| session.identity != sdw_domain::agent::REVIEW_CHECKER_IDENTITY));
    let check_session = state
        .db
        .list_sessions(None, 100, None)
        .unwrap()
        .into_iter()
        .find(|session| session.identity == sdw_domain::agent::REVIEW_CHECKER_IDENTITY)
        .expect("应创建独立自动检查会话");

    state.jobs.claim(check_job.id).unwrap();
    let completed = state
        .jobs
        .complete(
            check_job.id,
            json!({
                "status": "needs_attention",
                "summary": "手部结构异常",
                "issues": [{"problem": "六指"}]
            }),
        )
        .unwrap();
    assert_eq!(completed.state, sdw_domain::job::JobState::Succeeded);

    let asset_uuid: sdw_domain::ids::AssetId = asset_id.parse().unwrap();
    assert_eq!(
        state.assets.ai_review_status(asset_uuid).unwrap(),
        Some("needs_attention".into())
    );
    let labels = state.assets.labels(asset_uuid).unwrap();
    assert!(labels
        .iter()
        .any(|label| label.key == "ai_review" && label.value == "needs_attention"));
    assert!(labels
        .iter()
        .any(|label| label.key == "ai_review_note" && label.value.contains("手部")));
    assert!(!labels
        .iter()
        .any(|label| label.key == "ai_review" && label.value == "checking"));
    let messages = state.db.messages(&check_session.id, 100).unwrap();
    assert!(messages
        .last()
        .is_some_and(|message| message.content.contains("needs_attention")));
    let terminal_labels_before = labels
        .iter()
        .filter(|label| {
            label.is_active() && label.key == "ai_review" && label.value == "needs_attention"
        })
        .count();
    let messages_before = messages.len();
    let tracker = sdw_app::review_check::ReviewAutoCheckTracker::new(
        state.db.clone(),
        state.db.clone(),
        state.events.clone(),
    );
    tracker.on_terminal(&completed);
    tracker.on_terminal(&completed);
    let repeated_labels = state.assets.labels(asset_uuid).unwrap();
    assert_eq!(
        repeated_labels
            .iter()
            .filter(|label| {
                label.is_active() && label.key == "ai_review" && label.value == "needs_attention"
            })
            .count(),
        terminal_labels_before
    );
    assert_eq!(
        state.db.messages(&check_session.id, 100).unwrap().len(),
        messages_before,
        "重复终态回调不能重复追加自动检查结果"
    );

    // 排队中的内部检查被取消时，也必须清掉 checking 遮罩。
    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename=cancel-check.png"),
            PNG_BIG,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let cancel_asset_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let cancel_job = state
        .jobs
        .list(None, 100, None)
        .unwrap()
        .items
        .into_iter()
        .find(|job| {
            job.input.get("asset_id").and_then(Value::as_str) == Some(cancel_asset_id.as_str())
                && job.input.get("review_auto_check").and_then(Value::as_bool) == Some(true)
        })
        .expect("应创建待取消的内部检查任务");
    state.jobs.cancel(cancel_job.id).unwrap();
    let cancel_asset_uuid: sdw_domain::ids::AssetId = cancel_asset_id.parse().unwrap();
    assert_eq!(
        state.assets.ai_review_status(cancel_asset_uuid).unwrap(),
        Some("cancelled".into())
    );
}

#[tokio::test]
async fn manual_upload_auto_approve_follows_review_config() {
    let (router, _) = app();
    let project = create_project(&router, "manual-review-config").await;
    let project_id = project["id"].as_str().unwrap();

    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename=a.png"),
            PNG_1X1,
        ))
        .await
        .unwrap();
    assert_eq!(json_body(resp).await["data"]["review_state"], "pending");

    let resp = router
        .clone()
        .oneshot(put_json(
            "/api/v1/config/review/manual_import?scope=global",
            json!({"value": {"auto_approve": true}}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename=b.png"),
            PNG_2X2_RED,
        ))
        .await
        .unwrap();
    let body = json_body(resp).await;
    assert_eq!(body["data"]["review_state"], "approved");
    let asset_id = body["data"]["id"].as_str().unwrap();

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/assets/{asset_id}/labels")))
        .await
        .unwrap();
    let labels = json_body(resp).await;
    assert!(labels["data"].as_array().unwrap().iter().any(|label| {
        label["key"] == "review" && label["value"] == "approved" && label["source"] == "auto"
    }));

    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename=save.png&manual=false"),
            PNG_BIG,
        ))
        .await
        .unwrap();
    assert_eq!(json_body(resp).await["data"]["review_state"], "pending");
}

#[tokio::test]
async fn batch_review_and_summary_are_partial_and_scoped() {
    let (router, _) = app();
    let project = create_project(&router, "batch-review").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let mut assets = Vec::new();
    for (name, bytes) in [
        ("a.png", PNG_1X1),
        ("b.png", PNG_2X2_RED),
        ("c.txt", b"hello".as_slice()),
    ] {
        let resp = router
            .clone()
            .oneshot(post_bytes(
                &format!("/api/v1/projects/{project_id}/assets?filename={name}"),
                bytes,
            ))
            .await
            .unwrap();
        assets.push(
            json_body(resp).await["data"]["id"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    assert_eq!(
        assets
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        3
    );
    // 另一个工程的素材：批量里只记该项失败。
    let other = create_project(&router, "batch-review-other").await;
    let other_id = other["id"].as_str().unwrap();
    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{other_id}/assets?filename=z.txt"),
            b"other-project",
        ))
        .await
        .unwrap();
    let other_asset = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    // 先单独通过第一个，批量再通过 → 该项失败。
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{}/review", assets[0]),
            json!({"action": "approve"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/assets/review",
            json!({
                "asset_ids": [assets[0], assets[1], other_asset],
                "action": "approve",
                "project_id": project_id
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["ok_count"], 1);
    assert_eq!(body["data"]["failed_count"], 2);
    assert!(body["data"]["items"][0]["error"].is_string());
    assert!(body["data"]["items"][2]["error"]
        .as_str()
        .unwrap()
        .contains("不属于"));

    let resp = router
        .clone()
        .oneshot(get(&format!(
            "/api/v1/projects/{project_id}/review-summary"
        )))
        .await
        .unwrap();
    let summary = json_body(resp).await["data"].clone();
    assert_eq!(summary["total"], 3);
    assert_eq!(summary["approved"], 2);
    assert_eq!(summary["pending"], 1);

    // 修改不要求原因；空/重复/101 个 → 422。
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/assets/review",
            json!({"asset_ids": [assets[2]], "action": "rework", "note": "  "}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["ok_count"], 1);
    assert_eq!(body["data"]["failed_count"], 0);

    // 修改参数不合法仍由请求级校验整体拒绝。
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/assets/review",
            json!({
                "asset_ids": [assets[2]],
                "action": "rework",
                "parameters": {"fps": 0}
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    for case in [
        json!({"asset_ids": [], "action": "approve"}),
        json!({"asset_ids": [assets[1], assets[1]], "action": "approve"}),
        json!({"asset_ids": (0..101).map(|_| "0190f000-0000-7000-8000-000000000000").collect::<Vec<_>>(), "action": "approve"}),
    ] {
        let resp = router
            .clone()
            .oneshot(post_json("/api/v1/assets/review", case.clone()))
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "case={case}"
        );
    }
}

#[tokio::test]
async fn asset_search_filters_and_paginates() {
    let (router, _) = app();
    let project = create_project(&router, "asset-search").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let mut ids = Vec::new();
    for (name, bytes) in [
        ("cat.png", PNG_1X1),
        ("cat2.png", PNG_2X2_RED),
        ("dog.txt", b"dog text".as_slice()),
        ("notes.txt", b"notes".as_slice()),
    ] {
        let resp = router
            .clone()
            .oneshot(post_bytes(
                &format!("/api/v1/projects/{project_id}/assets?filename={name}"),
                bytes,
            ))
            .await
            .unwrap();
        ids.push(
            json_body(resp).await["data"]["id"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{}/review", ids[0]),
            json!({"action": "approve"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    // 另一个工程的素材不会混进来。
    let other = create_project(&router, "asset-search-other").await;
    let other_id = other["id"].as_str().unwrap();
    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{other_id}/assets?filename=cat-other.png"),
            b"other-image",
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);

    async fn search(router: &axum::Router, uri: &str) -> (StatusCode, Value) {
        let resp = router.clone().oneshot(get(uri)).await.unwrap();
        let status = resp.status();
        (status, json_body(resp).await)
    }

    let (status, body) = search(
        &router,
        &format!("/api/v1/projects/{project_id}/assets/search?q=CAT"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"].as_array().unwrap().len(), 2, "{body}");

    let (_, body) = search(
        &router,
        &format!("/api/v1/projects/{project_id}/assets/search?kind=image"),
    )
    .await;
    assert_eq!(body["data"].as_array().unwrap().len(), 2);

    let (_, body) = search(
        &router,
        &format!("/api/v1/projects/{project_id}/assets/search?kind=text&q=dog"),
    )
    .await;
    assert_eq!(body["data"].as_array().unwrap().len(), 1);
    assert_eq!(body["data"][0]["id"], ids[2].as_str());

    let (_, body) = search(
        &router,
        &format!("/api/v1/projects/{project_id}/assets/search?review_state=approved"),
    )
    .await;
    assert_eq!(body["data"].as_array().unwrap().len(), 1);
    assert_eq!(body["data"][0]["id"], ids[0].as_str());

    let (_, body) = search(
        &router,
        &format!("/api/v1/projects/{project_id}/assets/search?quality=fail"),
    )
    .await;
    assert_eq!(body["data"].as_array().unwrap().len(), 2);

    let (_, body) = search(
        &router,
        &format!("/api/v1/projects/{project_id}/assets/search?media_state=ready"),
    )
    .await;
    assert_eq!(body["data"].as_array().unwrap().len(), 4);

    // 通配符按字面量处理。
    let (_, body) = search(
        &router,
        &format!("/api/v1/projects/{project_id}/assets/search?q=%25"),
    )
    .await;
    assert!(body["data"].as_array().unwrap().is_empty());

    // 游标分页。
    let (_, body) = search(
        &router,
        &format!("/api/v1/projects/{project_id}/assets/search?kind=image&limit=1"),
    )
    .await;
    assert_eq!(body["data"].as_array().unwrap().len(), 1);
    let cursor = body["meta"]["next_cursor"].as_str().unwrap().to_string();
    let (_, body) = search(
        &router,
        &format!("/api/v1/projects/{project_id}/assets/search?kind=image&limit=1&cursor={cursor}"),
    )
    .await;
    assert_eq!(body["data"].as_array().unwrap().len(), 1);
    assert!(body["meta"]["next_cursor"].is_null());

    // 未知枚举 → 422。
    let (status, _) = search(
        &router,
        &format!("/api/v1/projects/{project_id}/assets/search?kind=weird"),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn asset_trash_restore_and_purge_rules() {
    let (router, _) = app();
    let project = create_project(&router, "asset-trash").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let mut ids = Vec::new();
    for (name, bytes) in [("a.png", PNG_1X1), ("b.png", PNG_2X2_RED)] {
        let resp = router
            .clone()
            .oneshot(post_bytes(
                &format!("/api/v1/projects/{project_id}/assets?filename={name}"),
                bytes,
            ))
            .await
            .unwrap();
        ids.push(
            json_body(resp).await["data"]["id"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }

    // 时间轴引用第一个素材，删除后导出检查要拦住。
    let doc = json!({
        "fps": 10,
        "width": 64,
        "height": 36,
        "tracks": [{
            "id": "v1",
            "kind": "video",
            "clips": [{
                "id": "c1",
                "asset_id": ids[0],
                "start_ms": 0,
                "duration_ms": 300
            }]
        }]
    });
    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/projects/{project_id}/timeline"),
            json!({"doc": doc, "expected_revision": 0}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let check_url = format!("/api/v1/projects/{project_id}/export-check");
    let resp = router.clone().oneshot(get(&check_url)).await.unwrap();
    let body = json_body(resp).await;
    assert!(!body["data"]["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["code"] == "asset_trashed"));

    // 移入回收站：列表消失，trashed=true 能看到。
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{}/trash", ids[0]),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/projects/{project_id}/assets")))
        .await
        .unwrap();
    assert_eq!(json_body(resp).await["data"].as_array().unwrap().len(), 1);
    let resp = router
        .clone()
        .oneshot(get(&format!(
            "/api/v1/projects/{project_id}/assets/search?trashed=true"
        )))
        .await
        .unwrap();
    let body = json_body(resp).await;
    assert_eq!(body["data"].as_array().unwrap().len(), 1);
    assert_eq!(body["data"][0]["id"], ids[0].as_str());

    // 导出检查拦住回收站素材。
    let resp = router.clone().oneshot(get(&check_url)).await.unwrap();
    let body = json_body(resp).await;
    let blockers = body["data"]["blockers"].as_array().unwrap();
    assert!(blockers.iter().any(|item| item["code"] == "asset_trashed"));

    // 重复删除冲突；恢复后能看到。
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{}/trash", ids[0]),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{}/restore", ids[0]),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/projects/{project_id}/assets")))
        .await
        .unwrap();
    assert_eq!(json_body(resp).await["data"].as_array().unwrap().len(), 2);
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{}/restore", ids[0]),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);

    // 彻底删除：未确认 422、不在回收站且未打回 409。
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{}/purge", ids[0]),
            json!({"confirm": false}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{}/purge", ids[0]),
            json!({"confirm": true}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);

    // 回收站里的可以确认删除，行和文件都没了。
    router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{}/trash", ids[0]),
            json!({}),
        ))
        .await
        .unwrap();
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{}/purge", ids[0]),
            json!({"confirm": true}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/assets/{}", ids[0])))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/assets/{}/file", ids[0])))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    // 已打回的素材允许在审阅页二次确认后彻底删除。
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{}/review", ids[1]),
            json!({"action": "reject", "note": "手部穿帮"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{}/purge", ids[1]),
            json!({"confirm": true}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn openapi_document_lists_paths_and_schemas() {
    let (router, _) = app();
    let resp = router.oneshot(get("/api/v1/openapi.json")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert!(body["paths"]["/api/v1/projects"]["get"].is_object());
    assert!(body["components"]["schemas"]["ProjectResponse"].is_object());
    assert!(body["components"]["schemas"]["TimelineDoc"].is_object());
}

#[tokio::test]
async fn project_pack_contains_manifest_and_asset() {
    let (router, _) = app();
    let project = create_project(&router, "pack").await;
    let project_id = project["id"].as_str().unwrap();
    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename=cat.png"),
            PNG_1X1,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/projects/{project_id}/packs"),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let pack = json_body(resp).await["data"].clone();
    let pack_id = pack["id"].as_str().unwrap();
    assert!(pack["size_bytes"].as_u64().unwrap() > 0);
    assert_eq!(pack["sha256"].as_str().unwrap().len(), 64);
    assert!(
        pack["file_path"]
            .as_str()
            .is_some_and(|path| Path::new(path).is_file()),
        "工程包响应应带可定位的绝对文件路径：{pack}"
    );

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/projects/{project_id}/packs")))
        .await
        .unwrap();
    assert_eq!(json_body(resp).await["data"].as_array().unwrap().len(), 1);

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/packs/{pack_id}/file")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()[header::CONTENT_TYPE].to_str().unwrap(),
        "application/zip"
    );
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes.to_vec())).unwrap();
    let mut manifest = String::new();
    use std::io::Read as _;
    archive
        .by_name("manifest.json")
        .unwrap()
        .read_to_string(&mut manifest)
        .unwrap();
    assert!(manifest.contains("\"assets\""));
    assert!(archive.by_name("manifest.json").is_ok());
}

#[tokio::test]
async fn pack_import_creates_new_project_and_remaps_assets() {
    let (router, _) = app();
    let project = create_project(&router, "pack-src").await;
    let project_id = project["id"].as_str().unwrap().to_string();

    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename=cat.png"),
            PNG_1X1,
        ))
        .await
        .unwrap();
    let asset_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let doc = json!({
        "fps": 10,
        "width": 64,
        "height": 36,
        "tracks": [{
            "id": "v1",
            "kind": "video",
            "clips": [{
                "id": "c1",
                "asset_id": asset_id,
                "start_ms": 0,
                "duration_ms": 300
            }]
        }]
    });
    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/projects/{project_id}/timeline"),
            json!({"doc": doc, "expected_revision": 0}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/projects/{project_id}/packs"),
            json!({}),
        ))
        .await
        .unwrap();
    let pack = json_body(resp).await["data"].clone();
    let pack_id = pack["id"].as_str().unwrap().to_string();
    let pack_sha = pack["sha256"].as_str().unwrap().to_string();

    // 原包可以逐项校验。
    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/packs/{pack_id}/verify")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let report = json_body(resp).await["data"].clone();
    assert_eq!(report["ok"], true, "{report}");
    assert_eq!(report["asset_count"], 1);
    assert_eq!(report["schema_version"], 2);
    assert_eq!(report["timeline_present"], true);
    assert_eq!(report["branch_count"], 1);

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/packs/{pack_id}/file")))
        .await
        .unwrap();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();

    // 导入为新工程：素材/时间轴都重建。
    let resp = router
        .clone()
        .oneshot(post_bytes(
            "/api/v1/packs/import?name=pack-imported",
            &bytes,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let body = json_body(resp).await;
    let imported = body["data"].clone();
    let new_project_id = imported["project"]["id"].as_str().unwrap().to_string();
    assert_ne!(new_project_id, project_id);
    assert_eq!(imported["project"]["name"], "pack-imported");
    assert_eq!(imported["source_project_name"], "pack-src");
    assert_eq!(imported["schema_version"], 2);
    assert_eq!(imported["assets_imported"], 1);
    assert_eq!(imported["assets_deduplicated"], 0);
    assert_eq!(imported["timeline_imported"], true);
    assert_eq!(imported["pack"]["sha256"], pack_sha.as_str());
    let imported_pack_id = imported["pack"]["id"].as_str().unwrap().to_string();

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/projects/{new_project_id}/timeline")))
        .await
        .unwrap();
    let timeline = json_body(resp).await["data"].clone();
    let new_asset = timeline["doc"]["tracks"][0]["clips"][0]["asset_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(new_asset, asset_id, "{timeline}");

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/assets/{new_asset}/file")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/packs/{imported_pack_id}/verify")))
        .await
        .unwrap();
    let report = json_body(resp).await["data"].clone();
    assert_eq!(report["ok"], true, "{report}");
    assert_eq!(report["pack_id"], imported_pack_id.as_str());

    // 非法字节 → 422。
    let resp = router
        .clone()
        .oneshot(post_bytes("/api/v1/packs/import", b"not-a-zip"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json_body(resp).await["error"]["code"], "validation_error");
}

#[tokio::test]
async fn timeline_export_produces_mp4() {
    if std::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_err()
    {
        return;
    }
    let (router, _) = app();
    let project = create_project(&router, "export").await;
    let project_id = project["id"].as_str().unwrap();
    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename=shot.png"),
            PNG_1X1,
        ))
        .await
        .unwrap();
    let asset_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let doc = json!({
        "fps": 10,
        "width": 64,
        "height": 36,
        "tracks": [{
            "id": "v1",
            "kind": "video",
            "clips": [{
                "id": "c1",
                "asset_id": asset_id,
                "start_ms": 0,
                "duration_ms": 300,
                "label": "shot"
            }]
        }]
    });
    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/projects/{project_id}/timeline"),
            json!({"doc": doc, "expected_revision": 0}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/projects/{project_id}/exports"),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let export = json_body(resp).await["data"].clone();
    let export_id = export["id"].as_str().unwrap();
    assert!(export["size_bytes"].as_u64().unwrap() > 0);
    assert!(
        export["branch_id"].as_str().is_some(),
        "导出记录应带分支: {export}"
    );

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/exports/{export_id}/file")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()[header::CONTENT_TYPE].to_str().unwrap(),
        "video/mp4"
    );
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(bytes.len() > 100);
}

#[tokio::test]
async fn jianying_export_produces_draft_zip_without_ffmpeg() {
    let (router, _) = app();
    let project = create_project(&router, "jianying-export").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let asset_id = upload_png(&router, &project_id, "shot.png", PNG_1X1).await;

    let doc = json!({
        "fps": 30,
        "width": 1920,
        "height": 1080,
        "tracks": [
            {
                "id": "v1",
                "kind": "video",
                "clips": [{
                    "id": "c1",
                    "asset_id": asset_id,
                    "start_ms": 0,
                    "duration_ms": 1200,
                    "label": "镜头"
                }]
            },
            {
                "id": "t1",
                "kind": "text",
                "clips": [{
                    "id": "s1",
                    "start_ms": 200,
                    "duration_ms": 900,
                    "label": "字幕",
                    "text": "你好剪映"
                }]
            }
        ]
    });
    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/projects/{project_id}/timeline"),
            json!({"doc": doc, "expected_revision": 0}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/projects/{project_id}/exports/jianying"),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let body = json_body(resp).await;
    let data = &body["data"];
    let export = &data["export"];
    let export_id = export["id"].as_str().unwrap().to_string();
    assert_eq!(export["format"], "zip");
    assert!(
        export["filename"].as_str().unwrap().ends_with(".zip"),
        "{export}"
    );
    assert!(
        export["file_path"]
            .as_str()
            .is_some_and(|path| Path::new(path).is_file()),
        "剪映导出应返回可定位的绝对文件路径：{export}"
    );
    assert!(!data["draft_name"].as_str().unwrap().is_empty());
    assert!(
        data["draft_dir"].as_str().is_some_and(|path| {
            let dir = Path::new(path);
            dir.join("draft_info.json").is_file() && dir.join("draft_content.json").is_file()
        }),
        "剪映导出应返回已展开的草稿目录：{data}"
    );
    assert_eq!(data["clip_count"].as_u64(), Some(2));
    assert!(data["duration_ms"].as_u64().unwrap() >= 1200);
    assert!(data["warnings"].is_array());

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/exports/{export_id}/file")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()[header::CONTENT_TYPE].to_str().unwrap(),
        "application/zip"
    );
    let disposition = resp.headers()[header::CONTENT_DISPOSITION]
        .to_str()
        .unwrap()
        .to_string();
    assert!(disposition.contains(".zip"), "{disposition}");
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(bytes.starts_with(b"PK"), "剪映草稿包应是 ZIP");

    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(bytes.to_vec())).expect("zip archive");
    let mut names = Vec::new();
    for index in 0..archive.len() {
        names.push(archive.by_index(index).unwrap().name().to_string());
    }
    assert!(
        names
            .iter()
            .any(|name| name.ends_with("draft_content.json")),
        "{names:?}"
    );
    assert!(
        names.iter().any(|name| name.ends_with("draft_info.json")),
        "{names:?}"
    );
    assert!(
        names
            .iter()
            .any(|name| name.ends_with("draft_meta_info.json")),
        "{names:?}"
    );
    assert!(
        names.iter().any(|name| name.contains("/media/")),
        "素材应随草稿打包: {names:?}"
    );

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/projects/{project_id}/exports")))
        .await
        .unwrap();
    let list = json_body(resp).await;
    let record = list["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == export_id.as_str())
        .expect("export record");
    assert_eq!(record["format"], "zip");
    let export_path = record["file_path"]
        .as_str()
        .expect("export file path")
        .to_string();
    assert!(Path::new(&export_path).is_file(), "{export_path}");

    std::fs::remove_file(&export_path).unwrap();
    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/projects/{project_id}/exports")))
        .await
        .unwrap();
    let list = json_body(resp).await;
    assert!(
        !list["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["id"] == export_id.as_str()),
        "文件管理器删除导出文件后，接口不应再返回失效条目：{list}"
    );
}

#[tokio::test]
async fn timeline_export_composites_overlay_track() {
    if std::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_err()
    {
        return;
    }
    let (router, _) = app();
    let project = create_project(&router, "export-overlay").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let base = upload_png(&router, &project_id, "base.png", PNG_1X1).await;
    let overlay = upload_png(&router, &project_id, "overlay.png", PNG_2X2_RED).await;

    let doc = json!({
        "fps": 10,
        "width": 64,
        "height": 64,
        "tracks": [
            {
                "id": "v1",
                "kind": "video",
                "clips": [{
                    "id": "base",
                    "asset_id": base,
                    "start_ms": 0,
                    "duration_ms": 400,
                    "label": "base"
                }]
            },
            {
                "id": "v2",
                "kind": "video",
                "clips": [{
                    "id": "pip",
                    "asset_id": overlay,
                    "start_ms": 100,
                    "duration_ms": 200,
                    "label": "pip",
                    "transform": {
                        "x": 0.5,
                        "y": -0.5,
                        "scale": 0.4,
                        "opacity": 0.8
                    }
                }]
            }
        ]
    });
    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/projects/{project_id}/timeline"),
            json!({"doc": doc, "expected_revision": 0}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/projects/{project_id}/export-check")))
        .await
        .unwrap();
    let body = json_body(resp).await;
    assert_eq!(body["data"]["timeline"]["video_clips"], 1);
    assert_eq!(body["data"]["timeline"]["overlay_clips"], 1);
    assert_eq!(body["data"]["timeline"]["duration_ms"], 400);

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/projects/{project_id}/exports"),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let export = json_body(resp).await["data"].clone();
    let export_id = export["id"].as_str().unwrap();
    assert!(export["size_bytes"].as_u64().unwrap() > 100);
    assert!(
        export["file_path"]
            .as_str()
            .is_some_and(|path| Path::new(path).is_file()),
        "MP4 导出应返回绝对文件路径：{export}"
    );

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/exports/{export_id}/file")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(bytes.len() > 100);
}

async fn exportable_project(router: &Router, name: &str) -> String {
    let project = create_project(router, name).await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let asset = upload_png(router, &project_id, "shot.png", PNG_1X1).await;
    let doc = json!({
        "fps": 10,
        "width": 64,
        "height": 64,
        "tracks": [{
            "id": "v1",
            "kind": "video",
            "clips": [{
                "id": "c1",
                "asset_id": asset,
                "start_ms": 0,
                "duration_ms": 300,
                "label": "shot"
            }]
        }]
    });
    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/projects/{project_id}/timeline"),
            json!({"doc": doc, "expected_revision": 0}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    project_id
}

#[tokio::test]
async fn batch_export_continues_after_one_project_fails() {
    if !ffmpeg_available() {
        return;
    }
    let (router, _) = app();
    let first = exportable_project(&router, "batch-1").await;
    let second = exportable_project(&router, "batch-2").await;
    let empty = create_project(&router, "batch-empty").await["id"]
        .as_str()
        .unwrap()
        .to_string();

    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/exports/batch",
            json!({"project_ids": [first, empty, second]}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["ok_count"], 2);
    assert_eq!(body["data"]["failed_count"], 1);
    let items = body["data"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0]["project_id"], first.as_str());
    assert_eq!(items[0]["ok"], true);
    assert_eq!(items[2]["project_id"], second.as_str());
    assert_eq!(items[2]["ok"], true);
    assert_eq!(items[1]["project_id"], empty.as_str());
    assert_eq!(items[1]["ok"], false);
    assert!(items[1]["export"].is_null());
    assert!(items[1]["error"]
        .as_str()
        .unwrap()
        .contains("时间轴还没有保存"));

    let export_id = items[0]["export"]["id"].as_str().unwrap();
    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/exports/{export_id}/file")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()[header::CONTENT_TYPE].to_str().unwrap(),
        "video/mp4"
    );
}

#[tokio::test]
async fn export_check_warns_when_export_directory_exceeds_five_gb() {
    let (router, state) = app();
    let project = create_project(&router, "export-dir-large").await;
    let project_id = project["id"].as_str().unwrap();
    let export_dir = state
        .exports
        .export_directory()
        .expect("local export directory");
    std::fs::create_dir_all(&export_dir).unwrap();
    let sparse = Path::new(&export_dir).join("oversized.bin");
    std::fs::File::create(&sparse)
        .unwrap()
        .set_len(sdw_app::export::EXPORT_DIR_WARN_BYTES + 1)
        .unwrap();

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/projects/{project_id}/export-check")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    let data = &body["data"];
    assert_eq!(
        Path::new(data["export_dir"].as_str().unwrap()),
        Path::new(&export_dir)
    );
    assert!(data["export_total_bytes"].as_u64().unwrap() > sdw_app::export::EXPORT_DIR_WARN_BYTES);
    assert!(data["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["code"] == "export_dir_large"));

    let _ = std::fs::remove_file(sparse);
}

#[tokio::test]
async fn batch_export_validates_input() {
    let (router, _) = app();
    let project = create_project(&router, "batch-check").await;
    let id = project["id"].as_str().unwrap().to_string();

    let cases = vec![
        json!({"project_ids": []}),
        json!({"project_ids": [id.clone(), id.clone()]}),
        json!({"project_ids": (0..21)
            .map(|_| "0190f000-0000-7000-8000-000000000000")
            .collect::<Vec<_>>()}),
    ];
    for case in cases {
        let resp = router
            .clone()
            .oneshot(post_json("/api/v1/exports/batch", case.clone()))
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "case={case}"
        );
    }
}

#[tokio::test]
async fn export_check_reports_blockers_and_warnings() {
    let (router, state) = app();
    let project = create_project(&router, "export-check").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let check_url = format!("/api/v1/projects/{project_id}/export-check");

    // 还没保存时间轴。
    let resp = router.clone().oneshot(get(&check_url)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["ok"], false);
    assert!(body["data"]["timeline"].is_null());
    assert!(body["data"]["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["code"] == "no_timeline"));

    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename=shot.png"),
            PNG_1X1,
        ))
        .await
        .unwrap();
    let asset = json_body(resp).await["data"].clone();
    let asset_id = asset["id"].as_str().unwrap().to_string();
    let rel_path = asset["rel_path"].as_str().unwrap().to_string();

    let doc = json!({
        "fps": 10,
        "width": 64,
        "height": 64,
        "tracks": [{
            "id": "v1",
            "kind": "video",
            "clips": [{
                "id": "c1",
                "asset_id": asset_id,
                "start_ms": 0,
                "duration_ms": 300,
                "label": "shot"
            }]
        }]
    });
    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/projects/{project_id}/timeline"),
            json!({"doc": doc, "expected_revision": 0}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let ffmpeg = std::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok();
    let resp = router.clone().oneshot(get(&check_url)).await.unwrap();
    let body = json_body(resp).await;
    let data = &body["data"];
    assert_eq!(data["ffmpeg"], ffmpeg);
    if ffmpeg {
        assert_eq!(data["ok"], true, "{data}");
    }
    assert_eq!(data["timeline"]["video_clips"], 1);
    assert_eq!(data["timeline"]["overlay_clips"], 0);
    assert_eq!(data["timeline"]["duration_ms"], 300);
    let warning_codes: Vec<&str> = data["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["code"].as_str())
        .collect();
    assert!(warning_codes.contains(&"stills_on_video_track"));
    assert!(warning_codes.contains(&"unreviewed_assets"));
    assert_eq!(data["unreviewed"].as_array().unwrap().len(), 1);

    // 审阅通过后不再提示未审阅。
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{asset_id}/review"),
            json!({"action": "approve"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let resp = router.clone().oneshot(get(&check_url)).await.unwrap();
    let body = json_body(resp).await;
    assert!(body["data"]["unreviewed"].as_array().unwrap().is_empty());

    // 素材文件被删掉 → blocker。
    std::fs::remove_file(state.home.join(&rel_path)).unwrap();
    let resp = router.clone().oneshot(get(&check_url)).await.unwrap();
    let body = json_body(resp).await;
    assert_eq!(body["data"]["ok"], false);
    assert!(body["data"]["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["code"] == "asset_file_missing"));
}

#[tokio::test]
async fn export_check_flags_bad_canvas_and_wrong_kind() {
    let (router, _) = app();
    let project = create_project(&router, "export-check-bad").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename=voice.wav"),
            &wav_silence(100),
        ))
        .await
        .unwrap();
    let audio_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let doc = json!({
        "fps": 10,
        "width": 63,
        "height": 64,
        "tracks": [{
            "id": "v1",
            "kind": "video",
            "clips": [{
                "id": "c1",
                "asset_id": audio_id,
                "start_ms": 0,
                "duration_ms": 300,
                "label": "voice"
            }]
        }]
    });
    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/projects/{project_id}/timeline"),
            json!({"doc": doc, "expected_revision": 0}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/projects/{project_id}/export-check")))
        .await
        .unwrap();
    let body = json_body(resp).await;
    assert_eq!(body["data"]["ok"], false);
    let codes: Vec<&str> = body["data"]["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["code"].as_str())
        .collect();
    assert!(codes.contains(&"canvas_not_even"));
    assert!(codes.contains(&"asset_kind_unsupported"));
}

#[tokio::test]
async fn overlay_transform_bad_values_are_rejected() {
    let (router, _) = app();
    let project = create_project(&router, "export-overlay-bad").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let base = upload_png(&router, &project_id, "base.png", PNG_1X1).await;
    let mut doc = json!({
        "fps": 10,
        "width": 64,
        "height": 64,
        "tracks": [
            {"id": "v1", "kind": "video", "clips": [{
                "id": "base", "asset_id": base, "start_ms": 0,
                "duration_ms": 400, "label": "base"
            }]},
            {"id": "v2", "kind": "video", "clips": [{
                "id": "pip", "asset_id": base, "start_ms": 100,
                "duration_ms": 200, "label": "pip",
                "transform": {"x": 0, "y": 0, "scale": 0.5, "opacity": 1}
            }]}
        ]
    });
    for bad in [
        json!({"x": 2.0, "y": 0, "scale": 0.5, "opacity": 1}),
        json!({"x": 0, "y": 0, "scale": 0, "opacity": 1}),
        json!({"x": 0, "y": 0, "scale": 1.5, "opacity": 1}),
        json!({"x": 0, "y": 0, "scale": 0.5, "opacity": 2}),
    ] {
        doc["tracks"][1]["clips"][0]["transform"] = bad;
        let resp = router
            .clone()
            .oneshot(put_json(
                &format!("/api/v1/projects/{project_id}/timeline"),
                json!({"doc": doc.clone(), "expected_revision": 0}),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
}

fn wav_silence(ms: u32) -> Vec<u8> {
    let rate = 44_100u32;
    let samples = rate as usize * ms as usize / 1000;
    let data_len = (samples * 2) as u32;
    let mut out = Vec::new();
    out.extend(b"RIFF");
    out.extend(&(36 + data_len).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(&16u32.to_le_bytes());
    out.extend(&1u16.to_le_bytes());
    out.extend(&1u16.to_le_bytes());
    out.extend(&rate.to_le_bytes());
    out.extend(&(rate * 2).to_le_bytes());
    out.extend(&2u16.to_le_bytes());
    out.extend(&16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(&data_len.to_le_bytes());
    out.extend(vec![0u8; data_len as usize]);
    out
}

#[tokio::test]
async fn timeline_export_handles_transition_and_audio_track() {
    if std::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_err()
    {
        return;
    }
    let (router, _) = app();
    let project = create_project(&router, "export-av").await;
    let project_id = project["id"].as_str().unwrap();
    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename=shot.png"),
            PNG_1X1,
        ))
        .await
        .unwrap();
    let image_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let wav = wav_silence(400);
    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename=voice.wav"),
            &wav,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let audio_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let doc = json!({
        "fps": 10,
        "width": 64,
        "height": 36,
        "tracks": [
            {
                "id": "v1",
                "kind": "video",
                "clips": [
                    {"id": "c1", "asset_id": image_id, "start_ms": 0, "duration_ms": 300},
                    {
                        "id": "c2",
                        "asset_id": image_id,
                        "start_ms": 300,
                        "duration_ms": 300,
                        "transition": {"kind": "fade", "duration_ms": 100}
                    }
                ]
            },
            {
                "id": "a1",
                "kind": "audio",
                "clips": [
                    {"id": "a1c1", "asset_id": audio_id, "start_ms": 0, "duration_ms": 400}
                ]
            },
            {
                "id": "t1",
                "kind": "text",
                "clips": [
                    {"id": "t1c1", "start_ms": 0, "duration_ms": 200, "text": ""}
                ]
            }
        ]
    });
    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/projects/{project_id}/timeline"),
            json!({"doc": doc, "expected_revision": 0}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/projects/{project_id}/exports"),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let export = json_body(resp).await["data"].clone();
    assert!(export["size_bytes"].as_u64().unwrap() > 0);
}

#[tokio::test]
async fn workflow_crud_run_matrix_and_revision_guard() {
    let (state, _addr) = text_mock_state().await;
    let router = sdwd::http::router(state.clone());
    let project = create_project(&router, "workflow").await;
    let project_id = project["id"].as_str().unwrap().to_string();

    let doc = json!({
        "nodes": [
            {"id": "n1", "kind": "text", "prompt": "角色：{{input.topic}}"},
            {
                "id": "n2",
                "kind": "text",
                "prompt": "续写 {{n1.text}}",
                "depends_on": ["n1"],
                "when": "{{n1.text}} contains from-mock"
            },
            {
                "id": "n3",
                "kind": "text",
                "prompt": "画 {{style}}",
                "depends_on": ["n1"],
                "matrix": {"style": ["水彩", "油画"]}
            }
        ]
    });
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/projects/{project_id}/workflows"),
            json!({"name": "每日分镜", "doc": doc}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let workflow = json_body(resp).await["data"].clone();
    assert_eq!(workflow["revision"], 1);
    let workflow_id = workflow["id"].as_str().unwrap().to_string();

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/projects/{project_id}/workflows")))
        .await
        .unwrap();
    assert_eq!(json_body(resp).await["data"].as_array().unwrap().len(), 1);

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/workflows/{workflow_id}/runs"),
            json!({"input": {"topic": "猫"}}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::ACCEPTED);
    let run_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let run = wait_workflow_run(&router, &run_id).await;
    assert_eq!(run["state"], "succeeded", "{run}");
    assert_eq!(run["output"]["nodes"]["n1"]["text"], "from-mock");
    assert_eq!(run["output"]["nodes"]["n2"]["text"], "from-mock");
    assert_eq!(run["output"]["nodes"]["n3"]["count"], 2);
    assert_eq!(
        run["output"]["nodes"]["n3"]["outputs"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // 列表能拿到运行记录。
    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/workflows/{workflow_id}/runs")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(json_body(resp).await["data"].as_array().unwrap().len(), 1);

    // revision 冲突返回 409。
    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/workflows/{workflow_id}"),
            json!({"expected_revision": 1, "name": "改名"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/workflows/{workflow_id}"),
            json!({"expected_revision": 1, "name": "旧名"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);

    let resp = router
        .clone()
        .oneshot(delete(&format!("/api/v1/workflows/{workflow_id}")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/workflows/{workflow_id}")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

async fn wait_workflow_run(router: &Router, run_id: &str) -> serde_json::Value {
    for _ in 0..200 {
        let resp = router
            .clone()
            .oneshot(get(&format!("/api/v1/workflow-runs/{run_id}")))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let run = json_body(resp).await["data"].clone();
        if run["state"] == "succeeded" || run["state"] == "failed" {
            return run;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("workflow run did not finish");
}

#[tokio::test]
async fn style_assets_status_reports_pack_and_bundled_frame_stays_available() {
    let (router, _) = app();
    let resp = router
        .clone()
        .oneshot(get("/api/v1/style-assets"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await["data"].clone();
    assert_eq!(body["enabled"], true);
    let pack = &body["packs"][0];
    assert_eq!(pack["id"], "drawai-style-frames");
    assert_eq!(pack["sha256"].as_str().unwrap().len(), 64);
    assert_eq!(pack["installed"], false);
    assert_eq!(pack["ready"], false);
    assert!(pack["bytes"].as_u64().unwrap() > 0);

    // 外部参考包未安装时，随包真实首帧仍可直接展示；未知包仍拒绝安装。
    let resp = router
        .clone()
        .oneshot(get("/api/v1/styles/flat-vector/frame"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers().get(header::CONTENT_TYPE).unwrap(),
        "image/jpeg"
    );
    let resp = router
        .clone()
        .oneshot(post_json("/api/v1/style-assets/nope/install", json!({})))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    // 风格卡列表使用随包首帧，外部参考包安装状态单独汇报。
    let resp = router
        .oneshot(get("/api/v1/styles/flat-vector"))
        .await
        .unwrap();
    assert_eq!(json_body(resp).await["data"]["has_frame"], true);
}

#[tokio::test]
async fn comfy_workflow_catalog_lists_and_reads_v1_workflows() {
    let (router, _) = app();
    let resp = router
        .clone()
        .oneshot(get("/api/v1/comfy/workflows"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    let workflows = body["data"]["workflows"].as_array().unwrap();
    assert!(workflows.len() >= 15, "{workflows:?}");
    assert!(workflows.iter().any(|item| item["id"] == "sd15_t2i"));

    let resp = router
        .clone()
        .oneshot(get("/api/v1/comfy/workflows/sd15_t2i"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["id"], "sd15_t2i");
    assert!(body["data"]["workflow"].is_object());
    assert!(body["data"]["workflow"]["3"].is_object());

    let resp = router
        .oneshot(get("/api/v1/comfy/workflows/nope"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn workflow_export_and_import_bundle() {
    let (router, _) = app();
    let project = create_project(&router, "workflow-io").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let doc = json!({
        "nodes": [{
            "id": "n1",
            "kind": "text",
            "prompt": "写一段 {{input.topic}} 的分镜"
        }]
    });
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/projects/{project_id}/workflows"),
            json!({"name": "雨夜分镜", "doc": doc}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let workflow_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    // 导出：字段完整 + 下载头。
    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/workflows/{workflow_id}/export")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp.headers()[header::CONTENT_DISPOSITION]
        .to_str()
        .unwrap()
        .contains(".sdwflow.json"));
    let bundle = json_body(resp).await;
    assert_eq!(bundle["schema_version"], 1);
    assert_eq!(bundle["name"], "雨夜分镜");
    assert_eq!(bundle["source"]["workflow_id"], workflow_id.as_str());
    assert_eq!(bundle["doc"]["nodes"][0]["id"], "n1");

    // 原样导入 → 同名跳过。
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/projects/{project_id}/workflows/import"),
            bundle.clone(),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert!(body["data"]["imported"].as_array().unwrap().is_empty());
    assert_eq!(body["data"]["skipped"][0]["error"], "已存在同名工作流");

    // 改名后导入 → 新建一条。
    let mut renamed = bundle.clone();
    renamed["name"] = json!("雨夜分镜（导入）");
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/projects/{project_id}/workflows/import"),
            renamed,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["imported"].as_array().unwrap().len(), 1);
    assert_eq!(body["data"]["imported"][0]["name"], "雨夜分镜（导入）");
    assert_eq!(body["data"]["imported"][0]["doc"]["nodes"][0]["id"], "n1");

    // 批量 items：一条合法、一条非法 → 201 + 单项 skipped。
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/projects/{project_id}/workflows/import"),
            json!({
                "source_ref": "test",
                "items": [
                    {"name": "批量一", "doc": doc},
                    {"name": "坏工作流", "doc": {"nodes": [{"id": "n1", "kind": "text", "prompt": "x"}, {"id": "n1", "kind": "text", "prompt": "y"}]}}
                ]
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["imported"].as_array().unwrap().len(), 1);
    assert_eq!(body["data"]["skipped"].as_array().unwrap().len(), 1);
    assert_eq!(body["data"]["skipped"][0]["name"], "坏工作流");
    assert_eq!(body["data"]["source_ref"], "test");

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/projects/{project_id}/workflows")))
        .await
        .unwrap();
    let list = json_body(resp).await;
    assert_eq!(list["data"].as_array().unwrap().len(), 3);

    // 工程不存在 → 404。
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/projects/0190f000-0000-7000-8000-000000000000/workflows/import",
            json!({"name": "x", "doc": doc}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    // 空批次 → 422；版本不支持 → 422；超过 50 条 → 422。
    for body in [
        json!({"items": []}),
        json!({"schema_version": 2, "name": "x", "doc": doc}),
        json!({"items": (0..51).map(|i| json!({"name": format!("w{i}"), "doc": doc})).collect::<Vec<_>>()}),
    ] {
        let resp = router
            .clone()
            .oneshot(post_json(
                &format!("/api/v1/projects/{project_id}/workflows/import"),
                body.clone(),
            ))
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "body={body}"
        );
    }
}

#[tokio::test]
async fn workflow_run_cancel_and_retry() {
    let (state, _addr) = text_mock_state().await;
    let router = sdwd::http::router(state.clone());
    let project = create_project(&router, "workflow-cancel").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/projects/{project_id}/workflows"),
            json!({
                "name": "取消测试",
                "doc": {"nodes": [{"id": "n1", "kind": "text", "prompt": "写"}]}
            }),
        ))
        .await
        .unwrap();
    let workflow_id: sdw_domain::ids::WorkflowId = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // 不启动后台执行，直接取消排队中的运行。
    let run = state.workflows.start_run(workflow_id, json!({})).unwrap();
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/workflow-runs/{}/cancel", run.id),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(json_body(resp).await["data"]["state"], "cancelled");
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/workflow-runs/{}/retry", run.id),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/workflow-runs/{}/cancel", run.id),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);

    // 没有模型时运行会失败；失败后可以按原快照重试。
    let (router, state) = app();
    state
        .config
        .set(
            "models",
            "text",
            ConfigScope::Global,
            None,
            json!({"enabled": false}),
        )
        .unwrap();
    let project = create_project(&router, "workflow-retry").await;
    let project_id = project["id"].as_str().unwrap();
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/projects/{project_id}/workflows"),
            json!({
                "name": "重试测试",
                "doc": {"nodes": [{"id": "n1", "kind": "text", "prompt": "写"}]}
            }),
        ))
        .await
        .unwrap();
    let workflow_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/workflows/{workflow_id}/runs"),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::ACCEPTED);
    let first = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let failed = wait_workflow_run(&router, &first).await;
    assert_eq!(failed["state"], "failed");

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/workflow-runs/{first}/retry"),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::ACCEPTED);
    let retried = json_body(resp).await["data"].clone();
    assert_ne!(retried["id"], first);
    let again = wait_workflow_run(&router, retried["id"].as_str().unwrap()).await;
    assert_eq!(again["state"], "failed");
}

#[tokio::test]
async fn workflow_validation_errors_are_422() {
    let (router, _) = app();
    let project = create_project(&router, "workflow-bad").await;
    let project_id = project["id"].as_str().unwrap();
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/projects/{project_id}/workflows"),
            json!({
                "name": "循环",
                "doc": {"nodes": [
                    {"id": "a", "kind": "text", "prompt": "a", "depends_on": ["b"]},
                    {"id": "b", "kind": "text", "prompt": "b", "depends_on": ["a"]}
                ]}
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn every_contract_route_is_registered() {
    let (router, _) = app();
    let placeholder = "0190f000-0000-7000-8000-000000000000";

    for route in sdw_contract::routes::inventory() {
        let path = route
            .path
            .split('/')
            .map(|segment| {
                if segment.starts_with(':') {
                    placeholder
                } else {
                    segment
                }
            })
            .collect::<Vec<_>>()
            .join("/");

        // 路径存在：已知路径对 OPTIONS 返回 405，未知路径才是 404。
        let resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::OPTIONS)
                    .uri(&path)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_ne!(
            resp.status(),
            StatusCode::NOT_FOUND,
            "契约路径没有注册: {}",
            route.path
        );

        // 方法存在：方法不匹配会返回 405；业务错误（404/422/415）都可以接受。
        let method = Method::from_bytes(route.method.as_bytes()).unwrap();
        let resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(&path)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_ne!(
            resp.status(),
            StatusCode::METHOD_NOT_ALLOWED,
            "契约方法没有注册: {} {}",
            route.method,
            route.path
        );
    }
}

#[tokio::test]
async fn events_stream_sends_hello_then_invalidate() {
    let (router, state) = app();
    let resp = router.oneshot(get("/api/v1/events")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("text/event-stream"));

    let mut stream = resp.into_body().into_data_stream();
    let first = tokio::time::timeout(std::time::Duration::from_secs(2), stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let first = String::from_utf8_lossy(&first);
    assert!(first.contains("\"type\":\"hello\""), "{first}");

    state
        .projects
        .create(sdw_app::project::NewProject {
            name: "sse".into(),
            root_path: "/tmp/sse".into(),
        })
        .unwrap();

    let next = tokio::time::timeout(std::time::Duration::from_secs(2), stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let next = String::from_utf8_lossy(&next);
    assert!(next.contains("\"type\":\"invalidate\""), "{next}");
    assert!(next.contains("\"topic\":\"projects\""), "{next}");
}

#[tokio::test]
async fn provider_status_lists_roles_and_masks_keys() {
    let (router, _) = app();
    for (name, value) in [
        (
            "text",
            json!({
                "enabled": false,
                "provider": "openai_compatible",
                "base_url": "http://127.0.0.1:8080/v1",
                "model": "local-text",
                "api_key_env": "SDW_TEXT_KEY",
                "timeout_secs": 60
            }),
        ),
        (
            "video",
            json!({
                "enabled": false,
                "provider": "comfyui",
                "base_url": "http://127.0.0.1:8188",
                "model": "local-video",
                "workflow_ref": "sd15_t2i"
            }),
        ),
    ] {
        let resp = router
            .clone()
            .oneshot(put_json(
                &format!("/api/v1/config/models/{name}?scope=global"),
                json!({ "value": value }),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
    }
    let resp = router
        .clone()
        .oneshot(get("/api/v1/providers/status"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await["data"].clone();
    let providers = body["providers"].as_array().unwrap();
    assert_eq!(providers.len(), 7);
    let text = providers
        .iter()
        .find(|item| item["role"] == "text")
        .unwrap();
    assert_eq!(text["provider"], "openai_compatible");
    assert_eq!(text["key_env"], "SDW_TEXT_KEY");
    assert_eq!(text["local"], true);
    assert_eq!(text["enabled"], false);
    // 没设置环境变量时不回显 hint；设置了也只允许打码前缀。
    if text["key_present"] == true {
        let hint = text["key_hint"].as_str().unwrap();
        assert!(hint.ends_with("****"), "{hint}");
    } else {
        assert!(text["key_hint"].is_null());
    }
    let video = providers
        .iter()
        .find(|item| item["role"] == "video")
        .unwrap();
    assert_eq!(video["provider"], "comfyui");
    assert_eq!(video["workflow_ready"], true);
    // 只有显式配置了 loopback base_url 的两个角色算本地。
    assert_eq!(body["local_count"], 2);
    assert_eq!(body["cloud_count"], 5);
}

#[tokio::test]
async fn provider_status_auto_enables_configured_model_without_enabled_flag() {
    let (router, _) = app();
    let resp = router
        .clone()
        .oneshot(put_json(
            "/api/v1/config/models/image?scope=global",
            json!({
                "value": {
                    "provider": "openai_compatible",
                    "base_url": "http://127.0.0.1:9099/v1",
                    "model": "local-image"
                }
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = router
        .clone()
        .oneshot(get("/api/v1/providers/status"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await["data"].clone();
    let image = body["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["role"] == "image")
        .unwrap();
    assert_eq!(image["enabled"], true);
    assert_eq!(image["provider"], "openai_compatible");
    assert_eq!(image["base_url"], "http://127.0.0.1:9099/v1");
    assert_eq!(image["model"], "local-image");
}

#[tokio::test]
async fn provider_catalog_auto_loads_cached_models_and_types() {
    let (router, state) = app();
    let path = sdw_adapters::provider_catalog::provider_model_cache_path(&state.home);
    let now = sdw_domain::time::now_ms();
    let mut cache = sdw_adapters::provider_catalog::ProviderModelCache::default();
    cache.providers.insert(
        "bailian".into(),
        sdw_adapters::provider_catalog::CachedProviderModels {
            provider: "bailian".into(),
            name: "阿里百炼".into(),
            base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1".into(),
            key_env: "DASHSCOPE_API_KEY".into(),
            models: vec![sdw_adapters::provider_catalog::DiscoveredModel {
                id: "qwen-vl-max".into(),
                model_type: "vision".into(),
                call_method: "chat_completions".into(),
                confidence: 93,
                reason: "模型名/元数据表明支持图像理解，可走 Chat Completions".into(),
                capabilities: vec!["text".into(), "vision".into()],
                input_modalities: vec![
                    sdw_app::ports::ModelModality::Text,
                    sdw_app::ports::ModelModality::Image,
                ],
                output_modalities: vec![sdw_app::ports::ModelModality::Text],
                capability_edges: vec!["text->text".into(), "image->text".into()],
                needs_review: false,
                source: "remote".into(),
            }],
            error: None,
            fetched_at: now,
            last_attempt_at: now,
        },
    );
    sdw_adapters::provider_catalog::save_provider_model_cache(&path, &cache).unwrap();
    assert!(state.model_availability.record_failure(
        "bailian",
        Some("https://dashscope.aliyuncs.com/compatible-mode/v1"),
        "qwen-vl-max",
        "ModelNotOpen",
    ));

    let resp = router
        .oneshot(get("/api/v1/providers/catalog"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await["data"].clone();
    let providers = body["providers"].as_array().unwrap();
    assert_eq!(providers.len(), 4);
    let bailian = providers
        .iter()
        .find(|item| item["id"] == "bailian")
        .unwrap();
    assert_eq!(bailian["models_from_cache"], true);
    assert_eq!(bailian["models_fetched_at"], now);
    let model = &bailian["models"][0];
    assert_eq!(model["id"], "qwen-vl-max");
    assert_eq!(model["model_type"], "vision");
    assert_eq!(model["call_method"], "chat_completions");
    assert_eq!(model["capabilities"], json!(["text", "vision"]));
    assert_eq!(model["available"], false);
    assert_eq!(model["availability_reason"], "ModelNotOpen");
    assert!(model["availability_checked_at"].as_i64().is_some());
}

#[tokio::test]
async fn sync_snapshot_reports_events_counts_and_active_jobs() {
    let (router, _) = app();
    let project = create_project(&router, "snapshot").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename=snap.png"),
            PNG_1X1,
        ))
        .await
        .unwrap();
    let asset_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/jobs",
            json!({"project_id": project_id, "kind": "text", "input": {"prompt": "a"}}),
        ))
        .await
        .unwrap();
    let job_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let resp = router
        .clone()
        .oneshot(get("/api/v1/sync/snapshot"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await["data"].clone();
    assert!(!body["epoch"].as_str().unwrap().is_empty());
    assert!(body["seq"].as_u64().is_some());
    assert_eq!(body["server"]["schema_version"], sdw_store::SCHEMA_VERSION);
    assert_eq!(body["counts"]["projects"], 1);
    assert_eq!(body["counts"]["assets"], 1);
    assert_eq!(body["counts"]["jobs"]["queued"], 1);
    assert_eq!(body["counts"]["jobs"]["total"], 1);
    assert_eq!(body["counts"]["pending_costs"], 0);
    assert_eq!(body["counts"]["pending_tool_approvals"], 0);
    let active = body["active_jobs"].as_array().unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0]["id"], job_id.as_str());
    assert_eq!(active[0]["project_id"], project_id.as_str());
    assert_eq!(active[0]["state"], "queued");

    // 回收站里的素材不计入 assets。
    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/assets/{asset_id}/trash"),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let resp = router
        .clone()
        .oneshot(get("/api/v1/sync/snapshot"))
        .await
        .unwrap();
    assert_eq!(json_body(resp).await["data"]["counts"]["assets"], 0);
}

#[tokio::test]
async fn events_replay_since_and_filter_by_project() {
    let (router, state) = app();
    state.events.publish(EventTopic::Assets, Some("p1".into()));
    state.events.publish(EventTopic::Jobs, Some("p2".into()));
    state
        .events
        .publish(EventTopic::Timeline, Some("p1".into()));

    // since=1 → hello + 回放 seq 2/3（只保留 p1 的那条之外都按工程过滤）。
    let resp = router
        .clone()
        .oneshot(get("/api/v1/events?since=1&project_id=p1"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let mut stream = resp.into_body().into_data_stream();
    let mut frames = Vec::new();
    while frames.len() < 2 {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(2), stream.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        frames.push(String::from_utf8_lossy(&frame).to_string());
    }
    assert!(frames[0].contains("\"type\":\"hello\""), "{}", frames[0]);
    assert!(
        frames[1].contains("\"type\":\"invalidate\""),
        "{}",
        frames[1]
    );
    assert!(frames[1].contains("\"seq\":3"), "{}", frames[1]);
    assert!(frames[1].contains("\"project_id\":\"p1\""), "{}", frames[1]);

    // Last-Event-ID 等价于 since；已是最新时只发 hello。
    let mut request = get("/api/v1/events");
    request
        .headers_mut()
        .insert("last-event-id", header::HeaderValue::from_static("3"));
    let resp = router.clone().oneshot(request).await.unwrap();
    let mut stream = resp.into_body().into_data_stream();
    let frame = tokio::time::timeout(std::time::Duration::from_secs(2), stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let frame = String::from_utf8_lossy(&frame);
    assert!(frame.contains("\"type\":\"hello\""), "{frame}");
}

#[tokio::test]
async fn sources_list_marks_unverified_and_never_ranks() {
    let (router, _) = app();
    let resp = router
        .clone()
        .oneshot(get("/api/v1/sources"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    let sites = body["data"]["sites"].as_array().unwrap();
    assert!(sites.len() >= 10);
    // 没有 v2 bench，所有站点都必须标未实测，且不进排名。
    assert!(sites.iter().all(|site| site["unverified"] == true));
    assert!(sites.iter().all(|site| site["rank"].is_null()));
    assert!(sites.iter().all(|site| site["score"].is_null()));
    assert_eq!(body["data"]["ranked_count"], 0);
    assert_eq!(body["data"]["unverified_count"], sites.len());

    let pexels = sites.iter().find(|site| site["id"] == "pexels").unwrap();
    assert_eq!(pexels["auth_env"], "PEXELS_API_KEY");
    assert_eq!(pexels["commercial_ok"], true);
    assert_eq!(pexels["access"], "api");
    // 只暴露环境变量名，不回显 key 值。
    assert!(!pexels.to_string().contains("sk-"));

    let resp = router
        .clone()
        .oneshot(get("/api/v1/sources/pexels"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(json_body(resp).await["data"]["id"], "pexels");

    let resp = router
        .oneshot(get("/api/v1/sources/not-a-site"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn source_search_validates_and_reports_unmapped() {
    let (router, _) = app();

    let resp = router
        .clone()
        .oneshot(post_json("/api/v1/sources/search", json!({"q": "   "})))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/sources/search",
            json!({"q": "海边日落"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert!(body["data"]["results"].as_array().unwrap().is_empty());
    let sites = body["data"]["sites"].as_array().unwrap();
    assert!(!sites.is_empty());
    assert!(sites.iter().all(|site| site["status"] == "unmapped"));

    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/sources/search",
            json!({"q": "sea", "site": "coverr"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["sites"][0]["site"], "coverr");
    assert_eq!(body["data"]["sites"][0]["status"], "unsupported");

    let resp = router
        .oneshot(post_json(
            "/api/v1/sources/search",
            json!({"q": "sea", "site": "not-a-site"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn source_import_validates_site_kind_project_and_ssrf() {
    let (router, _) = app();
    let project = create_project(&router, "import").await;
    let project_id = project["id"].as_str().unwrap().to_string();

    let hit = json!({
        "site": "pexels",
        "id": "42",
        "title": "Sunset",
        "kind": "image",
        "page_url": "https://example.com/p/42",
        "download_url": "http://127.0.0.1/secret.png",
        "preview_url": null,
        "license": "Pexels License",
        "author": "Jane",
        "width": 640,
        "height": 480,
        "commercial_ok": true
    });

    // 未知站点 / 站点不支持的类型，都在下载前拒绝。
    for (site, kind) in [("nope", "image"), ("pexels", "audio")] {
        let mut bad = hit.clone();
        bad["site"] = json!(site);
        bad["kind"] = json!(kind);
        let resp = router
            .clone()
            .oneshot(post_json(
                "/api/v1/sources/import",
                json!({"project_id": project_id, "hit": bad}),
            ))
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "{site}/{kind}"
        );
    }

    // 不存在的工程：下载前 404。
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/sources/import",
            json!({
                "project_id": "0190f000-0000-7000-8000-000000000099",
                "hit": hit
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    // 回环地址被 SSRF 校验拒绝（503），不会真的发请求。
    let resp = router
        .oneshot(post_json(
            "/api/v1/sources/import",
            json!({"project_id": project_id, "hit": hit}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = json_body(resp).await;
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("公网"),
        "body={body}"
    );
}

async fn upload_png(router: &Router, project_id: &str, filename: &str, bytes: &[u8]) -> String {
    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename={filename}"),
            bytes,
        ))
        .await
        .unwrap();
    assert!(resp.status().is_success());
    json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string()
}

fn ffmpeg_available() -> bool {
    std::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok()
}

#[tokio::test]
async fn blockout_frame_upload_generates_system_labels() {
    let (router, _) = app();
    let project = create_project(&router, "blockout-frame").await;
    let project_id = project["id"].as_str().unwrap();
    let uri = format!(
        "/api/v1/projects/{project_id}/blockout/frames\
         ?filename=frame-1.png&mode=keys&channel=depth&revision=2&index=1&time_ms=1250"
    );
    let resp = router
        .clone()
        .oneshot(post_bytes(&uri, PNG_1X1))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let asset_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/assets/{asset_id}/labels")))
        .await
        .unwrap();
    let body = json_body(resp).await;
    let labels = body["data"].as_array().unwrap();
    let has = |key: &str, value: &str| {
        labels
            .iter()
            .any(|label| label["key"] == key && label["value"] == value)
    };
    assert!(has("origin", "blockout"));
    assert!(has("blockout_channel", "depth"));
    assert!(has("blockout_revision", "2"));
    assert!(has("blockout_anim", "key"));
    assert!(has("blockout_key_index", "1"));
    assert!(has("blockout_time_ms", "1250"));
    assert!(labels.iter().all(|label| label["source"] != "user"));

    let resp = router
        .oneshot(post_bytes(
            &format!(
                "/api/v1/projects/{project_id}/blockout/frames\
                 ?filename=bad.png&mode=unsupported"
            ),
            PNG_2X2_RED,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn blockout_sequence_video_composes_frames_into_video_asset() {
    if !ffmpeg_available() {
        return;
    }
    let (router, _) = app();
    let project = create_project(&router, "blockout-video").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let first = upload_png(&router, &project_id, "f0.png", PNG_1X1).await;
    let second = upload_png(&router, &project_id, "f1.png", PNG_2X2_RED).await;
    let url = format!("/api/v1/projects/{project_id}/blockout/video");

    let resp = router
        .clone()
        .oneshot(post_json(
            &url,
            json!({
                "frame_asset_ids": [first, second],
                "fps": 12,
                "width": 64,
                "height": 64,
                "channel": "rgb",
                "revision": 3
            }),
        ))
        .await
        .unwrap();
    let status = resp.status();
    let body = json_body(resp).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["data"]["asset"]["kind"], "video");
    assert_eq!(body["data"]["frames"], 2);
    assert_eq!(body["data"]["fps"], 12);
    assert_eq!(body["data"]["duration_ms"], 166);
    assert_eq!(body["data"]["deduplicated"], false);
    let video_id = body["data"]["asset"]["id"].as_str().unwrap().to_string();
    assert!(body["data"]["asset"]["rel_path"]
        .as_str()
        .unwrap()
        .ends_with(".mp4"));

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/assets/{video_id}/file")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()[header::CONTENT_TYPE], "video/mp4");
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(&bytes[4..8], b"ftyp");

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/assets/{video_id}/labels")))
        .await
        .unwrap();
    let body = json_body(resp).await;
    let labels = body["data"].as_array().unwrap();
    let has = |key: &str, value: &str| {
        labels
            .iter()
            .any(|label| label["key"] == key && label["value"] == value)
    };
    assert!(has("origin", "blockout"));
    assert!(has("blockout_anim", "sequence"));
    assert!(has("blockout_channel", "rgb"));
    assert!(has("blockout_fps", "12"));
    assert!(has("blockout_frames", "2"));
    assert!(has("blockout_duration_ms", "166"));
    assert!(has("blockout_revision", "3"));

    // 同样输入命中素材去重，不会重复建视频。
    let resp = router
        .clone()
        .oneshot(post_json(
            &url,
            json!({
                "frame_asset_ids": [first, second],
                "fps": 12,
                "width": 64,
                "height": 64
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["deduplicated"], true);
    assert_eq!(body["data"]["asset"]["id"], video_id);
}

#[tokio::test]
async fn blockout_sequence_video_validates_frames_and_parameters() {
    let (router, _) = app();
    let project = create_project(&router, "blockout-video-bad").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let first = upload_png(&router, &project_id, "f0.png", PNG_1X1).await;
    let url = format!("/api/v1/projects/{project_id}/blockout/video");
    let base = json!({
        "frame_asset_ids": [first.clone(), first.clone()],
        "fps": 12,
        "width": 64,
        "height": 64
    });

    let cases = vec![
        json!({"frame_asset_ids": [], "fps": 12, "width": 64, "height": 64}),
        json!({"frame_asset_ids": [first.clone()], "fps": 12, "width": 64, "height": 64}),
        json!({"frame_asset_ids": [first.clone(), first.clone()], "fps": 0, "width": 64, "height": 64}),
        json!({"frame_asset_ids": [first.clone(), first.clone()], "fps": 12, "width": 65, "height": 64}),
        json!({"frame_asset_ids": [first.clone(), first.clone()], "fps": 12, "width": 64, "height": 64, "channel": "uv"}),
        json!({"frame_asset_ids": [first.clone(), first.clone()], "fps": 12, "width": 64, "height": 64}),
    ];
    for case in cases {
        let resp = router
            .clone()
            .oneshot(post_json(&url, case.clone()))
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "case={case}"
        );
    }

    // 非图片素材。
    let resp = router
        .clone()
        .oneshot(post_bytes(
            &format!("/api/v1/projects/{project_id}/assets?filename=notes.txt"),
            b"hello",
        ))
        .await
        .unwrap();
    let text_id = json_body(resp).await["data"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let mut body = base.clone();
    body["frame_asset_ids"] = json!([first.clone(), text_id]);
    let resp = router.clone().oneshot(post_json(&url, body)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // 别的工程的素材。
    let other = create_project(&router, "blockout-video-other").await;
    let other_id = other["id"].as_str().unwrap().to_string();
    let other_asset = upload_png(&router, &other_id, "f0.png", PNG_2X2_RED).await;
    let mut body = base;
    body["frame_asset_ids"] = json!([first.clone(), other_asset]);
    let resp = router.clone().oneshot(post_json(&url, body)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn blockout_scene_roundtrip_and_conflicts() {
    let (router, _) = app();
    let project = create_project(&router, "blockout").await;
    let project_id = project["id"].as_str().unwrap().to_string();

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/projects/{project_id}/blockout")))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["revision"], 0);
    assert_eq!(body["data"]["exists"], false);
    assert!(body["data"]["scene"].is_null());
    let template = body["data"]["template"].clone();
    assert!(!template["objects"].as_array().unwrap().is_empty());

    // 重复 id 的非法场景在保存前被拒。
    let mut bad = template.clone();
    bad["objects"].as_array_mut().unwrap()[1] = bad["objects"].as_array().unwrap()[0].clone();
    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/projects/{project_id}/blockout"),
            json!({"scene": bad, "expected_revision": 0}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/projects/{project_id}/blockout"),
            json!({"scene": template, "expected_revision": 0}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["revision"], 1);
    assert_eq!(body["data"]["exists"], true);

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/projects/{project_id}/blockout")))
        .await
        .unwrap();
    let body = json_body(resp).await;
    assert_eq!(body["data"]["scene"]["objects"][2]["id"], "hero");

    // 旧 revision 保存 → 409。
    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/projects/{project_id}/blockout"),
            json!({"scene": template, "expected_revision": 0}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);

    // 新建时 expected_revision 必须是 0。
    let other = create_project(&router, "blockout-new").await;
    let other_id = other["id"].as_str().unwrap();
    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/projects/{other_id}/blockout"),
            json!({"scene": template, "expected_revision": 3}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);

    let resp = router
        .oneshot(get(
            "/api/v1/projects/0190f000-0000-7000-8000-000000000077/blockout",
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

// ---------------------------------------------------------------------------
// 设备配对：配对码 / 设备 token / 撤销 / 诚实 P2P 占位
// ---------------------------------------------------------------------------

fn app_with_device(
    token: Option<&str>,
    fingerprint: Option<&str>,
    https_base: Option<&str>,
) -> (Router, Arc<AppState>) {
    let state = sdwd::bootstrap::test_state_with_device(token, fingerprint, https_base);
    (sdwd::http::router(state.clone()), state)
}

fn bearer_get(uri: &str, token: &str) -> Request<Body> {
    Request::builder()
        .method(Method::GET)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
}

fn bearer_post_json(uri: &str, token: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from(body.to_string()))
        .unwrap()
}

const TEST_FP: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const TEST_BASE: &str = "https://192.168.1.8:8443";

async fn issue_code(router: &Router, admin: &str) -> Value {
    let resp = router
        .clone()
        .oneshot(bearer_post_json(
            "/api/v1/devices/pairing-codes",
            admin,
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    json_body(resp).await["data"].clone()
}

async fn pair_device(router: &Router, code: &str, name: &str) -> Value {
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/devices/pair",
            json!({"code": code, "name": name, "platform": "android"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    json_body(resp).await["data"].clone()
}

#[tokio::test]
async fn pairing_code_requires_ca_fingerprint_and_https_url() {
    let (router, _) = app_with_device(Some("secret"), None, Some(TEST_BASE));
    let resp = router
        .clone()
        .oneshot(bearer_post_json(
            "/api/v1/devices/pairing-codes",
            "secret",
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);
    let body = json_body(resp).await;
    assert!(body["error"]["message"].as_str().unwrap().contains("CA"));

    // 有指纹但没有 HTTPS 地址也不能出码。
    let (router, _) = app_with_device(Some("secret"), Some(TEST_FP), None);
    let resp = router
        .oneshot(bearer_post_json(
            "/api/v1/devices/pairing-codes",
            "secret",
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn pairing_code_is_returned_once_with_qr_payload_and_svg() {
    let (router, _) = app_with_device(Some("secret"), Some(TEST_FP), Some(TEST_BASE));
    let data = issue_code(&router, "secret").await;
    let code = data["code"].as_str().unwrap();
    assert_eq!(code.len(), 6);
    assert!(code.chars().all(|ch| ch.is_ascii_digit()));
    assert_eq!(
        data["qr_payload"].as_str().unwrap(),
        format!("{TEST_BASE}/pair?code={code}&fp={TEST_FP}")
    );
    assert!(data["qr_svg"].as_str().unwrap().contains("<svg"));

    // 手机兑换是公开接口，不需要 SDW_TOKEN。
    let paired = pair_device(&router, code, "小米 14").await;
    let token = paired["token"].as_str().unwrap();
    assert!(token.starts_with("sdwdev_"));
    assert_eq!(paired["https_url"], TEST_BASE);
    assert_eq!(paired["ca_fingerprint"], TEST_FP);
    assert!(paired["device_id"].as_str().is_some());
}

#[tokio::test]
async fn pairing_code_is_single_use() {
    let (router, _) = app_with_device(Some("secret"), Some(TEST_FP), Some(TEST_BASE));
    let data = issue_code(&router, "secret").await;
    let code = data["code"].as_str().unwrap();
    pair_device(&router, code, "第一台").await;

    let resp = router
        .oneshot(post_json(
            "/api/v1/devices/pair",
            json!({"code": code, "name": "第二台", "platform": "ios"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);
}

// ---------------------------------------------------------------- 平台

#[tokio::test]
async fn platforms_list_is_config_driven_and_marks_unverified() {
    let (router, _) = app();
    let resp = router.oneshot(get("/api/v1/platforms")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = json_body(resp).await;
    let platforms = body["data"]["platforms"].as_array().unwrap();
    assert_eq!(platforms.len(), 4);
    assert_eq!(body["data"]["verified"], false);
    assert!(body["data"]["config_source"]
        .as_str()
        .unwrap()
        .contains("config/platforms.yaml"));
    for platform in platforms {
        assert_eq!(platform["unverified"], true);
        assert_eq!(platform["connected"], false);
        assert!(platform["account"].is_null(), "没登录就不能有账号假数据");
    }
    let ids: Vec<&str> = platforms
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        vec!["douyin", "kuaishou", "xiaohongshu", "shortdramas"]
    );
}

#[tokio::test]
async fn unknown_platform_is_404() {
    let (router, _) = app();
    let resp = router
        .clone()
        .oneshot(get("/api/v1/platforms/not-a-platform"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let resp = router
        .oneshot(get("/api/v1/platforms/douyin/works"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn platform_works_are_empty_until_real_sync() {
    let (router, _) = app();
    let resp = router
        .clone()
        .oneshot(get("/api/v1/platforms/douyin/works"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = json_body(resp).await;
    assert_eq!(body["data"]["works"], json!([]));
    assert!(body["data"]["last_synced_at"].is_null());
    assert_eq!(body["data"]["unverified"], true);

    let resp = router
        .oneshot(get("/api/v1/platforms/douyin/publishes"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = json_body(resp).await;
    assert_eq!(body["data"], json!([]));
}

#[tokio::test]
async fn sync_and_publish_require_a_real_login() {
    let (router, _) = app();
    let resp = router
        .clone()
        .oneshot(post_json("/api/v1/platforms/douyin/sync", json!({})))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);
    let body: Value = json_body(resp).await;
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("未登录"),
        "{body}"
    );

    let resp = router
        .oneshot(post_json(
            "/api/v1/platforms/douyin/publish",
            json!({
                "asset_id": "0190f000-0000-7000-8000-000000000000",
                "title": "测试"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn expired_pairing_code_is_rejected() {
    let (router, state) = app_with_device(Some("secret"), Some(TEST_FP), Some(TEST_BASE));
    let data = issue_code(&router, "secret").await;
    let code = data["code"].as_str().unwrap().to_string();
    state
        .db
        .with_conn(|conn| {
            conn.execute("UPDATE pairing_code SET expires_at = 1", [])?;
            Ok(())
        })
        .unwrap();

    let resp = router
        .oneshot(post_json(
            "/api/v1/devices/pair",
            json!({"code": code, "name": "手机", "platform": "android"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn device_token_authenticates_and_revoke_invalidates_immediately() {
    let (router, _) = app_with_device(Some("secret"), Some(TEST_FP), Some(TEST_BASE));
    let data = issue_code(&router, "secret").await;
    let paired = pair_device(&router, data["code"].as_str().unwrap(), "手机").await;
    let token = paired["token"].as_str().unwrap().to_string();
    let device_id = paired["device_id"].as_str().unwrap().to_string();

    // 设备 token 可以访问受保护接口。
    let resp = router
        .clone()
        .oneshot(bearer_get("/api/v1/devices", &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    let row = &body["data"].as_array().unwrap()[0];
    assert_eq!(row["id"], device_id);
    assert!(row["last_seen_at"].as_i64().unwrap() > 0);

    // 设备自己也能撤销自己。
    let resp = router
        .clone()
        .oneshot(bearer_post_json(
            &format!("/api/v1/devices/{device_id}/revoke"),
            &token,
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(json_body(resp).await["data"]["revoked_at"]
        .as_i64()
        .is_some());

    // 撤销后立刻 401；全局 SDW_TOKEN 仍然有效。
    let resp = router
        .clone()
        .oneshot(bearer_get("/api/v1/devices", &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    let resp = router
        .oneshot(bearer_get("/api/v1/devices", "secret"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn unknown_or_malformed_device_tokens_are_401() {
    let (router, _) = app_with_device(Some("secret"), Some(TEST_FP), Some(TEST_BASE));
    for token in ["sdwdev_not_a_real_token", "", "xxxxxxxx"] {
        let resp = router
            .clone()
            .oneshot(bearer_get("/api/v1/devices", token))
            .await
            .unwrap();
        if token.is_empty() {
            // 空 Bearer 被解析成「没有 token」，同样 401。
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        } else {
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "{token}");
        }
    }
}

#[tokio::test]
async fn device_list_only_echoes_the_masked_prefix() {
    let (router, _) = app_with_device(Some("secret"), Some(TEST_FP), Some(TEST_BASE));
    let data = issue_code(&router, "secret").await;
    let paired = pair_device(&router, data["code"].as_str().unwrap(), "平板").await;
    let token = paired["token"].as_str().unwrap();

    let resp = router
        .oneshot(bearer_get("/api/v1/devices", "secret"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    let text = body.to_string();
    assert!(!text.contains(token), "列表不能回显完整 token");
    let row = &body["data"].as_array().unwrap()[0];
    let prefix = row["token_prefix"].as_str().unwrap();
    assert!(prefix.ends_with('…'));
    assert_eq!(prefix.trim_end_matches('…'), &token[..8]);
    assert_eq!(row["name"], "平板");
    assert_eq!(row["platform"], "android");
    assert!(row["revoked_at"].is_null());
}

#[tokio::test]
async fn only_the_latest_five_pairing_codes_remain_active() {
    let (router, state) = app_with_device(Some("secret"), Some(TEST_FP), Some(TEST_BASE));
    let mut codes = Vec::new();
    for index in 0..8 {
        let data = issue_code(&router, "secret").await;
        codes.push((data["code"].as_str().unwrap().to_string(), index));
    }
    let count: i64 = state
        .db
        .with_conn(
            |conn| Ok(conn.query_row("SELECT COUNT(*) FROM pairing_code", [], |r| r.get(0))?),
        )
        .unwrap();
    assert_eq!(count, 5);

    // 最老的码已经被清理；最新的一定还能用。
    let oldest = &codes[0].0;
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/devices/pair",
            json!({"code": oldest, "name": "老码", "platform": "android"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);
    let newest = &codes.last().unwrap().0;
    pair_device(&router, newest, "新码手机").await;
}

#[tokio::test]
async fn pairing_validation_rejects_empty_name_and_unknown_code() {
    let (router, _) = app_with_device(Some("secret"), Some(TEST_FP), Some(TEST_BASE));
    let resp = router
        .clone()
        .oneshot(post_json(
            "/api/v1/devices/pair",
            json!({"code": "000000", "name": "手机", "platform": "android"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);

    let data = issue_code(&router, "secret").await;
    let code = data["code"].as_str().unwrap();
    let resp = router
        .oneshot(post_json(
            "/api/v1/devices/pair",
            json!({"code": code, "name": "   ", "platform": "android"}),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn lan_info_reports_pairing_capability() {
    let (router, _) = app_with_device(None, Some(TEST_FP), Some(TEST_BASE));
    let resp = router.oneshot(get("/api/v1/lan/info")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["pairing_supported"], true);
    assert_eq!(body["data"]["pair_required"], true);

    let (router, _) = app_with_device(None, None, None);
    let resp = router.oneshot(get("/lan/info")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["pairing_supported"], false);
    assert_eq!(body["data"]["pair_required"], false);
}

/// 测试进程没有启动 P2P 端点：状态必须如实说「未就绪」并给出原因，
/// 不能编一个 EndpointId 出来。
#[tokio::test]
async fn p2p_status_is_honest_when_not_started() {
    let (router, _) = app_with_device(Some("secret"), Some(TEST_FP), Some(TEST_BASE));
    let resp = router
        .oneshot(bearer_get("/api/v1/p2p/status", "secret"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["data"]["enabled"], false);
    assert!(!body["data"]["reason"].as_str().unwrap().is_empty());
    assert!(body["data"]["endpoint_id"].is_null());
    assert!(body["data"]["addrs"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn login_session_lookup_and_logout_are_honest() {
    let (router, _) = app();
    let resp = router
        .clone()
        .oneshot(get(
            "/api/v1/platforms/douyin/login/0190f000-0000-7000-8000-000000000000",
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    let resp = router
        .oneshot(delete("/api/v1/platforms/douyin/session"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
}

// ---------------------------------------------------------------- 公网中转

fn app_public_with_token(token: &str) -> (Router, Arc<AppState>) {
    let state = sdwd::bootstrap::test_state_with_token(Some(token));
    (sdwd::http::public_router(state.clone()), state)
}

/// 公网入口：设备管理/配对码生成/花费确认/诊断/中转状态一律 403，
/// 即使请求带了管理 token（来源是 frpc 的 127.0.0.1，不能当成桌面本机）。
/// 更新入口按产品要求对已认证设备开放，供手机端远程更新桌面端或自身。
#[tokio::test]
async fn public_edge_denies_desktop_only_routes_even_with_admin_token() {
    let (app, _state) = app_public_with_token("s3cret");
    for (method, uri) in [
        (Method::GET, "/api/v1/devices"),
        (Method::POST, "/api/v1/devices/pairing-codes"),
        (Method::POST, "/api/v1/devices/dev_1/revoke"),
        (Method::GET, "/api/v1/cost/pending"),
        (Method::POST, "/api/v1/cost/cost_1/decision"),
        (Method::GET, "/api/v1/relay/status"),
        (Method::GET, "/api/v1/diagnostics"),
    ] {
        let req = Request::builder()
            .method(method.clone())
            .uri(uri)
            .header(header::AUTHORIZATION, "Bearer s3cret")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::FORBIDDEN,
            "{method} {uri} 应该在公网入口被拒"
        );
    }
}

/// 公网入口的普通接口一律要鉴权；配对兑换仍由一次性配对码校验。
#[tokio::test]
async fn public_edge_requires_auth_for_non_bootstrap_routes() {
    let (app, _state) = app_public_with_token("s3cret");
    for uri in [
        "/health",
        "/api/v1/health",
        "/api/v1/openapi.json",
        "/lan/info",
        "/lan/ca.pem",
        "/api/v1/lan/info",
        "/api/v1/lan/ca.pem",
        "/ui/",
        "/api/v1/projects",
    ] {
        let resp = app.clone().oneshot(get(uri)).await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "{uri} 应要求鉴权");
    }

    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/health")
                .header(header::AUTHORIZATION, "Bearer s3cret")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = app
        .clone()
        .oneshot(post_json(
            "/api/v1/devices/pair",
            json!({"code": "123456", "name": "phone"}),
        ))
        .await
        .unwrap();
    assert_ne!(resp.status(), StatusCode::FORBIDDEN);

    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/projects")
                .header(header::AUTHORIZATION, "Bearer s3cret")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    for (method, uri) in [
        (Method::GET, "/api/v1/update/status"),
        (Method::POST, "/api/v1/update/check"),
        (Method::POST, "/api/v1/update/apply?target=mobile"),
        (Method::GET, "/api/v1/update/mobile.apk"),
    ] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method.clone())
                    .uri(uri)
                    .header(header::AUTHORIZATION, "Bearer s3cret")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_ne!(
            resp.status(),
            StatusCode::FORBIDDEN,
            "已认证手机应能访问更新入口：{method} {uri}"
        );
    }

    for uri in ["/api/v1/update/status", "/api/v1/update/mobile.apk"] {
        let resp = app.clone().oneshot(get(uri)).await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "{uri}");
    }
}

#[tokio::test]
async fn public_edge_requires_auth_for_every_contract_business_route() {
    let (app, _state) = app_public_with_token("s3cret");
    let mut checked = 0usize;
    for route in sdw_contract::routes::ROUTES
        .iter()
        .filter(|route| route.auth)
    {
        let path = route
            .path
            .split('/')
            .map(|part| {
                if part.starts_with(':') {
                    "test-id"
                } else {
                    part
                }
            })
            .collect::<Vec<_>>()
            .join("/");
        let req = Request::builder()
            .method(Method::from_bytes(route.method.as_bytes()).unwrap())
            .uri(path)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert!(
            matches!(
                resp.status(),
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
            ),
            "{} {} 暴露在公网时必须拒绝未认证请求，实际 {}",
            route.method,
            route.path,
            resp.status()
        );
        checked += 1;
    }
    assert!(checked > 100, "契约路由清单异常，只有 {checked} 条鉴权接口");
}

#[tokio::test]
async fn public_edge_without_global_token_still_requires_paired_device() {
    let state = sdwd::bootstrap::test_state_with_device(None, Some(TEST_FP), Some(TEST_BASE));
    let grant = state.devices.issue_pairing_code().expect("pairing code");
    let paired = state
        .devices
        .pair(&grant.code, "公网鉴权测试手机", "android")
        .expect("paired device");
    let app = sdwd::http::public_router(state);

    let resp = app.clone().oneshot(get("/api/v1/projects")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    let resp = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/projects")
                .header(header::AUTHORIZATION, format!("Bearer {}", paired.token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

/// 手机 WebView 实际使用设备 Cookie。更新入口必须在公网/P2P 边界接受它，
/// 否则界面会只停留在“加载更新状态…”而看不到真实错误。
#[tokio::test]
async fn public_edge_update_status_accepts_paired_device_cookie() {
    let state =
        sdwd::bootstrap::test_state_with_device(Some("s3cret"), Some(TEST_FP), Some(TEST_BASE));
    let grant = state.devices.issue_pairing_code().expect("pairing code");
    let paired = state
        .devices
        .pair(&grant.code, "更新测试手机", "android")
        .expect("paired device");
    let app = sdwd::http::public_router(state);

    let req = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/update/status")
        .header(header::COOKIE, format!("sdw_token={}", paired.token))
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert!(body["data"]["current_version"].as_str().is_some());
}

/// 公网入口打开 /ui/ 时绝不能下发管理 token Cookie（否则等于把管理权限给手机）。
#[tokio::test]
async fn public_edge_never_issues_loopback_admin_cookie() {
    fn ui_request() -> Request<Body> {
        let mut req = get("/ui/");
        req.extensions_mut()
            .insert(axum::extract::ConnectInfo(std::net::SocketAddr::from((
                [127, 0, 0, 1],
                50000,
            ))));
        req
    }

    let (local, _state) = app_with_token("s3cret");
    let resp = local.oneshot(ui_request()).await.unwrap();
    assert!(
        resp.headers().get(header::SET_COOKIE).is_some(),
        "本机回环打开 UI 应该下发管理 token Cookie"
    );

    let (public, _state) = app_public_with_token("s3cret");
    let resp = public.oneshot(ui_request()).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    assert!(
        resp.headers().get(header::SET_COOKIE).is_none(),
        "公网入口不能下发管理 token Cookie"
    );
}

#[tokio::test]
async fn public_edge_relay_echo_requires_request_proof() {
    let (app, state) = app_public_with_token("s3cret");
    {
        let mut cfg = state.relay.cfg.write().unwrap();
        cfg.probe_secret = "probe-secret".into();
    }
    let resp = app
        .clone()
        .oneshot(get("/api/v1/relay/echo?nonce=abc123"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/relay/echo?nonce=abc123")
                .header("x-sdw-relay-proof", "wrong")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    let request_proof = {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(b"probe-secret:request:abc123");
        digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    let resp = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/relay/echo?nonce=abc123")
                .header("x-sdw-relay-proof", request_proof)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

/// 自检 proof 只由本机密钥决定，换密钥/换 nonce 结果都不同。
#[tokio::test]
async fn relay_echo_is_keyed_by_the_install_secret() {
    let (_app, state) = app_with_token("s3cret");
    {
        let mut cfg = state.relay.cfg.write().unwrap();
        cfg.probe_secret = "secret-a".into();
    }
    let resp = _app
        .clone()
        .oneshot(get("/api/v1/relay/echo?nonce=abc"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    let proof = body["data"]["proof"].as_str().unwrap().to_string();
    assert_eq!(proof.len(), 64);
    assert!(proof.chars().all(|c| c.is_ascii_hexdigit()));

    let bytes = _app
        .clone()
        .oneshot(get("/api/v1/relay/echo?nonce=other"))
        .await
        .unwrap()
        .into_body();
    let other: Value =
        serde_json::from_slice(&axum::body::to_bytes(bytes, usize::MAX).await.unwrap()).unwrap();
    assert_ne!(other["data"]["proof"], json!(proof));

    {
        let mut cfg = state.relay.cfg.write().unwrap();
        cfg.probe_secret = "secret-b".into();
    }
    let body: Value = serde_json::from_slice(
        &axum::body::to_bytes(
            _app.oneshot(get("/api/v1/relay/echo?nonce=abc"))
                .await
                .unwrap()
                .into_body(),
            usize::MAX,
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_ne!(body["data"]["proof"], json!(proof));
}

/// 中转未配置时状态如实返回 enabled=false。
#[tokio::test]
async fn relay_status_is_honest_when_not_enrolled() {
    let (app, _state) = app_with_token("s3cret");
    let resp = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/relay/status")
                .header(header::AUTHORIZATION, "Bearer s3cret")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = serde_json::from_slice(
        &axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(body["data"]["enabled"], false);
    assert_eq!(body["data"]["public_url"], "");
    assert_eq!(body["data"]["listening"], false);
    assert_eq!(body["data"]["frpc_running"], false);
}

#[tokio::test]
async fn builtin_and_scoped_resource_libraries_work() {
    let (router, _) = app();
    let project = create_project(&router, "resource-library").await;
    let project_id = project["id"].as_str().unwrap().to_string();

    let get_list = |uri: String| {
        let router = router.clone();
        async move {
            let resp = router.oneshot(get(&uri)).await.unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "{uri}");
            json_body(resp).await["data"].as_array().unwrap().clone()
        }
    };
    let post_created = |uri: String, body: Value| {
        let router = router.clone();
        async move {
            let resp = router.oneshot(post_json(&uri, body)).await.unwrap();
            assert_eq!(resp.status(), StatusCode::CREATED, "{uri}");
            json_body(resp).await["data"].clone()
        }
    };

    // 内置资源：四类库都在全局作用域里，并带 builtin/readonly 标记。
    let global_workflows = get_list("/api/v1/workflows?scope=global&limit=100".into()).await;
    let builtin_workflow = global_workflows
        .iter()
        .find(|item| item["id"] == "01900000-0000-7000-8000-000000000101")
        .expect("内置工作流");
    assert_eq!(builtin_workflow["builtin"], true);
    assert_eq!(builtin_workflow["readonly"], true);
    assert_eq!(builtin_workflow["scope"], "global");

    let global_characters = get_list("/api/v1/characters?scope=global".into()).await;
    let builtin_character = global_characters
        .iter()
        .find(|item| item["id"] == "01900000-0000-7000-8000-000000000201")
        .expect("内置角色卡");
    assert_eq!(builtin_character["builtin"], true);
    assert_eq!(builtin_character["scope"], "global");
    assert_eq!(builtin_character["has_thumbnail"], true);
    let character_thumb = router
        .clone()
        .oneshot(get(&format!(
            "/api/v1/characters/{}/thumbnail",
            builtin_character["id"].as_str().unwrap()
        )))
        .await
        .unwrap();
    assert_eq!(character_thumb.status(), StatusCode::OK);
    assert_eq!(
        character_thumb.headers().get(header::CONTENT_TYPE).unwrap(),
        "image/jpeg"
    );
    let character_thumb = axum::body::to_bytes(character_thumb.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(character_thumb.len() > 10_000);

    let global_styles = get_list("/api/v1/styles?scope=global".into()).await;
    let builtin_style = global_styles
        .iter()
        .find(|item| item["id"] == "flat-vector")
        .expect("内置风格卡");
    assert_eq!(builtin_style["builtin"], true);
    assert_eq!(builtin_style["readonly"], true);
    assert_eq!(builtin_style["has_frame"], true);
    let style_frame = router
        .clone()
        .oneshot(get("/api/v1/styles/flat-vector/frame"))
        .await
        .unwrap();
    assert_eq!(style_frame.status(), StatusCode::OK);
    assert_eq!(
        style_frame.headers().get(header::CONTENT_TYPE).unwrap(),
        "image/jpeg"
    );
    let style_frame = axum::body::to_bytes(style_frame.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(style_frame.len() > 10_000);

    let global_effects = get_list("/api/v1/effects?scope=global".into()).await;
    let builtin_effect = global_effects
        .iter()
        .find(|item| item["id"] == "fade-clean")
        .expect("内置特效模板");
    assert_eq!(builtin_effect["builtin"], true);
    assert_eq!(builtin_effect["readonly"], true);

    // 工程作用域自定义资源：只出现在该工程的 project 列表里。
    let workflow = post_created(
        "/api/v1/workflows".into(),
        json!({
            "scope": "project",
            "project_id": project_id,
            "name": "工程工作流",
            "doc": { "nodes": [{ "id": "n1", "kind": "text", "prompt": "hello" }] }
        }),
    )
    .await;
    assert_eq!(workflow["scope"], "project");
    assert_eq!(workflow["builtin"], false);
    let workflow_id = workflow["id"].as_str().unwrap().to_string();

    let character = post_created(
        "/api/v1/characters".into(),
        json!({
            "scope": "project",
            "project_id": project_id,
            "card": { "name": "工程角色", "appearance": "黑色短发" }
        }),
    )
    .await;
    assert_eq!(character["scope"], "project");
    let character_id = character["id"].as_str().unwrap().to_string();

    let style = post_created(
        "/api/v1/styles".into(),
        json!({
            "scope": "project",
            "project_id": project_id,
            "card": { "name": "工程风格", "image_prompt": "冷色电影感" }
        }),
    )
    .await;
    assert_eq!(style["scope"], "project");
    let style_id = style["id"].as_str().unwrap().to_string();

    let effect = post_created(
        "/api/v1/effects".into(),
        json!({
            "scope": "project",
            "project_id": project_id,
            "card": { "name": "工程特效", "renderer": "fade" }
        }),
    )
    .await;
    assert_eq!(effect["scope"], "project");
    assert_eq!(effect["renderer"], "fade");
    let effect_id = effect["id"].as_str().unwrap().to_string();

    // 全局自定义资源：应同时出现在全局列表与工程继承列表里。
    let global_workflow = post_created(
        "/api/v1/workflows".into(),
        json!({
            "scope": "global",
            "name": "全局工作流",
            "doc": { "nodes": [{ "id": "n1", "kind": "text", "prompt": "global" }] }
        }),
    )
    .await;
    let global_workflow_id = global_workflow["id"].as_str().unwrap().to_string();
    let global_character = post_created(
        "/api/v1/characters".into(),
        json!({
            "scope": "global",
            "card": { "name": "全局角色", "appearance": "银色短发" }
        }),
    )
    .await;
    assert_eq!(global_character["has_thumbnail"], false);
    let global_character_id = global_character["id"].as_str().unwrap().to_string();
    let global_style = post_created(
        "/api/v1/styles".into(),
        json!({
            "scope": "global",
            "card": { "name": "全局风格", "image_prompt": "暖色胶片感" }
        }),
    )
    .await;
    let global_style_id = global_style["id"].as_str().unwrap().to_string();
    let global_effect = post_created(
        "/api/v1/effects".into(),
        json!({
            "scope": "global",
            "card": { "name": "全局特效", "renderer": "freeze_zoom" }
        }),
    )
    .await;
    assert_eq!(global_effect["renderer"], "freeze_zoom");
    let global_effect_id = global_effect["id"].as_str().unwrap().to_string();

    let project_workflows = get_list(format!(
        "/api/v1/workflows?scope=project&project_id={project_id}&limit=100"
    ))
    .await;
    assert!(project_workflows
        .iter()
        .any(|item| item["id"] == workflow_id));
    assert!(project_workflows
        .iter()
        .any(|item| item["id"] == "01900000-0000-7000-8000-000000000101"));
    assert!(project_workflows
        .iter()
        .any(|item| item["id"] == global_workflow_id));
    let project_characters = get_list(format!(
        "/api/v1/characters?scope=project&project_id={project_id}"
    ))
    .await;
    assert!(project_characters
        .iter()
        .any(|item| item["id"] == character_id));
    assert!(project_characters
        .iter()
        .any(|item| item["id"] == "01900000-0000-7000-8000-000000000201"));
    assert!(project_characters
        .iter()
        .any(|item| item["id"] == global_character_id));
    let project_styles = get_list(format!(
        "/api/v1/styles?scope=project&project_id={project_id}"
    ))
    .await;
    assert!(project_styles.iter().any(|item| item["id"] == style_id));
    assert!(project_styles
        .iter()
        .any(|item| item["id"] == "flat-vector"));
    assert!(project_styles
        .iter()
        .any(|item| item["id"] == global_style_id));
    let project_effects = get_list(format!(
        "/api/v1/effects?scope=project&project_id={project_id}"
    ))
    .await;
    assert!(project_effects.iter().any(|item| item["id"] == effect_id));
    assert!(project_effects
        .iter()
        .any(|item| item["id"] == "fade-clean"));
    assert!(project_effects
        .iter()
        .any(|item| item["id"] == global_effect_id));

    // 全局列表包含全局自定义项，但绝不混入工程自定义项。
    assert!(get_list("/api/v1/workflows?scope=global&limit=100".into())
        .await
        .iter()
        .any(|item| item["id"] == global_workflow_id));
    assert!(get_list("/api/v1/characters?scope=global".into())
        .await
        .iter()
        .any(|item| item["id"] == global_character_id));
    assert!(get_list("/api/v1/styles?scope=global".into())
        .await
        .iter()
        .any(|item| item["id"] == global_style_id));
    assert!(get_list("/api/v1/effects?scope=global".into())
        .await
        .iter()
        .any(|item| item["id"] == global_effect_id));

    // 全局列表不混入工程自定义项。
    assert!(!get_list("/api/v1/workflows?scope=global&limit=100".into())
        .await
        .iter()
        .any(|item| item["id"] == workflow_id));
    assert!(!get_list("/api/v1/characters?scope=global".into())
        .await
        .iter()
        .any(|item| item["id"] == character_id));
    assert!(!get_list("/api/v1/styles?scope=global".into())
        .await
        .iter()
        .any(|item| item["id"] == style_id));
    assert!(!get_list("/api/v1/effects?scope=global".into())
        .await
        .iter()
        .any(|item| item["id"] == effect_id));

    // 内置项仍然不可原地修改，只能保存为自定义全局/工程资源。
    for (uri, body) in [
        (
            format!(
                "/api/v1/workflows/{}",
                builtin_workflow["id"].as_str().unwrap()
            ),
            json!({ "expected_revision": 1, "name": "改名" }),
        ),
        (
            format!(
                "/api/v1/characters/{}",
                builtin_character["id"].as_str().unwrap()
            ),
            json!({ "name": "改名" }),
        ),
        (
            format!("/api/v1/styles/{}", builtin_style["id"].as_str().unwrap()),
            json!({ "name": "改名" }),
        ),
        (
            format!("/api/v1/effects/{}", builtin_effect["id"].as_str().unwrap()),
            json!({ "name": "改名" }),
        ),
    ] {
        let resp = router.clone().oneshot(put_json(&uri, body)).await.unwrap();
        assert_eq!(resp.status(), StatusCode::CONFLICT, "{uri}");
    }

    // 内置项可复制到工程，复制后成为可编辑的工程资源。
    for uri in [
        format!(
            "/api/v1/workflows/{}/copy",
            builtin_workflow["id"].as_str().unwrap()
        ),
        format!(
            "/api/v1/characters/{}/copy",
            builtin_character["id"].as_str().unwrap()
        ),
        format!(
            "/api/v1/styles/{}/copy",
            builtin_style["id"].as_str().unwrap()
        ),
        format!(
            "/api/v1/effects/{}/copy",
            builtin_effect["id"].as_str().unwrap()
        ),
    ] {
        let copied = post_created(uri, json!({ "project_id": project_id })).await;
        assert_eq!(copied["scope"], "project");
        assert_eq!(copied["builtin"], false);
        assert_eq!(copied["readonly"], false);
    }
}

#[tokio::test]
async fn workflow_node_positions_persist_and_validate() {
    let (router, _) = app();
    let project = create_project(&router, "workflow-position").await;
    let project_id = project["id"].as_str().unwrap();

    let resp = router
        .clone()
        .oneshot(post_json(
            &format!("/api/v1/projects/{project_id}/workflows"),
            json!({
                "name": "拖拽布局",
                "doc": {
                    "nodes": [{
                        "id": "n1",
                        "kind": "text",
                        "prompt": "hi",
                        "position": { "x": 120, "y": 80 }
                    }]
                }
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let workflow = json_body(resp).await["data"].clone();
    assert_eq!(workflow["doc"]["nodes"][0]["position"]["x"], 120);
    assert_eq!(workflow["doc"]["nodes"][0]["position"]["y"], 80);
    let workflow_id = workflow["id"].as_str().unwrap().to_string();

    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/workflows/{workflow_id}"),
            json!({
                "expected_revision": 1,
                "doc": {
                    "nodes": [{
                        "id": "n1",
                        "kind": "text",
                        "prompt": "hi",
                        "position": { "x": 340, "y": 210 }
                    }]
                }
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let saved = json_body(resp).await["data"].clone();
    assert_eq!(saved["doc"]["nodes"][0]["position"]["x"], 340);
    assert_eq!(saved["doc"]["nodes"][0]["position"]["y"], 210);

    let resp = router
        .clone()
        .oneshot(get(&format!("/api/v1/workflows/{workflow_id}")))
        .await
        .unwrap();
    let fetched = json_body(resp).await["data"].clone();
    assert_eq!(fetched["revision"], 2);
    assert_eq!(fetched["doc"]["nodes"][0]["position"]["x"], 340);
    assert_eq!(fetched["doc"]["nodes"][0]["position"]["y"], 210);

    let resp = router
        .clone()
        .oneshot(put_json(
            &format!("/api/v1/workflows/{workflow_id}"),
            json!({
                "expected_revision": 2,
                "doc": {
                    "nodes": [{
                        "id": "n1",
                        "kind": "text",
                        "prompt": "hi",
                        "position": { "x": 2000000, "y": 0 }
                    }]
                }
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
}
