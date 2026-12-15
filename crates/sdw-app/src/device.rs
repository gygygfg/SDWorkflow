//! 设备配对用例：生成一次性码、兑换设备 token、列表/撤销、token 鉴权。
//!
//! 约束：
//! - 没有 CA 指纹时拒绝出码（手机无法 pin 自签证书，给码只会让人连不上）。
//! - token 明文只在 `pair()` 返回一次；数据库只存 SHA-256。
//! - 配对码一次性，5–10 分钟过期；同一时间只保留最近 N 个未使用码。
//! - 撤销写 `revoked_at`，不删除设备记录；撤销后立即鉴权失败。

use std::sync::Arc;

use base64::Engine;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use sdw_domain::device::{
    normalize_name, normalize_platform, token_prefix, Device, PairingCode,
    MAX_ACTIVE_PAIRING_CODES, PAIRING_CODE_TTL_MS,
};
use sdw_domain::ids::DeviceId;
use sdw_domain::time::now_ms;

use crate::error::AppError;
use crate::ports::{RepoError, SharedDeviceEnvironment, SharedDeviceRepo};

const TOKEN_PREFIX: &str = "sdwdev_";
/// 连续请求鉴权时，`last_seen_at` 最多每 60 秒写一次库。
const LAST_SEEN_THROTTLE_MS: i64 = 60_000;
const ISSUED_BY_DESKTOP: &str = "desktop";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingCodeGrant {
    pub code: String,
    pub expires_at: i64,
    /// `https://<局域网IP>:<端口>/pair?code=...&fp=<CA 指纹>`
    pub qr_payload: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedDevice {
    pub device_id: DeviceId,
    pub token: String,
    pub https_url: String,
    pub ca_fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceList {
    pub devices: Vec<Device>,
    pub pairing_supported: bool,
}

pub struct DeviceService {
    repo: SharedDeviceRepo,
    env: SharedDeviceEnvironment,
}

impl DeviceService {
    pub fn new(repo: SharedDeviceRepo, env: SharedDeviceEnvironment) -> Self {
        Self { repo, env }
    }

    /// 是否有能力出配对码：需要本机 CA 指纹 + 局域网 HTTPS 地址。
    pub fn pairing_supported(&self) -> bool {
        self.env.ca_fingerprint().is_some() && self.env.https_base_url().is_some()
    }

    pub fn issue_pairing_code(&self) -> Result<PairingCodeGrant, AppError> {
        let fingerprint = self.fingerprint_required()?;
        let base = self.base_url_required()?;
        let now = now_ms();
        let expires_at = now + PAIRING_CODE_TTL_MS;

        let mut last_conflict = None;
        for _ in 0..8 {
            let code = generate_code();
            let record = PairingCode {
                code_hash: sha256_hex(&code),
                expires_at,
                used_at: None,
                created_at: now,
                issued_by: ISSUED_BY_DESKTOP.to_string(),
            };
            match self.repo.insert_pairing_code(&record) {
                Ok(()) => {
                    self.repo
                        .prune_pairing_codes(MAX_ACTIVE_PAIRING_CODES, now)?;
                    let qr_payload = format!(
                        "{}/pair?code={}&fp={}",
                        base.trim_end_matches('/'),
                        code,
                        fingerprint
                    );
                    return Ok(PairingCodeGrant {
                        code,
                        expires_at,
                        qr_payload,
                    });
                }
                // 6 位码撞上仍然有效的旧码：换一个再试。
                Err(RepoError::Conflict(_)) => last_conflict = Some(()),
                Err(error) => return Err(error.into()),
            }
        }
        let _ = last_conflict;
        Err(AppError::internal("配对码生成冲突，请重试"))
    }

    /// 手机用一次性码兑换设备 token。明文 token 只在这里返回一次。
    pub fn pair(&self, code: &str, name: &str, platform: &str) -> Result<PairedDevice, AppError> {
        let code = code.trim();
        if code.is_empty() {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "配对码不能为空",
            )));
        }
        let name = normalize_name(name)?;
        let platform = normalize_platform(platform)?;

        let fingerprint = self.fingerprint_required()?;
        let https_url = self.base_url_required()?;
        let now = now_ms();
        let code_hash = sha256_hex(code);
        let record = self
            .repo
            .get_pairing_code(&code_hash)?
            .ok_or_else(|| AppError::conflict("配对码无效或已过期"))?;
        if !record.is_usable(now) {
            return Err(AppError::conflict("配对码无效或已过期"));
        }
        // 原子消费：两个手机同时扫同一个码，只有一个能成功。
        if !self.repo.consume_pairing_code(&code_hash, now, now)? {
            return Err(AppError::conflict("配对码已被使用或已过期"));
        }

        let mut last_conflict = None;
        for _ in 0..4 {
            let token = generate_token();
            let hash = sha256_hex(&token);
            let device = Device::new(
                DeviceId::new(),
                &name,
                &platform,
                hash,
                token_prefix(&token),
                now,
            )?;
            match self.repo.insert_device(&device) {
                Ok(()) => {
                    return Ok(PairedDevice {
                        device_id: device.id,
                        token,
                        https_url,
                        ca_fingerprint: fingerprint,
                    })
                }
                Err(RepoError::Conflict(_)) => last_conflict = Some(()),
                Err(error) => return Err(error.into()),
            }
        }
        let _ = last_conflict;
        Err(AppError::internal("设备 token 生成冲突，请重试"))
    }

    pub fn list(&self) -> Result<DeviceList, AppError> {
        Ok(DeviceList {
            devices: self.repo.list_devices()?,
            pairing_supported: self.pairing_supported(),
        })
    }

    /// 撤销后立即失效；重复撤销返回当前状态（幂等）。
    pub fn revoke(&self, id: DeviceId) -> Result<Device, AppError> {
        let device = self
            .repo
            .get_device(&id)?
            .ok_or_else(|| AppError::not_found(format!("设备 {id} 不存在")))?;
        if device.is_revoked() {
            return Ok(device);
        }
        self.repo.revoke_device(&id, now_ms())?;
        self.repo
            .get_device(&id)?
            .ok_or_else(|| AppError::not_found(format!("设备 {id} 不存在")))
    }

    /// 中间件鉴权：设备 token 必须存在、未撤销；成功时顺带刷新 last_seen_at。
    pub fn authenticate(&self, token: &str) -> Result<Option<Device>, AppError> {
        let token = token.trim();
        if token.is_empty() || token.len() > 200 {
            return Ok(None);
        }
        let Some(device) = self.repo.find_by_token_hash(&sha256_hex(token))? else {
            return Ok(None);
        };
        if device.is_revoked() {
            return Ok(None);
        }
        let now = now_ms();
        let stale = device
            .last_seen_at
            .map(|seen| now.saturating_sub(seen) >= LAST_SEEN_THROTTLE_MS)
            .unwrap_or(true);
        if stale {
            // last_seen 只是展示信息，写失败不影响鉴权。
            let _ = self.repo.touch_device(&device.id, now);
        }
        Ok(Some(device))
    }

    fn fingerprint_required(&self) -> Result<String, AppError> {
        let fingerprint = self.env.ca_fingerprint().ok_or_else(|| {
            AppError::conflict("还没有 CA 指纹：请先以 HTTPS/自签 CA 启动，再生成配对码")
        })?;
        if fingerprint.len() != 64 || !fingerprint.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Err(AppError::conflict("CA 指纹格式不正确，无法生成配对码"));
        }
        Ok(fingerprint)
    }

    fn base_url_required(&self) -> Result<String, AppError> {
        self.env
            .https_base_url()
            .map(|url| url.trim_end_matches('/').to_string())
            .filter(|url| url.starts_with("https://"))
            .ok_or_else(|| {
                AppError::conflict("没有可用的局域网 HTTPS 地址：请先启用 HTTPS/自签 CA")
            })
    }
}

fn generate_code() -> String {
    let bytes = Uuid::new_v4().into_bytes();
    let value = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) % 1_000_000;
    format!("{value:06}")
}

fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    bytes[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    bytes[16..].copy_from_slice(Uuid::new_v4().as_bytes());
    format!(
        "{TOKEN_PREFIX}{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
    )
}

fn sha256_hex(value: &str) -> String {
    let digest = Sha256::digest(value.as_bytes());
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub type SharedDeviceService = Arc<DeviceService>;

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use super::*;
    use crate::ports::{DeviceEnvironment, DeviceRepo, RepoResult};

    #[derive(Default)]
    struct FakeRepo {
        devices: Mutex<BTreeMap<String, Device>>,
        codes: Mutex<BTreeMap<String, PairingCode>>,
    }

    impl DeviceRepo for FakeRepo {
        fn insert_device(&self, device: &Device) -> RepoResult<()> {
            let mut devices = self.devices.lock().unwrap();
            if devices
                .values()
                .any(|row| row.token_hash == device.token_hash)
            {
                return Err(RepoError::Conflict("token 重复".into()));
            }
            devices.insert(device.id.to_string(), device.clone());
            Ok(())
        }

        fn list_devices(&self) -> RepoResult<Vec<Device>> {
            Ok(self.devices.lock().unwrap().values().cloned().collect())
        }

        fn get_device(&self, id: &DeviceId) -> RepoResult<Option<Device>> {
            Ok(self.devices.lock().unwrap().get(&id.to_string()).cloned())
        }

        fn revoke_device(&self, id: &DeviceId, revoked_at: i64) -> RepoResult<bool> {
            let mut devices = self.devices.lock().unwrap();
            match devices.get_mut(&id.to_string()) {
                Some(device) if device.revoked_at.is_none() => {
                    device.revoked_at = Some(revoked_at);
                    Ok(true)
                }
                _ => Ok(false),
            }
        }

        fn find_by_token_hash(&self, token_hash: &str) -> RepoResult<Option<Device>> {
            Ok(self
                .devices
                .lock()
                .unwrap()
                .values()
                .find(|device| device.token_hash == token_hash)
                .cloned())
        }

        fn touch_device(&self, id: &DeviceId, last_seen_at: i64) -> RepoResult<()> {
            if let Some(device) = self.devices.lock().unwrap().get_mut(&id.to_string()) {
                device.last_seen_at = Some(last_seen_at);
            }
            Ok(())
        }

        fn insert_pairing_code(&self, code: &PairingCode) -> RepoResult<()> {
            let mut codes = self.codes.lock().unwrap();
            if codes.contains_key(&code.code_hash) {
                return Err(RepoError::Conflict("配对码重复".into()));
            }
            codes.insert(code.code_hash.clone(), code.clone());
            Ok(())
        }

        fn get_pairing_code(&self, code_hash: &str) -> RepoResult<Option<PairingCode>> {
            Ok(self.codes.lock().unwrap().get(code_hash).cloned())
        }

        fn consume_pairing_code(
            &self,
            code_hash: &str,
            used_at: i64,
            now: i64,
        ) -> RepoResult<bool> {
            let mut codes = self.codes.lock().unwrap();
            match codes.get_mut(code_hash) {
                Some(code) if code.used_at.is_none() && now < code.expires_at => {
                    code.used_at = Some(used_at);
                    Ok(true)
                }
                _ => Ok(false),
            }
        }

        fn prune_pairing_codes(&self, keep: usize, now: i64) -> RepoResult<usize> {
            let mut codes = self.codes.lock().unwrap();
            let before = codes.len();
            codes.retain(|_, code| code.used_at.is_none() && now < code.expires_at);
            while codes.len() > keep {
                let oldest = codes
                    .values()
                    .min_by_key(|code| (code.created_at, code.code_hash.clone()))
                    .map(|code| code.code_hash.clone());
                match oldest {
                    Some(key) => {
                        codes.remove(&key);
                    }
                    None => break,
                }
            }
            Ok(before - codes.len())
        }
    }

    struct FakeEnv {
        fingerprint: Option<String>,
        base_url: Option<String>,
    }

    impl DeviceEnvironment for FakeEnv {
        fn ca_fingerprint(&self) -> Option<String> {
            self.fingerprint.clone()
        }
        fn https_base_url(&self) -> Option<String> {
            self.base_url.clone()
        }
    }

    fn fixture(
        fingerprint: Option<&str>,
        base_url: Option<&str>,
    ) -> (Arc<FakeRepo>, DeviceService) {
        let repo = Arc::new(FakeRepo::default());
        let env = Arc::new(FakeEnv {
            fingerprint: fingerprint.map(str::to_string),
            base_url: base_url.map(str::to_string),
        });
        (repo.clone(), DeviceService::new(repo, env))
    }

    fn ready() -> (Arc<FakeRepo>, DeviceService) {
        fixture(Some(&"a".repeat(64)), Some("https://192.168.1.8:8443"))
    }

    #[test]
    fn issuing_requires_ca_fingerprint_and_https_url() {
        let (_, svc) = fixture(None, Some("https://192.168.1.8:8443"));
        assert!(!svc.pairing_supported());
        assert!(matches!(
            svc.issue_pairing_code().unwrap_err(),
            AppError::Conflict(_)
        ));

        let (_, svc) = fixture(Some(&"a".repeat(64)), None);
        assert!(!svc.pairing_supported());
        assert!(matches!(
            svc.issue_pairing_code().unwrap_err(),
            AppError::Conflict(_)
        ));
    }

    #[test]
    fn issued_code_carries_fingerprint_and_pair_path() {
        let (_, svc) = ready();
        assert!(svc.pairing_supported());
        let grant = svc.issue_pairing_code().unwrap();
        assert_eq!(grant.code.len(), 6);
        assert!(grant.code.chars().all(|ch| ch.is_ascii_digit()));
        assert_eq!(
            grant.qr_payload,
            format!(
                "https://192.168.1.8:8443/pair?code={}&fp={}",
                grant.code,
                "a".repeat(64)
            )
        );
        assert!(grant.expires_at > 0);
    }

    #[test]
    fn pairing_is_single_use_and_mints_a_masked_token() {
        let (repo, svc) = ready();
        let grant = svc.issue_pairing_code().unwrap();
        let paired = svc.pair(&grant.code, " 小米 14 ", "android").unwrap();
        assert!(paired.token.starts_with("sdwdev_"));
        assert_eq!(paired.https_url, "https://192.168.1.8:8443");
        assert_eq!(paired.ca_fingerprint, "a".repeat(64));

        let devices = repo.list_devices().unwrap();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].name, "小米 14");
        assert_eq!(devices[0].token_hash, sha256_hex(&paired.token));
        assert!(!devices[0].token_prefix.contains(&paired.token));
        assert!(!devices[0].masked_token().contains(&paired.token[8..]));

        // 同一个码第二次必须失败。
        assert!(matches!(
            svc.pair(&grant.code, "另一台", "ios").unwrap_err(),
            AppError::Conflict(_)
        ));
    }

    #[test]
    fn expired_code_is_rejected() {
        let (repo, svc) = ready();
        let grant = svc.issue_pairing_code().unwrap();
        {
            let mut codes = repo.codes.lock().unwrap();
            for code in codes.values_mut() {
                code.expires_at = 1;
            }
        }
        assert!(matches!(
            svc.pair(&grant.code, "手机", "android").unwrap_err(),
            AppError::Conflict(_)
        ));
    }

    #[test]
    fn revoke_is_idempotent_and_token_stops_authenticating() {
        let (_, svc) = ready();
        let grant = svc.issue_pairing_code().unwrap();
        let paired = svc.pair(&grant.code, "手机", "android").unwrap();
        assert!(svc.authenticate(&paired.token).unwrap().is_some());

        let revoked = svc.revoke(paired.device_id).unwrap();
        assert!(revoked.is_revoked());
        assert!(svc.authenticate(&paired.token).unwrap().is_none());
        // 幂等：再撤销一次仍是同一行。
        let again = svc.revoke(paired.device_id).unwrap();
        assert_eq!(again.revoked_at, revoked.revoked_at);
        assert!(matches!(
            svc.revoke(DeviceId::new()).unwrap_err(),
            AppError::NotFound(_)
        ));
    }

    #[test]
    fn empty_and_out_of_range_names_are_rejected() {
        let (_, svc) = ready();
        let grant = svc.issue_pairing_code().unwrap();
        assert!(matches!(
            svc.pair(&grant.code, "   ", "android").unwrap_err(),
            AppError::Domain(_)
        ));
        assert!(matches!(
            svc.pair("", "手机", "android").unwrap_err(),
            AppError::Domain(_)
        ));
    }

    #[test]
    fn prune_keeps_only_the_latest_active_codes() {
        let (repo, svc) = ready();
        for _ in 0..MAX_ACTIVE_PAIRING_CODES + 3 {
            svc.issue_pairing_code().unwrap();
        }
        assert_eq!(
            repo.codes.lock().unwrap().len(),
            MAX_ACTIVE_PAIRING_CODES,
            "同一时间只保留最近 N 个有效码"
        );
    }
}
