//! 第 2 组补测：HttpModelFetcher.fetch 的超大 .part 清理、追加写入、超时/错误分支。

use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;

use sdw_adapters::model_download::HttpModelFetcher;
use sdw_app::models::ModelFetcher;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("sdw-g2-download-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn serve(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

/// 已存在的 .part 比清单体积大时，fetch 应删除并从头下载。
#[tokio::test]
async fn model_download_cleans_oversized_part_and_redownloads() {
    async fn handler() -> Response {
        (StatusCode::OK, Body::from(b"abcd".as_slice())).into_response()
    }
    let base = serve(Router::new().route("/file", get(handler))).await;
    let dir = TempDir::new();
    let dest = dir.path().join("model.part");
    std::fs::write(&dest, b"0123456789").unwrap();

    let fetcher = HttpModelFetcher::new();
    let written = fetcher
        .fetch(&format!("{base}/file"), &dest, 4)
        .await
        .unwrap();
    assert_eq!(written, 4);
    assert_eq!(std::fs::read(&dest).unwrap(), b"abcd");
}

/// 服务端回 206 时追加写入现有 .part（覆盖 append 分支）。
#[tokio::test]
async fn model_download_resumes_append_into_part() {
    async fn handler(headers: HeaderMap) -> Response {
        let range = headers
            .get(axum::http::header::RANGE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        assert_eq!(range.as_deref(), Some("bytes=2-"));
        let mut response =
            (StatusCode::PARTIAL_CONTENT, Body::from(b"cd".as_slice())).into_response();
        response.headers_mut().insert(
            axum::http::header::CONTENT_RANGE,
            "bytes 2-3/4".parse().unwrap(),
        );
        response
    }
    let base = serve(Router::new().route("/file", get(handler))).await;
    let dir = TempDir::new();
    let dest = dir.path().join("model.part");
    std::fs::write(&dest, b"ab").unwrap();

    let fetcher = HttpModelFetcher::new();
    let written = fetcher
        .fetch(&format!("{base}/file"), &dest, 4)
        .await
        .unwrap();
    assert_eq!(written, 4);
    assert_eq!(std::fs::read(&dest).unwrap(), b"abcd");
}

/// 416 且本地已完整时应直接返回现有字节数。
#[tokio::test]
async fn model_download_range_not_satisfiable_with_complete_part_returns_existing() {
    async fn handler(headers: HeaderMap) -> StatusCode {
        assert_eq!(
            headers
                .get(axum::http::header::RANGE)
                .and_then(|v| v.to_str().ok()),
            Some("bytes=4-")
        );
        StatusCode::RANGE_NOT_SATISFIABLE
    }
    let base = serve(Router::new().route("/file", get(handler))).await;
    let dir = TempDir::new();
    let dest = dir.path().join("model.part");
    std::fs::write(&dest, b"abcd").unwrap();

    let fetcher = HttpModelFetcher::new();
    let written = fetcher
        .fetch(&format!("{base}/file"), &dest, 4)
        .await
        .unwrap();
    assert_eq!(written, 4);
    assert_eq!(std::fs::read(&dest).unwrap(), b"abcd");
}

/// 响应体超过 expected_size 时立即失败（不静默接受）。
#[tokio::test]
async fn model_download_rejects_body_larger_than_expected() {
    async fn handler() -> Response {
        (StatusCode::OK, Body::from(b"abcdefgh".as_slice())).into_response()
    }
    let base = serve(Router::new().route("/file", get(handler))).await;
    let dir = TempDir::new();
    let dest = dir.path().join("model.part");

    let fetcher = HttpModelFetcher::new();
    let error = fetcher
        .fetch(&format!("{base}/file"), &dest, 4)
        .await
        .unwrap_err();
    assert!(error.contains("超过"), "{error}");
}

/// dest 指向目录时打开 .part 失败，返回明确错误。
#[tokio::test]
async fn model_download_open_failure_is_reported() {
    async fn handler() -> Response {
        (StatusCode::OK, Body::from(b"abcd".as_slice())).into_response()
    }
    let base = serve(Router::new().route("/file", get(handler))).await;
    let dir = TempDir::new();
    let dest = dir.path().join("is-a-dir");
    std::fs::create_dir_all(&dest).unwrap();

    let fetcher = HttpModelFetcher::new();
    let error = fetcher
        // 目录的 metadata.len() 通常大于 4，传 4 会先命中“清理超大 .part”分支；
        // 用极大预期体积跳过清理，才能走到 OpenOptions::open 失败并断言“打开 .part 失败”。
        .fetch(&format!("{base}/file"), &dest, u64::MAX)
        .await
        .unwrap_err();
    assert!(error.contains("打开 .part 失败"), "{error}");
}

/// 非 2xx 且非 416 时返回 HTTP 状态错误（覆盖 400 响应分支）。
#[tokio::test]
async fn model_download_bad_request_status_is_reported() {
    async fn handler() -> Response {
        (StatusCode::BAD_REQUEST, "缺少 Range").into_response()
    }
    let base = serve(Router::new().route("/file", get(handler))).await;
    let dir = TempDir::new();
    let dest = dir.path().join("model.part");
    std::fs::write(&dest, b"ab").unwrap();

    let fetcher = HttpModelFetcher::new();
    let error = fetcher
        .fetch(&format!("{base}/file"), &dest, 4)
        .await
        .unwrap_err();
    assert!(error.contains("400"), "{error}");
}
