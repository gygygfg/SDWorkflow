//! HTTP 传输层。router 只负责把请求映射到用例，不写业务规则。

pub mod error;
pub mod extractors;
pub mod lan;
pub mod middleware;
pub mod v1;

use std::sync::Arc;

use axum::body::Body;
use axum::extract::DefaultBodyLimit;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::Router;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::services::{ServeDir, ServeFile};

use crate::http::error::HttpError;
use crate::http::extractors::ReqId;
use crate::state::AppState;

pub fn router(state: Arc<AppState>) -> Router {
    build_router(state, false)
}

/// 公网入口（frpc → 本机回环监听）：同样是这套路由，但多一层硬边界。
///
/// 来源一定是 127.0.0.1（frpc 喂进来），所以**不能**按来源 IP 当成桌面本机：
/// - 不发桌面 token 的 Cookie（否则公网访问 `/ui/` 就等于拿到管理 token）；
/// - 设备管理/配对码生成/花费确认/诊断一律 403；更新入口只接受已认证设备。
pub fn public_router(state: Arc<AppState>) -> Router {
    build_router(state, true)
}

fn build_router(state: Arc<AppState>, public: bool) -> Router {
    let router = with_ui(
        Router::new()
            .route("/health", get(v1::system::health))
            .route("/lan/info", get(lan::info))
            .route("/lan/ca.pem", get(lan::ca_pem))
            .nest(
                "/api/v1",
                v1::router().layer(DefaultBodyLimit::max(64 * 1024 * 1024)),
            )
            .fallback(not_found),
    );

    let mut router = router
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            middleware::auth,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            middleware::loopback_ui_cookie,
        ))
        .layer(axum::middleware::from_fn(middleware::ui_no_store))
        .layer(axum::middleware::from_fn(middleware::log_requests));
    if public {
        router = router.layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::relay::edge,
        ));
    }
    router
        .layer(axum::middleware::from_fn(middleware::request_id))
        .layer(CatchPanicLayer::custom(panic_response))
        .with_state(state)
}

/// handler panic 时返回统一 JSON 500，而不是直接断开连接。
fn panic_response(_: Box<dyn std::any::Any + Send + 'static>) -> Response<Body> {
    crate::http::error::HttpError::internal("服务内部错误").into_response()
}

fn with_ui(router: Router<Arc<AppState>>) -> Router<Arc<AppState>> {
    let ui_dir = std::env::var("SDW_UI_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::PathBuf::from("ui/dist"));
    let index = ui_dir.join("index.html");
    if !index.exists() {
        return router;
    }
    router
        .route("/", get(|| async { Redirect::temporary("/ui/") }))
        .nest_service(
            "/ui",
            ServeDir::new(ui_dir).not_found_service(ServeFile::new(index)),
        )
}

async fn not_found(req: ReqId) -> HttpError {
    HttpError::not_found("接口不存在").with_request_id(req.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    async fn boom_handler() -> &'static str {
        panic!("boom")
    }

    #[tokio::test]
    async fn handler_panic_is_json_500() {
        let app = axum::Router::new()
            .route("/boom", get(boom_handler))
            .layer(CatchPanicLayer::custom(panic_response));
        let resp = app
            .oneshot(Request::builder().uri("/boom").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["error"]["code"], "internal");
    }
}
