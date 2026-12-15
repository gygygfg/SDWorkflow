//! 设备配对需要知道本机 CA 指纹与 HTTPS 局域网地址。
//!
//! 指纹来自 `$SDW_HOME/tls/fingerprint.txt`（自签 CA 才有；外部证书模式没有
//! 可 pin 的 CA，因此配对会如实拒绝）。端口由启动时的 TLS 配置决定。

use std::path::PathBuf;

use sdw_app::ports::DeviceEnvironment;

pub struct LocalDeviceEnvironment {
    home: PathBuf,
    https_port: Option<u16>,
}

impl LocalDeviceEnvironment {
    pub fn new(home: PathBuf, https_port: Option<u16>) -> Self {
        Self { home, https_port }
    }
}

impl DeviceEnvironment for LocalDeviceEnvironment {
    fn ca_fingerprint(&self) -> Option<String> {
        crate::tls::read_fingerprint(&self.home)
    }

    fn https_base_url(&self) -> Option<String> {
        let port = self.https_port?;
        // 优先局域网 IPv4；探测不到时退回主机名（SAN 里已经包含）。
        let host = crate::tls::lan_ipv4()
            .or_else(crate::tls::ascii_hostname)
            .unwrap_or_else(|| "127.0.0.1".to_string());
        Some(format!("https://{host}:{port}"))
    }
}
