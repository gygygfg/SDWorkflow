//! Windows 安装包 Authenticode 校验。
//!
//! 更新链路的信任顺序：清单 Ed25519 签名 → 安装包 SHA-256 → 安装包 Authenticode。
//! 前两步保证「内容就是发布机发布的东西」，这里再确认「这个东西是签名者签的」，
//! 防止发布机被攻破或更新签名私钥泄露后还能静默装包。
//!
//! - 只有 `WinVerifyTrust` 返回 0 才算有效签名；未签名/签名损坏默认拒绝。
//! - 配置 `SDW_UPDATE_SIGNER_SHA256` 时，还会比对签名证书的 SHA-256 指纹
//!   （64 位十六进制，可带空格/冒号），指纹不对一律拒绝。
//! - 自签测试证书不在系统信任链里时，`WinVerifyTrust` 会返回
//!   `CERT_E_UNTRUSTEDROOT`。如果已签名清单（或 `SDW_UPDATE_SIGNER_SHA256`）
//!   固定了签名证书指纹，则改用独立的密码学校验：PKCS#7 签名、PE 摘要、
//!   证书有效期/EKU 全部通过，且叶子证书指纹与固定值一致才放行；
//!   摘要被改、未签名、指纹不符仍然拒绝。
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
    /// WinVerifyTrust 的原始状态码，便于区分「仅证书链不受信任」与摘要错误。
    pub status: Option<u32>,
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

    /// 证书链不受信任（自签根/未知 CA），但签名结构与摘要可能完整。
    #[cfg(windows)]
    fn chain_untrusted(&self) -> bool {
        matches!(self.status, Some(code) if code == 0x800B_0109 || code == 0x800B_010A)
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
    normalize_hex(&raw, "SDW_UPDATE_SIGNER_SHA256")
}

fn normalize_hex(raw: &str, field: &str) -> Result<Option<String>, String> {
    let normalized: String = raw
        .chars()
        .filter(|ch| !ch.is_ascii_whitespace() && *ch != ':' && *ch != '-')
        .collect::<String>()
        .to_ascii_lowercase();
    if normalized.is_empty() {
        return Ok(None);
    }
    if normalized.len() != 64 || !normalized.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err(format!("{field} 必须是 64 位十六进制"));
    }
    Ok(Some(normalized))
}

/// 校验并执行策略；返回响应标签（valid / unsigned）。
///
/// 安装前调用：未签名默认拒绝，只有 `SDW_UPDATE_ALLOW_UNSIGNED=1` 才放行。
/// 失败信息直接给用户看，只暴露必要的 WIN32 错误码。
pub fn enforce(path: &Path, manifest_signer: Option<&str>) -> Result<&'static str, String> {
    evaluate(path, true, manifest_signer)
}

/// dry-run 用：只检查并返回标签，不因为未签名而失败。
///
/// 配置了 `SDW_UPDATE_SIGNER_SHA256` 时指纹仍必须匹配，方便发布前验证。
pub fn inspect(path: &Path, manifest_signer: Option<&str>) -> Result<&'static str, String> {
    evaluate(path, false, manifest_signer)
}

#[cfg(windows)]
fn evaluate(
    path: &Path,
    require_signature: bool,
    manifest_signer: Option<&str>,
) -> Result<&'static str, String> {
    let env_signer = configured_signer()?;
    let manifest_signer = manifest_signer
        .map(|raw| normalize_hex(raw, "清单 signer_sha256"))
        .transpose()?
        .flatten();
    let report = verify(path);
    if report.valid {
        let actual = report.sha256.clone().unwrap_or_default();
        for expected in [env_signer.as_deref(), manifest_signer.as_deref()]
            .into_iter()
            .flatten()
        {
            if actual != expected {
                return Err(signer_mismatch(expected, &actual));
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

    // 证书链不受信任时，只要清单/环境变量固定了签名证书指纹，就做一次
    // 不依赖系统根证书的完整密码学校验（PKCS#7 + PE 摘要 + 有效期/EKU + 指纹）。
    if report.chain_untrusted() && (env_signer.is_some() || manifest_signer.is_some()) {
        let actual = verify_pinned_authenticode(path).map_err(|error| {
            format!(
                "安装包未通过 Authenticode 签名校验：{error}（系统校验：{}）",
                report
                    .error
                    .clone()
                    .unwrap_or_else(|| "证书链不受信任".into())
            )
        })?;
        for expected in [env_signer.as_deref(), manifest_signer.as_deref()]
            .into_iter()
            .flatten()
        {
            if actual != expected {
                return Err(signer_mismatch(expected, &actual));
            }
        }
        log_pinned(&actual, &report);
        return Ok("valid");
    }

    // 配了指纹就等于要求签名，不允许用测试开关绕过。
    if env_signer.is_some() || manifest_signer.is_some() {
        return Err(detail);
    }
    if report.chain_untrusted() {
        let pinned = format!(
            "{detail}；缺少固定签名证书指纹，无法离线校验自签证书（请在清单写入 signer_sha256，或在安装包 .env 配置 SDW_UPDATE_SIGNER_SHA256）"
        );
        crate::logging::log(
            crate::logging::Level::Warn,
            "update_signature_rejected",
            serde_json::json!({
                "path": path.display().to_string(),
                "status": report.status,
                "subject": report.subject,
                "sha256": report.sha256,
                "reason": "missing_signer_pin",
            }),
        );
        return Err(pinned);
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
    Err(detail)
}

#[cfg(not(windows))]
fn evaluate(
    path: &Path,
    _require_signature: bool,
    _manifest_signer: Option<&str>,
) -> Result<&'static str, String> {
    let _ = path;
    Ok("not_checked")
}

#[cfg(windows)]
fn signer_mismatch(expected: &str, actual: &str) -> String {
    format!(
        "安装包签名证书指纹不符（signer_mismatch）：期望 {expected}，实际 {}",
        if actual.is_empty() { "未知" } else { actual }
    )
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

#[cfg(windows)]
fn log_pinned(actual: &str, report: &SignatureReport) {
    crate::logging::log(
        crate::logging::Level::Warn,
        "update_signature_pinned",
        serde_json::json!({
            "subject": report.subject,
            "sha256": actual,
            "trust_error": report.error,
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
        status: (status != 0).then_some(status as u32),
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

/// 不依赖系统根证书，直接验证 PE 内嵌 Authenticode 签名：
/// PKCS#7 签名有效 + SpcIndirectDataContent 摘要与 PE 一致 + 证书有效期/EKU。
/// 返回签名叶子证书的 SHA-256（小写十六进制）。
#[cfg(windows)]
fn verify_pinned_authenticode(path: &Path) -> Result<String, String> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;
    use std::ptr;

    use windows_sys::Win32::Foundation::{LocalFree, HANDLE};
    use windows_sys::Win32::Security::Cryptography::Sip::{
        CryptSIPRetrieveSubjectGuid, CryptSIPVerifyIndirectData, SIP_INDIRECT_DATA, SIP_SUBJECTINFO,
    };
    use windows_sys::Win32::Security::Cryptography::{
        CertCloseStore, CertFindCertificateInStore, CertFreeCertificateContext,
        CertVerifyTimeValidity, CryptDecodeObjectEx, CryptHashCertificate, CryptMsgClose,
        CryptMsgControl, CryptMsgGetParam, CryptQueryObject, CALG_SHA_256, CERT_CONTEXT,
        CERT_FIND_SUBJECT_CERT, CERT_INFO, CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
        CERT_QUERY_FORMAT_FLAG_BINARY, CERT_QUERY_OBJECT_FILE, CMSG_CONTENT_PARAM,
        CMSG_CTRL_VERIFY_SIGNATURE, CMSG_SIGNER_INFO, CMSG_SIGNER_INFO_PARAM,
        CRYPT_DECODE_ALLOC_FLAG, PKCS_7_ASN_ENCODING, X509_ASN_ENCODING,
    };

    const SPC_INDIRECT_DATA_OBJID: &[u8] = b"1.3.6.1.4.1.311.2.1.4\0";
    const CODE_SIGNING_EKU: &str = "1.3.6.1.5.5.7.3.3";
    let encoding = X509_ASN_ENCODING | PKCS_7_ASN_ENCODING;

    struct StoreGuard(*mut c_void);
    impl Drop for StoreGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CertCloseStore(self.0, 0) };
            }
        }
    }
    struct MsgGuard(*mut c_void);
    impl Drop for MsgGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CryptMsgClose(self.0) };
            }
        }
    }
    struct CertGuard(*mut CERT_CONTEXT);
    impl Drop for CertGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CertFreeCertificateContext(self.0) };
            }
        }
    }

    let file = std::fs::File::open(path).map_err(|error| format!("打开安装包失败：{error}"))?;
    let handle: HANDLE = file.as_raw_handle();
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    // 从 PE 的证书表取出嵌入的 PKCS#7 和证书集合。
    let mut encoding_type = 0u32;
    let mut content_type = 0u32;
    let mut format_type = 0u32;
    let mut store: *mut c_void = ptr::null_mut();
    let mut msg: *mut c_void = ptr::null_mut();
    let queried = unsafe {
        CryptQueryObject(
            CERT_QUERY_OBJECT_FILE,
            wide.as_ptr() as *const c_void,
            CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
            CERT_QUERY_FORMAT_FLAG_BINARY,
            0,
            &mut encoding_type,
            &mut content_type,
            &mut format_type,
            &mut store,
            &mut msg,
            ptr::null_mut(),
        )
    };
    let _store_guard = StoreGuard(store);
    let _msg_guard = MsgGuard(msg);
    if queried == 0 || store.is_null() || msg.is_null() {
        return Err("安装包没有可读取的 Authenticode 签名".into());
    }

    // 取第一签名者并验证 PKCS#7 签名（不依赖系统根证书）。
    let mut signer_len = 0u32;
    if unsafe {
        CryptMsgGetParam(
            msg,
            CMSG_SIGNER_INFO_PARAM,
            0,
            ptr::null_mut(),
            &mut signer_len,
        )
    } == 0
        || signer_len == 0
        || signer_len > 1024 * 1024
    {
        return Err("安装包签名者信息不完整".into());
    }
    let mut signer_buf = vec![0u64; (signer_len as usize).div_ceil(8)];
    let signer_ptr = signer_buf.as_mut_ptr() as *mut CMSG_SIGNER_INFO;
    if unsafe {
        CryptMsgGetParam(
            msg,
            CMSG_SIGNER_INFO_PARAM,
            0,
            signer_ptr as *mut c_void,
            &mut signer_len,
        )
    } == 0
    {
        return Err("读取安装包签名者信息失败".into());
    }
    let signer_info = unsafe { &*signer_ptr };
    let mut cert_info: CERT_INFO = unsafe { std::mem::zeroed() };
    cert_info.Issuer = signer_info.Issuer;
    cert_info.SerialNumber = signer_info.SerialNumber;
    let cert = unsafe {
        CertFindCertificateInStore(
            store,
            encoding,
            0,
            CERT_FIND_SUBJECT_CERT,
            &cert_info as *const CERT_INFO as *const c_void,
            ptr::null(),
        )
    };
    let _cert_guard = CertGuard(cert);
    if cert.is_null() {
        return Err("安装包签名证书不完整".into());
    }
    if unsafe {
        CryptMsgControl(
            msg,
            0,
            CMSG_CTRL_VERIFY_SIGNATURE,
            (*cert).pCertInfo as *const c_void,
        )
    } == 0
    {
        return Err("安装包 Authenticode 签名无效".into());
    }

    // 取出已签名的 SpcIndirectDataContent，再用 PE SIP 校验文件摘要。
    let mut content_len = 0u32;
    if unsafe {
        CryptMsgGetParam(
            msg,
            CMSG_CONTENT_PARAM,
            0,
            ptr::null_mut(),
            &mut content_len,
        )
    } == 0
        || content_len == 0
        || content_len > 1024 * 1024
    {
        return Err("读取安装包签名内容失败".into());
    }
    let mut content = vec![0u8; content_len as usize];
    if unsafe {
        CryptMsgGetParam(
            msg,
            CMSG_CONTENT_PARAM,
            0,
            content.as_mut_ptr() as *mut c_void,
            &mut content_len,
        )
    } == 0
    {
        return Err("读取安装包签名内容失败".into());
    }
    content.truncate(content_len as usize);

    let mut subject_guid: windows_sys::core::GUID = unsafe { std::mem::zeroed() };
    if unsafe { CryptSIPRetrieveSubjectGuid(wide.as_ptr(), handle, &mut subject_guid) } == 0 {
        return Err("无法识别安装包的签名类型（需要可验证的 PE 文件）".into());
    }

    let mut subject: SIP_SUBJECTINFO = unsafe { std::mem::zeroed() };
    subject.cbSize = std::mem::size_of::<SIP_SUBJECTINFO>() as u32;
    subject.pgSubjectType = &mut subject_guid;
    subject.hFile = handle;
    subject.pwsFileName = wide.as_ptr();
    subject.pwsDisplayName = wide.as_ptr();
    subject.dwEncodingType = encoding;

    let mut indirect_ptr: *mut c_void = ptr::null_mut();
    let mut indirect_len = 0u32;
    let decoded = unsafe {
        CryptDecodeObjectEx(
            encoding,
            SPC_INDIRECT_DATA_OBJID.as_ptr(),
            content.as_ptr(),
            content.len() as u32,
            CRYPT_DECODE_ALLOC_FLAG,
            ptr::null(),
            &mut indirect_ptr as *mut _ as *mut c_void,
            &mut indirect_len,
        )
    };
    if decoded == 0 || indirect_ptr.is_null() {
        return Err("解析安装包签名摘要失败".into());
    }
    let verified =
        unsafe { CryptSIPVerifyIndirectData(&mut subject, indirect_ptr as *mut SIP_INDIRECT_DATA) };
    unsafe { LocalFree(indirect_ptr) };
    if verified == 0 {
        return Err("安装包签名摘要与文件内容不符".into());
    }

    let cert_ref = unsafe { &*cert };
    let time_status = unsafe { CertVerifyTimeValidity(ptr::null(), cert_ref.pCertInfo) };
    if time_status != 0 {
        return Err("安装包签名证书不在有效期内".into());
    }
    if !unsafe { cert_has_eku(cert, CODE_SIGNING_EKU) } {
        return Err("安装包签名证书缺少 Code Signing 用途".into());
    }
    let mut digest = [0u8; 32];
    let mut digest_len = digest.len() as u32;
    let hashed = unsafe {
        CryptHashCertificate(
            0,
            CALG_SHA_256,
            0,
            cert_ref.pbCertEncoded,
            cert_ref.cbCertEncoded,
            digest.as_mut_ptr(),
            &mut digest_len,
        )
    };
    if hashed == 0 || digest_len as usize != digest.len() {
        return Err("计算安装包签名证书指纹失败".into());
    }
    Ok(hex_lower(&digest))
}

#[cfg(windows)]
unsafe fn cert_has_eku(
    cert: *const windows_sys::Win32::Security::Cryptography::CERT_CONTEXT,
    expected: &str,
) -> bool {
    use windows_sys::Win32::Security::Cryptography::{CertGetEnhancedKeyUsage, CTL_USAGE};

    let mut size = 0u32;
    let _ = unsafe { CertGetEnhancedKeyUsage(cert, 0, std::ptr::null_mut(), &mut size) };
    if size < std::mem::size_of::<CTL_USAGE>() as u32 || size > 1024 * 1024 {
        return false;
    }
    let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
    let usage_ptr = buffer.as_mut_ptr() as *mut CTL_USAGE;
    if unsafe { CertGetEnhancedKeyUsage(cert, 0, usage_ptr, &mut size) } == 0 {
        return false;
    }
    let usage = unsafe { &*usage_ptr };
    if usage.cUsageIdentifier == 0 || usage.rgpszUsageIdentifier.is_null() {
        return false;
    }
    let ids = unsafe {
        std::slice::from_raw_parts(usage.rgpszUsageIdentifier, usage.cUsageIdentifier as usize)
    };
    ids.iter().any(|id| {
        if id.is_null() {
            return false;
        }
        unsafe { std::ffi::CStr::from_ptr(*id as *const std::ffi::c_char) }
            .to_str()
            .is_ok_and(|value| value == expected)
    })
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

    #[test]
    fn manifest_signer_hex_is_normalized() {
        let hex = "ab".repeat(32);
        let spaced = hex
            .as_bytes()
            .chunks(2)
            .map(|chunk| String::from_utf8_lossy(chunk).to_string())
            .collect::<Vec<_>>()
            .join(":");
        assert_eq!(
            normalize_hex(&spaced, "signer").unwrap(),
            Some(hex.to_ascii_lowercase())
        );
        assert_eq!(normalize_hex("   ", "signer").unwrap(), None);
        assert!(normalize_hex("not-hex", "signer").is_err());
        assert!(normalize_hex(&"0".repeat(63), "signer").is_err());
    }
}
