//! 第 9 组安全边界探针（route 参数）：`OpenAiGateway.get`（openai.rs:75）
//!
//! 探针标记：`http://127.0.0.1:1/__CR_PROBE_SSRF__`。
//! 期望：校验协议与目标地址；显式 loopback 本地模型允许，私网/元数据拒绝。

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

/// 私网、链路本地与云元数据地址必须在发起连接前被拒绝。
#[tokio::test]
async fn openai_rejects_private_and_metadata_route() {
    let gateway = OpenAiGateway::new();
    for base in [
        "http://10.0.0.1:1/__CR_PROBE_SSRF__",
        "http://169.254.169.254/__CR_PROBE_SSRF__",
    ] {
        let error = gateway
            .media(&probe_route(base), &probe_request())
            .await
            .expect_err("私网/元数据 base_url 应被地址校验拒绝");
        match error {
            GatewayError::Failed(message) => {
                assert!(
                    message.contains("拒绝") || message.contains("不允许"),
                    "应以地址校验错误拒绝 {base}，实际 {message}"
                );
            }
            other => panic!("私网/元数据 base_url={base} 应以 Failed 拒绝，实际 {other:?}"),
        }
    }
}
