//! 自动更新的服务层：缓存最近一次检查结果，串行化下载/安装。
//!
//! 真正的网络/验签/下载在 `sdw_adapters::UpdateClient`；这里只做状态与启动。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use sdw_adapters::{MobileUpdatePackage, UpdateClient, UpdateError, UpdateInfo};
use sdw_contract::dto::{UpdateApplyResponse, UpdateMobilePackageResponse, UpdateStatusResponse};

/// 静默安装参数：`/SDWAUTOSTART` 让安装器在新版本落盘后自行拉起桌面端。
/// 旧 sdwd 进程会被覆盖前的 CloseRunningApp 结束，不能依赖旧进程里的线程重启。
#[cfg(any(windows, test))]
const UPDATE_INSTALLER_ARGS: [&str; 2] = ["/S", "/SDWAUTOSTART"];

pub struct UpdateService {
    client: Option<UpdateClient>,
    current: String,
    current_build_at: String,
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
            current_build_at: crate::bootstrap::BUILD_AT.to_string(),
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
                mobile: info.mobile.as_ref().map(mobile_response),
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
                mobile: None,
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
            Ok(mut info) => {
                filter_stale_build_manifest(&mut info, &self.current_build_at);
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

        let mut info = client
            .check(&self.current)
            .await
            .map_err(|error| error.to_string())?;
        filter_stale_build_manifest(&mut info, &self.current_build_at);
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
            let signature = crate::update_verify::inspect(&setup, info.signer_sha256.as_deref())?;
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
            let signature = crate::update_verify::enforce(&setup, info.signer_sha256.as_deref())?;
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

    /// 校验并返回清单中的 Android 安装包信息。
    ///
    /// 移动端只接受经过桌面端公钥验签的清单，避免它在未验签的地址上直接下载安装。
    pub async fn apply_mobile(&self) -> Result<UpdateApplyResponse, String> {
        let mobile = self.verified_mobile_package().await?;
        Ok(UpdateApplyResponse {
            started: false,
            dry_run: false,
            version: mobile.version,
            signature: "manifest_verified".into(),
        })
    }

    /// 下载、校验并返回移动端 APK；仅由已认证的桌面服务接口调用。
    pub async fn mobile_apk(&self) -> Result<(String, Vec<u8>), String> {
        let mobile = self.verified_mobile_package().await?;
        let client = self
            .client
            .as_ref()
            .ok_or_else(|| self.apply_config_error())?;
        let path = client
            .download_mobile(&mobile, &self.home.join("updates"))
            .await
            .map_err(|error| format!("下载移动端安装包失败：{error}"))?;
        let bytes = tokio::fs::read(&path)
            .await
            .map_err(|error| format!("读取移动端安装包失败：{error}"))?;
        Ok((mobile.version, bytes))
    }

    async fn verified_mobile_package(&self) -> Result<sdw_adapters::MobileUpdatePackage, String> {
        let client = self
            .client
            .as_ref()
            .ok_or_else(|| self.apply_config_error())?;
        if !client.requires_manifest_signature() {
            return Err(
                "移动端更新必须启用桌面端公钥校验（请在 .env 配置 SDW_UPDATE_PUBKEY）".into(),
            );
        }
        let status = self.check().await;
        if let Some(error) = status.error {
            return Err(format!("桌面端更新校验失败：{error}"));
        }
        let mobile = status
            .mobile
            .map(|package| sdw_adapters::MobileUpdatePackage {
                version: package.version,
                url: package.url,
                sha256: package.sha256,
                size: package.size,
            })
            .ok_or_else(|| "更新清单里没有移动端安装包".to_string())?;
        Ok(mobile)
    }

    fn apply_config_error(&self) -> String {
        match &self.config_error {
            Some((message, _)) => message.clone(),
            None => {
                "更新源已关闭：未配置 SDW_UPDATE_URL（在 .env 中设置，显式设为空则关闭）".into()
            }
        }
    }
}

fn mobile_response(package: &MobileUpdatePackage) -> UpdateMobilePackageResponse {
    UpdateMobilePackageResponse {
        version: package.version.clone(),
        url: package.url.clone(),
        sha256: package.sha256.clone(),
        size: package.size,
    }
}

fn base_version(version: &str) -> &str {
    version.split('+').next().unwrap_or(version)
}

fn has_build_metadata(version: &str) -> bool {
    version
        .split_once('+')
        .is_some_and(|(_, build)| !build.is_empty())
}

fn is_utc_iso_stamp(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 20
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[10] == b'T'
        && bytes[13] == b':'
        && bytes[16] == b':'
        && bytes[19] == b'Z'
}

/// 同一基础版本下，清单的 build metadata 只是随机打包哈希，不能判断先后。
/// 如果清单发布时间早于当前二进制的构建时间，它就是旧清单，不能提示「有新版本」。
fn filter_stale_build_manifest(info: &mut UpdateInfo, current_build_at: &str) {
    if !info.available || !is_utc_iso_stamp(current_build_at.trim()) {
        return;
    }
    if base_version(&info.latest_version) != base_version(&info.current_version)
        || !has_build_metadata(&info.latest_version)
        || !has_build_metadata(&info.current_version)
    {
        return;
    }
    let published = info.published_at.trim();
    if is_utc_iso_stamp(published) && published < current_build_at.trim() {
        info.available = false;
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
        .args(UPDATE_INSTALLER_ARGS)
        .creation_flags(flags)
        .spawn()
    {
        Ok(_) => Ok(()),
        // 少数环境不允许 breakaway：退回普通 detached，至少不会被当场杀掉。
        Err(_) => std::process::Command::new(setup)
            .args(UPDATE_INSTALLER_ARGS)
            .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
            .spawn()
            .map(|_| ()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn mobile_apply_requires_desktop_manifest_signature_verification() {
        let client =
            UpdateClient::with_options("https://updates.example/manifest.json", None, false, 1024)
                .unwrap();
        let service = UpdateService {
            client: Some(client),
            current: "2.0.0-alpha.1".into(),
            current_build_at: "2026-12-24T00:00:00Z".into(),
            home: std::env::temp_dir(),
            configured: true,
            config_error: None,
            cache: Mutex::new(None),
            last_error: Mutex::new(None),
            apply_lock: tokio::sync::Mutex::new(()),
        };
        let error = service.apply_mobile().await.unwrap_err();
        assert!(
            error.contains("SDW_UPDATE_PUBKEY"),
            "未启用桌面端公钥时不能直接下载安装移动端更新：{error}"
        );
    }

    #[test]
    fn installer_is_launched_with_silent_autostart() {
        assert_eq!(UPDATE_INSTALLER_ARGS, ["/S", "/SDWAUTOSTART"]);
    }

    fn update_info(current: &str, latest: &str, published_at: &str) -> UpdateInfo {
        UpdateInfo {
            current_version: current.into(),
            latest_version: latest.into(),
            available: true,
            notes: String::new(),
            published_at: published_at.into(),
            url: "https://example.com/setup.exe".into(),
            sha256: "0".repeat(64),
            size: 1,
            signer_sha256: None,
            mobile: None,
            checked_at_ms: 0,
        }
    }

    #[test]
    fn stale_build_manifest_does_not_look_newer_than_current_binary() {
        let mut stale = update_info(
            "2.0.0-alpha.1+sdworkflow.ffffffff",
            "2.0.0-alpha.1+sdworkflow.11111111",
            "2026-12-13T10:36:16Z",
        );
        filter_stale_build_manifest(&mut stale, "2026-12-21T03:50:00Z");
        assert!(!stale.available);

        let mut fresh = update_info(
            "2.0.0-alpha.1+sdworkflow.ffffffff",
            "2.0.0-alpha.1+sdworkflow.11111111",
            "2026-12-21T04:00:00Z",
        );
        filter_stale_build_manifest(&mut fresh, "2026-12-21T03:50:00Z");
        assert!(fresh.available);

        let mut major = update_info(
            "2.0.0-alpha.1+sdworkflow.ffffffff",
            "2.1.0+sdworkflow.11111111",
            "2026-12-13T10:36:16Z",
        );
        filter_stale_build_manifest(&mut major, "2026-12-21T03:50:00Z");
        assert!(major.available);
    }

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

    #[test]
    fn status_exposes_the_mobile_package_independently() {
        let service = UpdateService::from_env(std::env::temp_dir(), "2.0.0-alpha.1");
        let mut info = update_info("2.0.0-alpha.1", "2.0.0-alpha.1", "2026-12-21T04:00:00Z");
        info.available = false;
        info.mobile = Some(MobileUpdatePackage {
            version: "2.0.0-alpha.1".into(),
            url: "https://updates.example/SDWorkflow-mobile.apk".into(),
            sha256: "a".repeat(64),
            size: 2048,
        });
        *service.cache.lock().unwrap() = Some(info);
        let status = service.status();
        assert!(!status.available);
        let mobile = status.mobile.expect("mobile package");
        assert_eq!(mobile.version, "2.0.0-alpha.1");
        assert_eq!(mobile.size, 2048);
    }
}
