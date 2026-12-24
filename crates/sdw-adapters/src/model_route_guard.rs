use std::net::IpAddr;

use sdw_app::ports::GatewayError;
use url::{Host, Url};

use crate::source_download::is_public_ip;

/// 校验模型端点或服务端返回的媒体 URL。
///
/// 本地模型（显式 loopback）是受支持的产品能力；除此之外只允许公网地址，
/// 拒绝私网、链路本地、元数据、未指定、组播、文档网段与带凭据的 URL。
pub(crate) async fn validate_model_url(raw: &str) -> Result<Url, GatewayError> {
    let url = Url::parse(raw.trim())
        .map_err(|error| GatewayError::Failed(format!("模型地址不合法: {error}")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(GatewayError::Failed(
            "模型地址协议不允许，只允许 http/https".into(),
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(GatewayError::Failed(
            "模型地址不允许携带用户名或密码".into(),
        ));
    }
    let port = url
        .port_or_known_default()
        .ok_or_else(|| GatewayError::Failed("模型地址缺少端口".into()))?;
    let addresses = match url
        .host()
        .ok_or_else(|| GatewayError::Failed("模型地址缺少主机".into()))?
    {
        Host::Ipv4(ip) => vec![IpAddr::V4(ip)],
        Host::Ipv6(ip) => vec![IpAddr::V6(ip)],
        Host::Domain(host) => tokio::net::lookup_host((host, port))
            .await
            .map_err(|error| GatewayError::Failed(format!("模型地址解析失败: {error}")))?
            .map(|address| address.ip())
            .collect(),
    };
    if addresses.is_empty() {
        return Err(GatewayError::Failed("模型地址没有可用 IP".into()));
    }
    if addresses
        .iter()
        .any(|address| !is_allowed_model_ip(*address))
    {
        return Err(GatewayError::Failed(
            "模型地址不允许访问私网、链路本地或元数据地址".into(),
        ));
    }
    Ok(url)
}

pub(crate) async fn validate_model_endpoint(raw: &str) -> Result<(), GatewayError> {
    validate_model_url(raw).await.map(|_| ())
}

fn is_allowed_model_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || is_public_ip(ip),
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
                || is_public_ip(ip)
        }
    }
}
