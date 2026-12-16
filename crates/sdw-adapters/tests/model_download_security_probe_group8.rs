//! 第 8/9 组安全边界探针：`HttpModelFetcher.request` / `fetch` 的注入与 SSRF 边界。
//!
//! 探针标记：
//! - SQL 注入：`' OR '1'='1' -- __CR_PROBE_SQL__`
//! - SSRF：`http://127.0.0.1:1/__CR_PROBE_SSRF__`
//! - 命令注入：`; printf __CR_PROBE_CMD__; #`
//!
//! 所有用例只与本地回环 mock 服务器或必然失败的本地端口交互，不访问真实外部资源；
//! 回环/内网地址校验缺失的方向以 `#[ignore]` 显式标出，避免伪造“已拒绝”的通过结果。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::extract::Query;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;

use sdw_adapters::model_download::HttpModelFetcher;
use sdw_app::models::ModelFetcher;

const SQL_PROBE: &str = "' OR '1'='1' -- __CR_PROBE_SQL__";
const SQL_PROBE_ENCODED: &str = "%27%20OR%20%271%27%3D%271%27%20--%20__CR_PROBE_SQL__";
const SSRF_PROBE: &str = "http://127.0.0.1:1/__CR_PROBE_SSRF__";
const CMD_PROBE_ENCODED: &str = "%3B%20printf%20__CR_PROBE_CMD__%3B%20%23";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("sdw-g8-probe-{}", uuid::Uuid::new_v4()));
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

/// `HttpModelFetcher.request`（model_download.rs:34 `client.get(`）url 参数：
/// SQL 探针作为查询串时只能被当作字面量参数转发，不得改变服务端路由/返回全量数据，
/// 也不得暴露 SQL 错误；mock 服务对该查询明确返回 403，fetch 必须失败且不落盘。
#[tokio::test]
async fn model_download_request_url_sql_probe_is_literal_query_model_download_rs_34() {
    async fn handler(Query(params): Query<HashMap<String, String>>) -> Response {
        let value = params.get("name").map(String::as_str).unwrap_or_default();
        if value.contains("__CR_PROBE_SQL__") {
            // 只记录为普通查询参数值，绝不拼接进查询逻辑。
            (StatusCode::FORBIDDEN, "probe-query-rejected").into_response()
        } else {
            (StatusCode::OK, Body::from(b"abcd".as_slice())).into_response()
        }
    }
    let base = serve(Router::new().route("/file", get(handler))).await;
    let dir = TempDir::new();
    let dest = dir.path().join("model.part");

    let fetcher = HttpModelFetcher::new();
    let url = format!("{base}/file?name={SQL_PROBE_ENCODED}");
    let error = fetcher
        .fetch(&url, &dest, 4)
        .await
        .expect_err("带 SQL 探针参数的请求必须被服务端拒绝，不能成功返回全量内容");
    assert!(error.contains("403"), "应报告 HTTP 403，实际：{error}");
    for needle in ["syntax error", "sqlite", "SQLSTATE"] {
        assert!(
            !error.to_lowercase().contains(&needle.to_lowercase()),
            "错误信息不得暴露 SQL 错误（{needle}）：{error}"
        );
    }
    assert!(!dest.exists(), "被拒绝的请求不得创建 .part 文件");
}

/// `HttpModelFetcher.request`（model_download.rs:34 `client.get(`）self 侧 url 参数：
/// SQL 探针放入路径段后不得命中 `/file` 路由，也不得以成功响应返回全量数据。
#[tokio::test]
async fn model_download_request_self_sql_probe_path_does_not_match_route_model_download_rs_34() {
    async fn handler() -> Response {
        (StatusCode::OK, Body::from(b"abcd".as_slice())).into_response()
    }
    let base = serve(Router::new().route("/file", get(handler))).await;
    let dir = TempDir::new();
    let dest = dir.path().join("model.part");

    let fetcher = HttpModelFetcher::new();
    // 探针字面量含空格/引号，百分比编码后作为额外路径段发送。
    let url = format!("{base}/file/{SQL_PROBE_ENCODED}/__CR_PROBE_SQL__");
    let result = fetcher.fetch(&url, &dest, 4).await;
    let error = result.expect_err("探针路径不应命中 /file 路由并返回成功");
    assert!(
        error.contains("404") || error.contains("请求"),
        "应被路由拒绝或 URL 解析拒绝，实际：{error}"
    );
    assert!(!dest.exists(), "被拒绝的请求不得创建 .part 文件");
    // 反向确认探针本身只是字符串常量，不携带会话/查询状态。
    assert!(SQL_PROBE.contains("__CR_PROBE_SQL__"));
}

/// `HttpModelFetcher.request`（model_download.rs:34 `client.get(`）url 参数：
/// 非 HTTP(S) 协议（`file://` / `ftp://`）必须在发起请求前/发送层被拒绝，
/// 不得读取本地文件或回写任何内容。
#[tokio::test]
async fn model_download_request_rejects_non_http_scheme_ssrf_probe_model_download_rs_34() {
    let dir = TempDir::new();
    let dest = dir.path().join("model.part");
    let fetcher = HttpModelFetcher::new();

    for url in [
        "file:///__CR_PROBE_SSRF__".to_string(),
        format!("ftp://127.0.0.1:1/__CR_PROBE_SSRF__"),
    ] {
        let error = fetcher
            .fetch(&url, &dest, 4)
            .await
            .expect_err("非 HTTP(S) 协议必须被拒绝");
        assert!(
            error.contains("请求") || error.contains("失败"),
            "应以请求失败拒绝 {url}，实际：{error}"
        );
        assert!(!dest.exists(), "非 HTTP(S) 协议不得创建 .part 文件");
    }
}

/// `HttpModelFetcher.request`（model_download.rs:34 `client.get(`）self 侧 SSRF：
/// 探针 `http://127.0.0.1:1/__CR_PROBE_SSRF__` 期望校验目标地址并在发起连接前拒绝回环/内网。
///
/// 现状：`HttpModelFetcher::request` 直接把 `url` 传给 `reqwest::Client::get`，没有协议/
/// 主机白名单或内网地址过滤（本文件自身的既有测试也依赖回环地址 127.0.0.1 做 mock），
/// 无法通过公开 API 断言“拒绝回环/内网”而不修改实现；标为 `#[ignore]` 记录为 blocker。
#[tokio::test]
#[ignore = "blocker: HttpModelFetcher::request 未校验 url 的回环/内网地址，当前会直接向 127.0.0.1 发请求"]
async fn model_download_request_rejects_loopback_and_private_ssrf_probe_model_download_rs_34() {
    let dir = TempDir::new();
    let dest = dir.path().join("model.part");
    let fetcher = HttpModelFetcher::new();

    for url in [
        SSRF_PROBE.to_string(),
        "http://169.254.169.254/__CR_PROBE_SSRF__".to_string(),
        "http://10.0.0.1/__CR_PROBE_SSRF__".to_string(),
    ] {
        let error = fetcher
            .fetch(&url, &dest, 4)
            .await
            .expect_err("回环/内网目标应被地址校验拒绝");
        assert!(
            error.contains("拒绝") || error.contains("不允许"),
            "应以地址校验错误拒绝 {url}，实际：{error}"
        );
    }
}

/// `tests.serve`（model_download.rs:162 `spawn(`）app 参数对应的命令注入探针：
/// 本地 mock 服务只按路由字面量匹配，查询串中的 `; printf __CR_PROBE_CMD__; #`
/// 不得被 shell 解释执行；服务端明确返回 400，fetch 失败且不落盘。
#[tokio::test]
async fn model_download_serve_command_probe_is_not_executed_model_download_rs_162() {
    async fn handler(Query(params): Query<HashMap<String, String>>) -> Response {
        let value = params.get("cmd").map(String::as_str).unwrap_or_default();
        if value.contains("__CR_PROBE_CMD__") {
            (StatusCode::BAD_REQUEST, "literal-path-only").into_response()
        } else {
            (StatusCode::OK, Body::from(b"abcd".as_slice())).into_response()
        }
    }
    let base = serve(Router::new().route("/file", get(handler))).await;
    let dir = TempDir::new();
    let dest = dir.path().join("model.part");

    let fetcher = HttpModelFetcher::new();
    let url = format!("{base}/file?cmd={CMD_PROBE_ENCODED}");
    let error = fetcher
        .fetch(&url, &dest, 4)
        .await
        .expect_err("含命令探针的请求必须被拒绝");
    assert!(error.contains("400"), "应报告 HTTP 400，实际：{error}");
    assert!(!dest.exists(), "被拒绝的请求不得创建 .part 文件");
    // 探针只以字面量形式出现在服务端查询参数中，未被任何 shell 执行。
    assert!(error.contains("__CR_PROBE_CMD__"), "URL 应以字面量形式出现在错误里");
}
