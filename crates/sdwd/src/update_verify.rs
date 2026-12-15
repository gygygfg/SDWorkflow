//! Windows 安装包 Authenticode 校验。
//!
//! 更新链路的信任顺序：清单 Ed25519 签名 → 安装包 SHA-256 → 安装包 Authenticode。
//! 前两步保证「内容就是发布机发布的东西」，这里再确认「这个东西是签名者签的」，
//! 防止发布机被攻破或更新签名私钥泄露后还能静默装包。
//!
//! - 只有 `WinVerifyTrust` 返回 0 才算有效签名；未签名/签名损坏默认拒绝。
//! - 配置 `SDW_UPDATE_SIGNER_SHA256` 时，还会比对签名证书的 SHA-256 指纹
//!   （64 位十六进制，可带空格/冒号），指纹不对一律拒绝。
//! - 仅测试/本地环境可以 `SDW_UPDATE_ALLOW_UNSIGNED=1` 放行未签名包，日志会留痕。
//!   该开关不能写进安装包/默认配置，`scripts/windows/build-windows.sh` 会拒绝打包。
//! - 撤销检查用 `WTD_REVOKE_NONE`：离线/内网机器访问不到 CRL 时不能让更新直接失败；
//!   证书链本身仍由 WinVerifyTrust 校验。

use std::path::Path;

/// 签名校验结果（给响应/日志用）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SignatureReport {
    pub valid: bool,
    pub subject: Option<String>,
    pub sha256: Option<String>,
    pub error: Option<String>,
}

impl SignatureReport {
    /// 响应里的稳定标签：valid / unsigned / not_checked。
    pub fn label(&self) -> &'static str {
        if self.valid {
            "valid"
        } else {
            "unsigned"
        }
    }
}

/// 测试环境放行未签名安装包（默认关闭）。
pub fn allow_unsigned() -> bool {
    std::env::var("SDW_UPDATE_ALLOW_UNSIGNED")
        .map(|value| value.trim() == "1")
        .unwrap_or(false)
}

/// 可选的签名证书 SHA-256 指纹；配置了就必须匹配。
pub fn configured_signer() -> Result<Option<String>, String> {
    let Ok(raw) = std::env::var("SDW_UPDATE_SIGNER_SHA256") else {
        return Ok(None);
    };
    let normalized: String = raw
        .chars()
        .filter(|ch| !ch.is_ascii_whitespace() && *ch != ':' && *ch != '-')
        .collect::<String>()
        .to_ascii_lowercase();
    if normalized.is_empty() {
        return Ok(None);
    }
    if normalized.len() != 64 || !normalized.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err("SDW_UPDATE_SIGNER_SHA256 必须是 64 位十六进制".into());
    }
    Ok(Some(normalized))
}

/// 校验并执行策略；返回响应标签（valid / unsigned）。
///
/// 安装前调用：未签名默认拒绝，只有 `SDW_UPDATE_ALLOW_UNSIGNED=1` 才放行。
/// 失败信息直接给用户看，只暴露必要的 WIN32 错误码。
pub fn enforce(path: &Path) -> Result<&'static str, String> {
    evaluate(path, true)
}

/// dry-run 用：只检查并返回标签，不因为未签名而失败。
///
/// 配置了 `SDW_UPDATE_SIGNER_SHA256` 时指纹仍必须匹配，方便发布前验证。
pub fn inspect(path: &Path) -> Result<&'static str, String> {
    evaluate(path, false)
}

#[cfg(windows)]
fn evaluate(path: &Path, require_signature: bool) -> Result<&'static str, String> {
    let report = verify(path);
    let signer = configured_signer()?;
    if report.valid {
        if let Some(expected) = signer {
            let actual = report.sha256.clone().unwrap_or_default();
            if actual != expected {
                return Err(format!(
                    "安装包签名证书指纹不符（signer_mismatch）：期望 {expected}，实际 {}",
                    if actual.is_empty() {
                        "未知".to_string()
                    } else {
                        actual
                    }
                ));
            }
        }
        if require_signature {
            log_valid(&report);
        }
        return Ok("valid");
    }

    let detail = format!(
        "安装包未通过 Authenticode 签名校验：{}",
        report
            .error
            .clone()
            .unwrap_or_else(|| "没有有效签名".into())
    );
    // 配了指纹就等于要求签名，不允许用测试开关绕过。
    if signer.is_some() {
        return Err(detail);
    }
    if !require_signature {
        return Ok("unsigned");
    }
    if allow_unsigned() {
        crate::logging::log(
            crate::logging::Level::Warn,
            "update_unsigned_allowed",
            serde_json::json!({ "path": path.display().to_string(), "reason": report.error }),
        );
        return Ok("unsigned");
    }
    Err(format!(
        "{detail}（测试环境可设置 SDW_UPDATE_ALLOW_UNSIGNED=1 放行）"
    ))
}

#[cfg(not(windows))]
fn evaluate(path: &Path, _require_signature: bool) -> Result<&'static str, String> {
    let _ = path;
    Ok("not_checked")
}

#[cfg(windows)]
fn log_valid(report: &SignatureReport) {
    crate::logging::log(
        crate::logging::Level::Info,
        "update_signature_valid",
        serde_json::json!({
            "subject": report.subject,
            "sha256": report.sha256,
        }),
    );
}

/// 只做校验，不做策略（给测试/诊断用）。
#[cfg(windows)]
pub fn verify(path: &Path) -> SignatureReport {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    use windows_sys::Win32::Security::Cryptography::{CryptHashCertificate, CALG_SHA_256};
    use windows_sys::Win32::Security::WinTrust::{
        WTHelperGetProvCertFromChain, WTHelperGetProvSignerFromChain,
        WTHelperProvDataFromStateData, WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2,
        WINTRUST_DATA, WINTRUST_FILE_INFO, WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE,
        WTD_STATEACTION_VERIFY, WTD_UI_NONE,
    };

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut file_info = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: wide.as_ptr(),
        hFile: ptr::null_mut(),
        pgKnownSubject: ptr::null_mut(),
    };
    let mut data: WINTRUST_DATA = unsafe { std::mem::zeroed() };
    data.cbStruct = std::mem::size_of::<WINTRUST_DATA>() as u32;
    data.dwUIChoice = WTD_UI_NONE;
    data.fdwRevocationChecks = WTD_REVOKE_NONE;
    data.dwUnionChoice = WTD_CHOICE_FILE;
    data.Anonymous.pFile = &mut file_info;
    data.dwStateAction = WTD_STATEACTION_VERIFY;
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;

    let status = unsafe {
        WinVerifyTrust(
            ptr::null_mut(),
            &mut action,
            &mut data as *mut WINTRUST_DATA as *mut std::ffi::c_void,
        )
    };

    let mut report = SignatureReport {
        valid: status == 0,
        ..SignatureReport::default()
    };
    if status == 0 {
        unsafe {
            let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
            if !provider.is_null() {
                let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0);
                if !signer.is_null() {
                    let cert = WTHelperGetProvCertFromChain(signer, 0);
                    if !cert.is_null() && !(*cert).pCert.is_null() {
                        let context = (*cert).pCert;
                        report.subject = cert_subject(context);
                        let mut digest = [0u8; 32];
                        let mut digest_len = digest.len() as u32;
                        let ok = CryptHashCertificate(
                            0,
                            CALG_SHA_256,
                            0,
                            (*context).pbCertEncoded,
                            (*context).cbCertEncoded,
                            digest.as_mut_ptr(),
                            &mut digest_len,
                        );
                        if ok != 0 && digest_len as usize == digest.len() {
                            report.sha256 = Some(hex_lower(&digest));
                        }
                    }
                }
            }
        }
    } else {
        report.error = Some(format!(
            "{}（0x{:08X}）",
            trust_message(status),
            status as u32
        ));
    }

    // 释放 WinVerifyTrust 的 state data；失败也要关。
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    unsafe {
        WinVerifyTrust(
            ptr::null_mut(),
            &mut action,
            &mut data as *mut WINTRUST_DATA as *mut std::ffi::c_void,
        );
    }
    report
}

#[cfg(windows)]
fn cert_subject(
    context: *const windows_sys::Win32::Security::Cryptography::CERT_CONTEXT,
) -> Option<String> {
    use windows_sys::Win32::Security::Cryptography::{
        CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE,
    };

    unsafe {
        let len = CertGetNameStringW(
            context,
            CERT_NAME_SIMPLE_DISPLAY_TYPE,
            0,
            std::ptr::null(),
            std::ptr::null_mut(),
            0,
        );
        if len <= 1 {
            return None;
        }
        let mut buffer = vec![0u16; len as usize];
        let written = CertGetNameStringW(
            context,
            CERT_NAME_SIMPLE_DISPLAY_TYPE,
            0,
            std::ptr::null(),
            buffer.as_mut_ptr(),
            len,
        );
        if written <= 1 {
            return None;
        }
        let end = (written as usize).saturating_sub(1).min(buffer.len());
        Some(String::from_utf16_lossy(&buffer[..end]))
    }
}

#[cfg(windows)]
fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[cfg(windows)]
fn trust_message(status: i32) -> &'static str {
    match status as u32 {
        0x800B_0100 => "没有签名",
        0x800B_0101 => "证书已过期",
        0x800B_0109 => "证书链不受信任",
        0x800B_010A => "证书链构建失败",
        0x800B_010C => "证书已被吊销",
        0x800B_0110 => "签名者证书用途不对（需要 Code Signing）",
        0x8009_6010 => "签名摘要不匹配（文件被改动）",
        0x800B_0004 => "签名者不受信任",
        0x800B_000B => "文件格式不支持签名校验",
        _ => "签名校验失败",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signer_pin_normalizes_and_validates() {
        std::env::set_var("SDW_UPDATE_SIGNER_SHA256", "AA:BB");
        assert!(configured_signer().is_err());
        std::env::set_var("SDW_UPDATE_SIGNER_SHA256", "  ");
        assert_eq!(configured_signer().unwrap(), None);
        let hex = "AB".repeat(32);
        let spaced = hex
            .as_bytes()
            .chunks(2)
            .map(|chunk| String::from_utf8_lossy(chunk).to_string())
            .collect::<Vec<_>>()
            .join(":");
        std::env::set_var("SDW_UPDATE_SIGNER_SHA256", spaced);
        assert_eq!(configured_signer().unwrap(), Some(hex.to_ascii_lowercase()));
        std::env::remove_var("SDW_UPDATE_SIGNER_SHA256");
        assert_eq!(configured_signer().unwrap(), None);
    }

    #[test]
    fn allow_unsigned_requires_explicit_one() {
        std::env::remove_var("SDW_UPDATE_ALLOW_UNSIGNED");
        assert!(!allow_unsigned());
        std::env::set_var("SDW_UPDATE_ALLOW_UNSIGNED", "true");
        assert!(!allow_unsigned());
        std::env::set_var("SDW_UPDATE_ALLOW_UNSIGNED", "1");
        assert!(allow_unsigned());
        std::env::remove_var("SDW_UPDATE_ALLOW_UNSIGNED");
    }
}
