//! TLS 物料：外部证书，或本地自签 CA + 叶子证书。
//!
//! 自签模式把文件放在 `$SDW_HOME/tls/`：
//! - `ca.pem` / `ca.key`：本地 CA（10 年，手机只需信任这一张）
//! - `server.pem` / `server.key`：叶子证书（含 localhost/主机名/局域网 IPv4）
//! - `fingerprint.txt`：CA DER 的 SHA-256（64 位小写 hex）
//!
//! 安装包里不带任何私钥；默认首次启动就生成，供手机配对直接使用。
//! 外部证书模式优先；给了 `SDW_TLS_CERT`/`SDW_TLS_KEY` 就不会自签。

use std::fs;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};

use anyhow::Context;
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair,
    KeyUsagePurpose,
};
use sha2::{Digest, Sha256};

pub const FINGERPRINT_FILE: &str = "fingerprint.txt";
pub const CA_PEM_FILE: &str = "ca.pem";
pub const CA_KEY_FILE: &str = "ca.key";
pub const SERVER_PEM_FILE: &str = "server.pem";
pub const SERVER_KEY_FILE: &str = "server.key";

#[derive(Debug, Clone)]
pub enum TlsPlan {
    None,
    External { cert: PathBuf, key: PathBuf },
    SelfSigned(TlsMaterial),
}

#[derive(Debug, Clone)]
pub struct TlsMaterial {
    pub dir: PathBuf,
    pub ca_pem: PathBuf,
    pub cert: PathBuf,
    pub key: PathBuf,
    pub fingerprint: String,
}

/// 解析 TLS 模式：外部证书 > 默认自动自签。
///
/// `--insecure-lan` 明确选择明文测试模式，优先级最高；仅本地临时排查时可设
/// `SDW_TLS_SELF_SIGNED=0` 关闭自动 CA（`--lan` 仍会要求自签）。
pub fn resolve_tls(home: &Path, lan: bool, insecure_lan: bool) -> anyhow::Result<TlsPlan> {
    if insecure_lan {
        return Ok(TlsPlan::None);
    }
    let cert = std::env::var("SDW_TLS_CERT")
        .ok()
        .filter(|v| !v.trim().is_empty());
    let key = std::env::var("SDW_TLS_KEY")
        .ok()
        .filter(|v| !v.trim().is_empty());
    match (cert, key) {
        (Some(cert), Some(key)) => Ok(TlsPlan::External {
            cert: PathBuf::from(cert),
            key: PathBuf::from(key),
        }),
        (None, None) => {
            let disabled = std::env::var("SDW_TLS_SELF_SIGNED")
                .map(|value| {
                    matches!(
                        value.trim().to_ascii_lowercase().as_str(),
                        "0" | "false" | "off" | "no"
                    )
                })
                .unwrap_or(false);
            if !lan && disabled {
                Ok(TlsPlan::None)
            } else {
                Ok(TlsPlan::SelfSigned(ensure_self_signed(home)?))
            }
        }
        _ => anyhow::bail!("SDW_TLS_CERT 和 SDW_TLS_KEY 必须同时设置"),
    }
}

/// 幂等生成/读取本地 CA + 叶子证书。
pub fn ensure_self_signed(home: &Path) -> anyhow::Result<TlsMaterial> {
    let dir = home.join("tls");
    fs::create_dir_all(&dir).with_context(|| format!("创建 {}", dir.display()))?;
    let ca_pem = dir.join(CA_PEM_FILE);
    let ca_key = dir.join(CA_KEY_FILE);
    let cert = dir.join(SERVER_PEM_FILE);
    let key = dir.join(SERVER_KEY_FILE);
    let fingerprint_path = dir.join(FINGERPRINT_FILE);

    if ca_pem.is_file() && ca_key.is_file() && cert.is_file() && key.is_file() {
        if let Ok(fingerprint) = fs::read_to_string(&fingerprint_path) {
            let fingerprint = fingerprint.trim().to_string();
            if fingerprint.len() == 64 {
                return Ok(TlsMaterial {
                    dir,
                    ca_pem,
                    cert,
                    key,
                    fingerprint,
                });
            }
        }
        // 文件在但指纹丢了：按 CA 重新算一次，不重新签发。
        let ca_der = pem_der(&fs::read(&ca_pem)?)
            .ok_or_else(|| anyhow::anyhow!("{} 不是 PEM 证书", ca_pem.display()))?;
        let fingerprint = hex_sha256(&ca_der);
        fs::write(&fingerprint_path, format!("{fingerprint}\n"))?;
        return Ok(TlsMaterial {
            dir,
            ca_pem,
            cert,
            key,
            fingerprint,
        });
    }

    let sans = certificate_sans();
    let mut ca_params = CertificateParams::new(Vec::<String>::new())?;
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params
        .distinguished_name
        .push(DnType::CommonName, "SDWorkflow Local CA");
    ca_params.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    let ca_key_pair = KeyPair::generate()?;
    let ca_cert = ca_params.self_signed(&ca_key_pair)?;

    let mut leaf_params = CertificateParams::new(sans.clone())?;
    // 中文/非 ASCII 计算机名不能进 X.509（IA5String）；CN 用固定名，SAN 里只留 ASCII。
    leaf_params.distinguished_name.push(
        DnType::CommonName,
        ascii_hostname().unwrap_or_else(|| "SDWorkflow".to_string()),
    );
    leaf_params.use_authority_key_identifier_extension = true;
    leaf_params.key_usages = vec![
        KeyUsagePurpose::DigitalSignature,
        KeyUsagePurpose::KeyEncipherment,
    ];
    leaf_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let leaf_key = KeyPair::generate()?;
    let leaf_cert = leaf_params.signed_by(&leaf_key, &ca_cert, &ca_key_pair)?;

    let ca_der = ca_cert.der().to_vec();
    let fingerprint = hex_sha256(&ca_der);

    fs::write(&ca_pem, ca_cert.pem())?;
    fs::write(&ca_key, ca_key_pair.serialize_pem())?;
    fs::write(&cert, leaf_cert.pem())?;
    fs::write(&key, leaf_key.serialize_pem())?;
    fs::write(&fingerprint_path, format!("{fingerprint}\n"))?;
    restrict_private_key(&ca_key)?;
    restrict_private_key(&key)?;

    Ok(TlsMaterial {
        dir,
        ca_pem,
        cert,
        key,
        fingerprint,
    })
}

/// 读取已经生成的 CA 指纹（外部证书模式返回 `None`）。
pub fn read_fingerprint(home: &Path) -> Option<String> {
    let raw = fs::read_to_string(home.join("tls").join(FINGERPRINT_FILE)).ok()?;
    let raw = raw.trim();
    (raw.len() == 64).then(|| raw.to_string())
}

pub fn ca_pem_path(home: &Path) -> PathBuf {
    home.join("tls").join(CA_PEM_FILE)
}

fn certificate_sans() -> Vec<String> {
    let mut sans = sans_with_host(ascii_hostname().as_deref());
    if let Some(ip) = primary_lan_ipv4() {
        sans.push(ip);
    }
    sans.sort();
    sans.dedup();
    sans
}

fn sans_with_host(host: Option<&str>) -> Vec<String> {
    let mut sans = vec![
        "localhost".to_string(),
        "127.0.0.1".to_string(),
        "::1".to_string(),
    ];
    // 中文计算机名（Windows 很常见）无法编码进 DNS SAN，跳过而不是让整台机器起不来。
    if let Some(host) = host.filter(|host| host.is_ascii()) {
        sans.push(host.to_string());
        sans.push(format!("{host}.local"));
    }
    if let Ok(extra) = std::env::var("SDW_TLS_SANS") {
        for san in extra.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            sans.push(san.to_string());
        }
    }
    sans.sort();
    sans.dedup();
    sans
}

/// 当前主机名（自签 SAN 与 /lan/info 共用）。
pub fn hostname() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "sdworkflow".to_string())
}

/// 能放进证书/URL 的主机名（纯 ASCII）；中文计算机名返回 `None`。
pub fn ascii_hostname() -> Option<String> {
    let host = hostname();
    host.is_ascii().then_some(host)
}

/// 通过 UDP connect 拿到主网卡 IPv4（不会真的发包）；只接受私有/链路本地地址。
/// 主网卡私有 IPv4（通过 UDP connect 探测，不实际发包）。
pub fn lan_ipv4() -> Option<String> {
    primary_lan_ipv4()
}

fn primary_lan_ipv4() -> Option<String> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    let ip = socket.local_addr().ok()?.ip();
    let std::net::IpAddr::V4(v4) = ip else {
        return None;
    };
    (v4.is_private() || v4.is_link_local()).then(|| v4.to_string())
}

fn restrict_private_key(path: &Path) -> anyhow::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    // Windows 上私钥权限跟目录 ACL 走，这里没有额外设置；显式消费参数避免告警。
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn pem_der(pem: &[u8]) -> Option<Vec<u8>> {
    const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
    const END: &str = "-----END CERTIFICATE-----";
    let text = std::str::from_utf8(pem).ok()?;
    let start = text.find(BEGIN)? + BEGIN.len();
    let end = text[start..].find(END)? + start;
    let body: String = text[start..end]
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    base64_decode(&body)
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut lookup = [255u8; 256];
    for (index, byte) in TABLE.iter().enumerate() {
        lookup[*byte as usize] = index as u8;
    }
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in input.bytes() {
        if byte == b'=' {
            break;
        }
        let value = lookup[byte as usize];
        if value == 255 {
            return None;
        }
        buffer = (buffer << 6) | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    Some(out)
}

fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_signed_material_is_stable_and_fingerprint_matches_ca() {
        let home = std::env::temp_dir().join(format!("sdw-tls-{}", uuid::Uuid::new_v4()));
        let first = ensure_self_signed(&home).unwrap();
        assert!(first.ca_pem.is_file());
        assert!(first.cert.is_file());
        assert!(first.key.is_file());
        assert_eq!(first.fingerprint.len(), 64);
        assert!(first
            .fingerprint
            .chars()
            .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase()));
        let ca = fs::read(&first.ca_pem).unwrap();
        let der = pem_der(&ca).unwrap();
        assert_eq!(hex_sha256(&der), first.fingerprint);

        // 再次调用不换 CA。
        let second = ensure_self_signed(&home).unwrap();
        assert_eq!(second.fingerprint, first.fingerprint);
        assert_eq!(
            read_fingerprint(&home).as_deref(),
            Some(first.fingerprint.as_str())
        );

        // 删掉指纹文件也能从 CA 重算。
        fs::remove_file(home.join("tls").join(FINGERPRINT_FILE)).unwrap();
        let third = ensure_self_signed(&home).unwrap();
        assert_eq!(third.fingerprint, first.fingerprint);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&first.key).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        fs::remove_dir_all(home).ok();
    }

    /// 中文计算机名（Windows 很常见）不能进 X.509；跳过它而不是让启动失败。
    #[test]
    fn non_ascii_hostname_is_skipped_in_sans() {
        std::env::remove_var("SDW_TLS_SANS");
        let sans = sans_with_host(Some("初霁"));
        assert!(sans.iter().all(|s| s.is_ascii()), "{sans:?}");
        assert!(sans.contains(&"127.0.0.1".to_string()));
        let sans = sans_with_host(Some("feng-pc"));
        assert!(sans.contains(&"feng-pc".to_string()));
        assert!(sans.contains(&"feng-pc.local".to_string()));
    }

    #[test]
    fn resolve_prefers_external_then_self_signed_then_none() {
        let home = std::env::temp_dir().join(format!("sdw-tls-plan-{}", uuid::Uuid::new_v4()));
        std::env::remove_var("SDW_TLS_CERT");
        std::env::remove_var("SDW_TLS_KEY");
        std::env::remove_var("SDW_TLS_SELF_SIGNED");
        assert!(matches!(
            resolve_tls(&home, false, false).unwrap(),
            TlsPlan::SelfSigned(_)
        ));
        assert!(matches!(
            resolve_tls(&home, true, false).unwrap(),
            TlsPlan::SelfSigned(_)
        ));
        assert!(matches!(
            resolve_tls(&home, true, true).unwrap(),
            TlsPlan::None
        ));
        std::env::set_var("SDW_TLS_SELF_SIGNED", "0");
        assert!(matches!(
            resolve_tls(&home, false, false).unwrap(),
            TlsPlan::None
        ));
        std::env::remove_var("SDW_TLS_SELF_SIGNED");
        fs::remove_dir_all(home).ok();
    }
}
