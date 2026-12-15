//! 设备与手机配对 DTO。
//!
//! 明文 token 只在 `PairDeviceResponse` 里出现一次；列表只返回打码前缀。

use serde::{Deserialize, Serialize};

use sdw_domain::device::Device;
use sdw_domain::ids::DeviceId;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PairingCodeResponse {
    /// 6 位数字，只在生成时返回一次。
    pub code: String,
    /// Unix 毫秒。
    pub expires_at: i64,
    /// 手机扫码/深链内容：`https://<IP>:<端口>/pair?code=...&fp=<CA 指纹>`。
    pub qr_payload: String,
    /// 公网中转就绪时的外网地址（`https://<link>.sdw.<zone>/`）；未就绪为 `None`。
    #[serde(default)]
    pub public_url: Option<String>,
    /// 同一内容的 SVG（前端直接当 data URL 显示，不引入二维码依赖）。
    pub qr_svg: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PairDeviceRequest {
    pub code: String,
    pub name: String,
    #[serde(default)]
    pub platform: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PairDeviceResponse {
    pub device_id: DeviceId,
    /// 明文设备 token；仅此一次返回，客户端负责安全保存。
    pub token: String,
    pub https_url: String,
    pub ca_fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct DeviceResponse {
    pub id: DeviceId,
    pub name: String,
    pub platform: String,
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
    pub revoked_at: Option<i64>,
    /// 打码后的 token 前缀，例如 `sdwdev_a…`；不返回完整 token。
    pub token_prefix: String,
}

impl From<&Device> for DeviceResponse {
    fn from(device: &Device) -> Self {
        Self {
            id: device.id,
            name: device.name.clone(),
            platform: device.platform.clone(),
            created_at: device.created_at,
            last_seen_at: device.last_seen_at,
            revoked_at: device.revoked_at,
            token_prefix: device.masked_token(),
        }
    }
}

impl From<Device> for DeviceResponse {
    fn from(device: Device) -> Self {
        DeviceResponse::from(&device)
    }
}

/// 公网中转状态（只给桌面本机看，公网入口一律 403）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct RelayStatusResponse {
    /// 是否已经拿到链路并启动公网监听。
    pub enabled: bool,
    /// 公网域名（不含协议）。
    pub host: String,
    /// 手机可用的外网地址；未启用为空。
    pub public_url: String,
    pub link_id: String,
    /// 本地公网监听（只绑回环，由 frpc 喂入）。
    pub listen: String,
    /// 监听是否真的起来了。
    pub listening: bool,
    /// frpc 进程是否在跑（不代表隧道一定通）。
    pub frpc_running: bool,
    /// frpc 最近一次动作/错误说明。
    pub frpc_note: String,
    /// 公网监听/frpc 启停错误。
    pub last_error: String,
    /// 跳板机做幂等用的安装 ID。
    pub machine_id: String,
    /// 端到端自检结果：真的经跳板机访问了一次自己。
    pub probe_ok: bool,
    /// 上次自检距今秒数；从未自检为 `None`。
    pub probe_checked_secs: Option<u64>,
    pub probe_latency_ms: u64,
    pub probe_error: String,
    /// 安装包是否带 enrollment 配置（能否自动申请）。
    pub enroll_configured: bool,
    pub enroll_error: String,
    pub frp_server: String,
    pub frp_port: u16,
    pub remote_port: u16,
}

/// 公网 P2P 状态（iroh 直连/relay）。
///
/// `enabled=false` 时 `reason` 如实说明原因（关闭 / 没拿到地址 / relay 不可达）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct P2pStatusResponse {
    pub enabled: bool,
    pub reason: String,
    /// 本机 EndpointId（公钥）；未启动为 `None`。
    #[serde(default)]
    pub endpoint_id: Option<String>,
    /// 当前使用的 relay 地址；纯直连/关闭为 `None`。
    #[serde(default)]
    pub relay: Option<String>,
    /// ticket 里的候选地址（relay + 直连）。
    #[serde(default)]
    pub addrs: Vec<String>,
}

/// 手机扫码/输入配对码后用来连电脑的 ticket（需要设备 token）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct P2pInfoResponse {
    pub enabled: bool,
    pub endpoint_id: String,
    #[serde(default)]
    pub relay: Option<String>,
    /// iroh `EndpointAddr` 原样结构（id + addrs）。
    pub ticket: serde_json::Value,
    #[serde(default)]
    pub uptime_secs: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn device_response_masks_the_token() {
        let mut device = Device::new(
            DeviceId::from_uuid(Uuid::nil()),
            "手机",
            "android",
            "hash",
            "sdwdev_a",
            1,
        )
        .unwrap();
        device.last_seen_at = Some(2);
        let response = DeviceResponse::from(device);
        assert_eq!(response.token_prefix, "sdwdev_a…");
        let json = serde_json::to_value(&response).unwrap();
        assert!(!json.to_string().contains("hash"));
        assert_eq!(json["token_prefix"], "sdwdev_a…");
        assert!(json["revoked_at"].is_null());
    }

    #[test]
    fn pair_request_defaults_platform_to_empty() {
        let request: PairDeviceRequest =
            serde_json::from_str(r#"{"code":"123456","name":"手机"}"#).unwrap();
        assert_eq!(request.platform, "");
    }

    #[test]
    fn p2p_status_reports_the_reason_when_disabled() {
        let status = P2pStatusResponse {
            enabled: false,
            reason: "已关闭（SDW_P2P=0）".into(),
            endpoint_id: None,
            relay: None,
            addrs: Vec::new(),
        };
        let json = serde_json::to_value(status).unwrap();
        assert_eq!(json["enabled"], false);
        assert!(json["reason"].as_str().unwrap().contains("SDW_P2P"));
        assert!(json["endpoint_id"].is_null());
    }
}
