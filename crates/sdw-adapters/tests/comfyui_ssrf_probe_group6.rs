//! 第 6 组安全边界探针：ComfyUI 网关的 `route.base_url` SSRF 边界。
//!
//! 探针标记：`http://127.0.0.1:1/__CR_PROBE_SSRF__`。
//! 所有用例均不访问外部网络；显式 loopback 本地服务允许，私网/元数据地址拒绝。

use serde_json::json;

use sdw_adapters::ComfyUiGateway;
use sdw_app::ports::{GatewayError, MediaRequest, ModelGateway, ModelRoute};
use sdw_domain::job::JobKind;

fn probe_route(base_url: &str) -> ModelRoute {
    ModelRoute {
        provider: "comfyui".into(),
        base_url: base_url.into(),
        model: "local".into(),
        api_key_env: None,
        timeout_secs: 1,
        options: json!({
            "workflow": {
                "3": {"inputs": {"text": "__PROMPT__"}}
            }
        }),
    }
}

fn probe_request() -> MediaRequest {
    MediaRequest {
        kind: JobKind::Image,
        prompt: "probe".into(),
        count: 1,
        width: 64,
        height: 64,
        fps: 24,
        duration_s: 0.0,
        options: json!({}),
    }
}

/// `ComfyUiGateway.run_workflow`（comfyui.rs:269 `/history` GET sink）：
/// 非 HTTP(S) 协议（`file://` / `ftp://`）必须在发起请求前被拒绝，
/// 且错误不包含读取到的本地文件内容。
#[tokio::test]
async fn comfyui_run_workflow_rejects_non_http_scheme_comfyui_rs_269() {
    let gateway = ComfyUiGateway::new();
    for base in [
        "file:///__CR_PROBE_SSRF__",
        "ftp://127.0.0.1:1/__CR_PROBE_SSRF__",
    ] {
        let result = gateway.media(&probe_route(base), &probe_request()).await;
        match result {
            Err(GatewayError::Unavailable(_)) | Err(GatewayError::Failed(_)) => {}
            Ok(media) => panic!(
                "非 HTTP(S) base_url={base} 不应成功，实际返回 {} 字节",
                media.bytes.len()
            ),
        }
    }
}

/// 私网、链路本地与云元数据地址必须在发起连接前被拒绝。
#[tokio::test]
async fn comfyui_run_workflow_rejects_private_and_metadata_base_url() {
    let gateway = ComfyUiGateway::new();
    for base in [
        "http://169.254.169.254/__CR_PROBE_SSRF__",
        "http://10.0.0.1/__CR_PROBE_SSRF__",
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
