//! 第 9 组安全边界探针（route 参数）：`OpenAiGateway.get`（openai.rs:75）
//!
//! 探针标记：`http://127.0.0.1:1/__CR_PROBE_SSRF__`。
//! 期望：校验协议与目标地址，拒绝回环/内网/非 HTTP(S)。
//!
//! 实现现状：`OpenAiGateway` 的 `base_url` 不在适配器内做协议/地址校验
//! （openai.rs 顶部注释：base_url 是否允许由 ModelExecutor 校验），因此：
//! - 非 HTTP(S) 协议由 reqwest 在发出请求前拒绝（真实用例）；
//! - 回环/内网目标不会被本网关拒绝 → 以 `#[ignore]` 显式标记为 blocker，
//!   不伪造“已拒绝”的通过结果，也不访问真实外部网络。

use serde_json::json;

use sdw_adapters::openai::OpenAiGateway;
use sdw_app::ports::{GatewayError, MediaRequest, ModelGateway, ModelRoute};
use sdw_domain::job::JobKind;

fn probe_route(base_url: &str) -> ModelRoute {
    ModelRoute {
        provider: "openai_compatible".into(),
        base_url: base_url.into(),
        model: "local".into(),
        api_key_env: None,
        timeout_secs: 1,
        options: json!({
            "video_protocol": "async",
            "video_poll_interval_ms": 10
        }),
    }
}

fn probe_request() -> MediaRequest {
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

/// `route.base_url` 为非 HTTP(S) 协议时，异步视频入口（提交 + `get` 轮询）
/// 必须在发起任何真实网络请求前失败，不能把 `file://` / `ftp://` 地址当作模型端点。
#[tokio::test]
async fn openai_get_line75_rejects_non_http_scheme_route() {
    let gateway = OpenAiGateway::new();
    for base in [
        "file:///__CR_PROBE_SSRF__",
        "ftp://127.0.0.1:1/__CR_PROBE_SSRF__",
    ] {
        let result = gateway.media(&probe_route(base), &probe_request()).await;
        match result {
            Err(GatewayError::Failed(_)) | Err(GatewayError::Unavailable(_)) => {}
            Ok(media) => panic!(
                "非 HTTP(S) base_url={base} 不应成功，实际返回 {} 字节",
                media.bytes.len()
            ),
        }
    }
}

/// 探针 `http://127.0.0.1:1/__CR_PROBE_SSRF__`：
/// 期望 `OpenAiGateway.get`（openai.rs:75）在发起连接前拒绝回环/内网地址。
///
/// 现状：`get` 直接 `format!("{base}/{path}")` 交给 reqwest，没有协议/主机白名单；
/// 协议校验留给调用方 ModelExecutor，无法在公开 API 上断言“网关自身拒绝回环/内网”，
/// 因此标记 `#[ignore]` 并记录为 blocker。
#[tokio::test]
#[ignore = "blocker: OpenAiGateway.get 未校验 route.base_url 的回环/内网地址，会直接向 127.0.0.1/内网发起请求"]
async fn openai_get_line75_rejects_loopback_and_private_route() {
    let gateway = OpenAiGateway::new();
    for base in [
        "http://127.0.0.1:1/__CR_PROBE_SSRF__",
        "http://[::1]:1/__CR_PROBE_SSRF__",
        "http://10.0.0.1:1/__CR_PROBE_SSRF__",
        "http://169.254.169.254/__CR_PROBE_SSRF__",
    ] {
        let error = gateway
            .media(&probe_route(base), &probe_request())
            .await
            .expect_err("回环/内网 base_url 应被地址校验拒绝");
        match error {
            GatewayError::Failed(message) => {
                assert!(
                    message.contains("拒绝") || message.contains("不允许"),
                    "应以地址校验错误拒绝 {base}，实际 {message}"
                );
            }
            other => panic!("回环/内网 base_url={base} 应以 Failed 拒绝，实际 {other:?}"),
        }
    }
}
