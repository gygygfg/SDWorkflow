//! 设备与手机配对：设备 token 只存哈希，配对码一次性。
//!
//! 这一层只有纯规则：
//! - 设备名/平台名的长度与去空白；
//! - 配对码是否仍可用（未使用、未过期）；
//! - token 前缀（列表里只回显打码前缀，明文只在配对成功那一次返回）。

use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ids::DeviceId;

pub const MAX_DEVICE_NAME_CHARS: usize = 60;
pub const MAX_PLATFORM_CHARS: usize = 40;
/// 配对码有效期：10 分钟。
pub const PAIRING_CODE_TTL_MS: i64 = 10 * 60 * 1000;
/// 同一时间最多保留的未使用配对码数量；更早的会被清理。
pub const MAX_ACTIVE_PAIRING_CODES: usize = 5;
/// 列表里回显的 token 前缀长度（不含省略号）。
pub const TOKEN_PREFIX_CHARS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Device {
    pub id: DeviceId,
    pub name: String,
    pub platform: String,
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
    pub revoked_at: Option<i64>,
    /// SHA-256(明文 token) 的小写 hex；明文从不落库。
    pub token_hash: String,
    /// 明文 token 的前若干位，只用于列表识别。
    pub token_prefix: String,
}

impl Device {
    pub fn new(
        id: DeviceId,
        name: &str,
        platform: &str,
        token_hash: impl Into<String>,
        token_prefix: impl Into<String>,
        now: i64,
    ) -> Result<Self, DomainError> {
        Ok(Self {
            id,
            name: normalize_name(name)?,
            platform: normalize_platform(platform)?,
            created_at: now,
            last_seen_at: None,
            revoked_at: None,
            token_hash: token_hash.into(),
            token_prefix: token_prefix.into(),
        })
    }

    pub fn is_revoked(&self) -> bool {
        self.revoked_at.is_some()
    }

    /// 列表展示用：前缀 + 省略号，绝不返回完整 token。
    pub fn masked_token(&self) -> String {
        format!("{}…", self.token_prefix)
    }
}

/// 一次性配对码记录。`code_hash` 是主键；明文只在生成接口返回一次。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PairingCode {
    pub code_hash: String,
    pub expires_at: i64,
    pub used_at: Option<i64>,
    pub created_at: i64,
    pub issued_by: String,
}

impl PairingCode {
    /// 未使用且未过期才可用。
    pub fn is_usable(&self, now: i64) -> bool {
        self.used_at.is_none() && now < self.expires_at
    }
}

pub fn normalize_name(raw: &str) -> Result<String, DomainError> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(DomainError::validation("设备名不能为空"));
    }
    if name.chars().count() > MAX_DEVICE_NAME_CHARS {
        return Err(DomainError::validation(format!(
            "设备名最多 {MAX_DEVICE_NAME_CHARS} 字"
        )));
    }
    Ok(name.to_string())
}

/// 平台留空时记为 `unknown`，但不能是无意义的长字符串。
pub fn normalize_platform(raw: &str) -> Result<String, DomainError> {
    let platform = raw.trim();
    if platform.is_empty() {
        return Ok("unknown".to_string());
    }
    if platform.chars().count() > MAX_PLATFORM_CHARS {
        return Err(DomainError::validation(format!(
            "平台标识最多 {MAX_PLATFORM_CHARS} 字"
        )));
    }
    Ok(platform.to_string())
}

/// 明文 token 的前 `TOKEN_PREFIX_CHARS` 个字符；token 太短时原样返回。
pub fn token_prefix(token: &str) -> String {
    token.chars().take(TOKEN_PREFIX_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device() -> Device {
        Device::new(
            DeviceId::new(),
            "  小米 14  ",
            " android ",
            "hash",
            "sdwdev_a",
            1,
        )
        .unwrap()
    }

    #[test]
    fn device_names_are_trimmed_and_validated() {
        let device = device();
        assert_eq!(device.name, "小米 14");
        assert_eq!(device.platform, "android");
        assert!(normalize_name("   ").is_err());
        assert!(normalize_name(&"x".repeat(MAX_DEVICE_NAME_CHARS + 1)).is_err());
        assert_eq!(normalize_platform("").unwrap(), "unknown");
        assert!(normalize_platform(&"x".repeat(MAX_PLATFORM_CHARS + 1)).is_err());
    }

    #[test]
    fn pairing_code_requires_unused_and_unexpired() {
        let code = PairingCode {
            code_hash: "h".into(),
            expires_at: 1_000,
            used_at: None,
            created_at: 1,
            issued_by: "desktop".into(),
        };
        assert!(code.is_usable(999));
        assert!(!code.is_usable(1_000));
        let mut used = code.clone();
        used.used_at = Some(5);
        assert!(!used.is_usable(500));
    }

    #[test]
    fn token_prefix_is_bounded_and_masked() {
        let token = "sdwdev_abcdefghijklmnop";
        assert_eq!(token_prefix(token), "sdwdev_a");
        let device = device();
        assert_eq!(device.masked_token(), "sdwdev_a…");
        assert!(!device.masked_token().contains("abcdefghijklmnop"));
        assert!(!device.is_revoked());
    }
}
