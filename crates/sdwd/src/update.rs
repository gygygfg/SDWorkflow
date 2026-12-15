//! 自动更新的服务层：缓存最近一次检查结果，串行化下载/安装。
//!
//! 真正的网络/验签/下载在 `sdw_adapters::UpdateClient`；这里只做状态与启动。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use sdw_adapters::{UpdateClient, UpdateError, UpdateInfo};
use sdw_contract::dto::{UpdateApplyResponse, UpdateStatusResponse};

pub struct UpdateService {
    client: Option<UpdateClient>,
    current: String,
    home: PathBuf,
    configured: bool,
    config_error: Option<(String, String)>,
    cache: Mutex<Option<UpdateInfo>>,
    last_error: Mutex<Option<(String, String)>>,
    apply_lock: tokio::sync::Mutex<()>,
}

impl UpdateService {
    pub fn from_env(home: PathBuf, current: impl Into<String>) -> Arc<Self> {
        let (configured, _) = UpdateClient::settings_from_env();
        let configured = configured.is_some();
        let (client, config_error) = match UpdateClient::from_env() {
            Ok(client) => (Some(client), None),
            Err(UpdateError::NotConfigured) => (None, None),
            Err(error) => (None, Some((error.to_string(), error.code().to_string()))),
        };
        Arc::new(Self {
            client,
            current: current.into(),
            home,
            configured,
            config_error,
            cache: Mutex::new(None),
            last_error: Mutex::new(None),
            apply_lock: tokio::sync::Mutex::new(()),
        })
    }

    pub fn status(&self) -> UpdateStatusResponse {
        let cache = self.cache.lock().ok().and_then(|value| value.clone());
        let error = self
            .last_error
            .lock()
            .ok()
            .and_then(|value| value.clone())
            .or_else(|| self.config_error.clone());
        let (error, error_code) = match error {
            Some((message, code)) => (Some(message), Some(code)),
            None => (None, None),
        };
        match cache {
            Some(info) => UpdateStatusResponse {
                current_version: self.current.clone(),
                configured: self.configured,
                available: info.available,
                latest_version: Some(info.latest_version),
                notes: (!info.notes.is_empty()).then_some(info.notes),
                published_at: (!info.published_at.is_empty()).then_some(info.published_at),
                checked_at_ms: Some(info.checked_at_ms),
                error,
                error_code,
            },
            None => UpdateStatusResponse {
                current_version: self.current.clone(),
                configured: self.configured,
                available: false,
                latest_version: None,
                notes: None,
                published_at: None,
                checked_at_ms: None,
                error,
                error_code,
            },
        }
    }

    /// 拉清单并缓存结果。网络/验签失败也会返回 status（error 字段非空）。
    pub async fn check(&self) -> UpdateStatusResponse {
        let Some(client) = self.client.as_ref() else {
            return self.status();
        };
        match client.check(&self.current).await {
            Ok(info) => {
                if let Ok(mut cache) = self.cache.lock() {
                    *cache = Some(info);
                }
                if let Ok(mut error) = self.last_error.lock() {
                    *error = None;
                }
            }
            Err(error) => {
                if let Ok(mut slot) = self.last_error.lock() {
                    *slot = Some((error.to_string(), error.code().to_string()));
                }
            }
        }
        self.status()
    }

    /// 重新检查、下载并校验安装包；Windows 上再启动 NSIS。
    pub async fn apply(&self, dry_run: bool) -> Result<UpdateApplyResponse, String> {
        let _guard = self.apply_lock.lock().await;
        let client = self
            .client
            .as_ref()
            .ok_or_else(|| self.apply_config_error())?;

        let info = client
            .check(&self.current)
            .await
            .map_err(|error| error.to_string())?;
        if !info.available {
            return Err(format!("已经是最新版本（{}）", info.current_version));
        }
        if let Ok(mut cache) = self.cache.lock() {
            *cache = Some(info.clone());
        }
        if let Ok(mut error) = self.last_error.lock() {
            *error = None;
        }

        let setup = client
            .download(&info, &self.home.join("updates"))
            .await
            .map_err(|error| error.to_string())?;
        let version = info.latest_version.clone();
        if dry_run {
            // dry-run 不装包，但仍报告签名状态；配置了指纹时同样会校验。
            let signature = crate::update_verify::inspect(&setup)?;
            return Ok(UpdateApplyResponse {
                started: false,
                dry_run: true,
                version,
                signature: signature.into(),
            });
        }

        #[cfg(windows)]
        {
            // 哈希只能证明「下载到的就是清单里写的」，这里再确认安装包确实由
            // 受信任证书签名；未签名/签名无效默认拒绝，避免把任意 exe 静默装进去。
            let signature = crate::update_verify::enforce(&setup)?;
            launch_installer(&setup).map_err(|error| format!("启动安装程序失败：{error}"))?;
            Ok(UpdateApplyResponse {
                started: true,
                dry_run: false,
                version,
                signature: signature.into(),
            })
        }
        #[cfg(not(windows))]
        {
            let _ = setup;
            Err("当前平台不支持自动安装（安装包已下载并校验，可用 --dry-run 查看）".into())
        }
    }

    fn apply_config_error(&self) -> String {
        match &self.config_error {
            Some((message, _)) => message.clone(),
            None => "更新源已关闭：未配置 SDW_UPDATE_URL（在 .env 中设置，显式设为空则关闭）".into(),
        }
    }
}

#[cfg(windows)]
fn launch_installer(setup: &std::path::Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;

    // 安装程序自己做 CloseRunningApp（托盘退出 + taskkill 兜底），所以这里
    // 只要脱离当前进程启动即可，不必等待它结束。
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    // 验收/服务场景里 updater 自己可能跑在 Job 对象里；不脱离的话安装器会在
    // updater 退出时被一起收掉（表现为 started=true 但什么都没装）。
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    let flags = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB;
    match std::process::Command::new(setup)
        .arg("/S")
        .creation_flags(flags)
        .spawn()
    {
        Ok(_) => Ok(()),
        // 少数环境不允许 breakaway：退回普通 detached，至少不会被当场杀掉。
        Err(_) => std::process::Command::new(setup)
            .arg("/S")
            .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
            .spawn()
            .map(|_| ()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_without_config_is_disabled() {
        // 显式空值 = 关闭；更新源只从 .env / 环境变量读取。
        std::env::set_var("SDW_UPDATE_URL", "");
        std::env::remove_var("SDW_UPDATE_PUBKEY");
        let service = UpdateService::from_env(std::env::temp_dir(), "2.0.0-alpha.1");
        let status = service.status();
        assert!(!status.configured);
        assert!(!status.available);
        assert!(status.latest_version.is_none());
    }
}
