//! 素材源下载器：只允许公网 http/https，带大小上限和逐跳 SSRF 校验。
//!
//! 安全规则：
//! - 只接受 http/https，禁止 userinfo，只允许 80/443 端口；
//! - 解析出的 IP 必须是公网（拒绝 loopback/私网/链路本地/元数据地址）；
//! - 每一跳重定向都重新校验；用 `resolve` 把域名钉到已校验 IP，降低 DNS rebinding；
//! - 流式读取并在超过上限时中止，避免大文件打爆内存。

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use futures_util::StreamExt;
use url::Url;

use sdw_app::ports::{DownloadedSource, SourceDownloader};

/// 最多跟随 3 次重定向。
const MAX_REDIRECTS: usize = 3;

pub struct HttpSourceDownloader;

impl Default for HttpSourceDownloader {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpSourceDownloader {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait::async_trait]
impl SourceDownloader for HttpSourceDownloader {
    async fn download(&self, url: &str, max_bytes: u64) -> Result<DownloadedSource, String> {
        let mut current = Url::parse(url).map_err(|e| format!("下载地址不合法: {e}"))?;
        for _ in 0..=MAX_REDIRECTS {
            let ip = resolve_public(&current).await?;
            let response = fetch(&current, ip).await?;
            if response.status().is_redirection() {
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|value| value.to_str().ok())
                    .ok_or_else(|| "重定向缺少 Location".to_string())?;
                current = current
                    .join(location)
                    .map_err(|e| format!("重定向地址不合法: {e}"))?;
                continue;
            }
            if !response.status().is_success() {
                return Err(format!("下载 HTTP {}", response.status()));
            }
            if let Some(length) = response.content_length() {
                if length > max_bytes {
                    return Err(format!("文件 {} 字节，超过上限 {} 字节", length, max_bytes));
                }
            }
            let mime = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .map(|value| value.split(';').next().unwrap_or("").trim().to_string())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "application/octet-stream".into());
            let disposition = response
                .headers()
                .get(reqwest::header::CONTENT_DISPOSITION)
                .and_then(|value| value.to_str().ok());
            let filename = filename_from(disposition, &current);

            let mut bytes = Vec::new();
            let mut stream = response.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.map_err(|e| format!("读取下载内容失败: {e}"))?;
                if bytes.len() as u64 + chunk.len() as u64 > max_bytes {
                    return Err(format!("下载超过上限 {max_bytes} 字节"));
                }
                bytes.extend_from_slice(&chunk);
            }
            if bytes.is_empty() {
                return Err("下载内容为空".into());
            }
            return Ok(DownloadedSource {
                bytes,
                mime,
                filename,
            });
        }
        Err("重定向次数过多".into())
    }
}

async fn fetch(url: &Url, ip: IpAddr) -> Result<reqwest::Response, String> {
    let host = url
        .host_str()
        .ok_or_else(|| "下载地址缺少主机".to_string())?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| "下载地址缺少端口".to_string())?;
    let mut builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("SDWorkflow/2 source-fetch");
    if host.parse::<IpAddr>().is_err() {
        builder = builder.resolve(host, SocketAddr::new(ip, port));
    }
    let client = builder
        .build()
        .map_err(|e| format!("下载客户端初始化失败: {e}"))?;
    client
        .get(url.clone())
        .send()
        .await
        .map_err(|e| format!("下载请求失败: {e}"))
}

/// 校验协议/端口并返回一个已确认的公网 IP。
async fn resolve_public(url: &Url) -> Result<IpAddr, String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err("只允许 http/https 下载".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("下载地址不能带用户名/密码".into());
    }
    let host = url
        .host_str()
        .ok_or_else(|| "下载地址缺少主机".to_string())?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| "下载地址缺少端口".to_string())?;
    if port != 80 && port != 443 {
        return Err("只允许 80/443 端口".into());
    }
    let addrs = tokio::net::lookup_host((host, port))
        .await
        .map_err(|e| format!("域名解析失败: {e}"))?;
    for addr in addrs {
        if is_public_ip(addr.ip()) {
            return Ok(addr.ip());
        }
    }
    Err("目标地址只允许公网".into())
}

pub(crate) fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public_v4(v4);
            }
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || v6.is_unique_local()
                || v6.is_unicast_link_local())
        }
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_documentation())
}

fn filename_from(disposition: Option<&str>, url: &Url) -> String {
    let from_header = disposition.and_then(|value| {
        value.split(';').find_map(|part| {
            let part = part.trim();
            part.strip_prefix("filename=")
                .map(|name| name.trim_matches('"').trim().to_string())
        })
    });
    let raw = from_header
        .filter(|name| !name.is_empty())
        .or_else(|| {
            url.path_segments()
                .and_then(|mut segments| segments.next_back())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "download".into());
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("download").trim();
    let safe: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .take(120)
        .collect();
    if safe.trim_matches('.').is_empty() {
        "download".into()
    } else {
        safe
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(value: &str) -> Url {
        Url::parse(value).unwrap()
    }

    #[tokio::test]
    async fn rejects_private_and_metadata_addresses() {
        for value in [
            "http://127.0.0.1/x.png",
            "http://10.0.0.1/x.png",
            "http://192.168.1.2/x.png",
            "http://169.254.169.254/latest/meta-data",
            "http://[::1]/x.png",
            "http://[fe80::1]/x.png",
            "http://[fc00::1]/x.png",
            "http://224.0.0.1/x.png",
            "http://0.0.0.0/x.png",
        ] {
            let error = resolve_public(&url(value)).await.unwrap_err();
            assert!(
                error.contains("公网") || error.contains("解析失败"),
                "{value}: {error}"
            );
        }
    }

    #[tokio::test]
    async fn rejects_bad_scheme_userinfo_and_ports() {
        assert!(resolve_public(&url("file:///etc/passwd")).await.is_err());
        assert!(resolve_public(&url("ftp://93.184.216.34/x"))
            .await
            .unwrap_err()
            .contains("http"));
        assert!(resolve_public(&url("http://user@93.184.216.34/x"))
            .await
            .unwrap_err()
            .contains("用户名"));
        assert_eq!(
            resolve_public(&url("http://93.184.216.34:8080/x"))
                .await
                .unwrap_err(),
            "只允许 80/443 端口"
        );
    }

    #[tokio::test]
    async fn accepts_public_literal() {
        assert_eq!(
            resolve_public(&url("https://93.184.216.34/x.png"))
                .await
                .unwrap(),
            "93.184.216.34".parse::<IpAddr>().unwrap()
        );
    }

    #[test]
    fn public_ip_filter_covers_v4_and_v6() {
        assert!(is_public_ip("93.184.216.34".parse().unwrap()));
        assert!(is_public_ip("2606:4700:4700::1111".parse().unwrap()));
        assert!(!is_public_ip("127.0.0.1".parse().unwrap()));
        assert!(!is_public_ip("::ffff:10.0.0.1".parse().unwrap()));
        assert!(!is_public_ip("fe80::1".parse().unwrap()));
    }

    #[test]
    fn filename_prefers_header_and_stays_flat() {
        assert_eq!(
            filename_from(
                Some("attachment; filename=\"sunset.jpg\""),
                &url("https://a/b")
            ),
            "sunset.jpg"
        );
        assert_eq!(
            filename_from(None, &url("https://a/path/photo.png?x=1")),
            "photo.png"
        );
        assert_eq!(filename_from(None, &url("https://a/path/")), "download");
        assert_eq!(
            filename_from(
                Some("attachment; filename=\"../../etc/passwd\""),
                &url("https://a/")
            ),
            "passwd"
        );
    }
}
