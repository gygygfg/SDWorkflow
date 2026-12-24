//! 自动更新客户端：拉清单、验签、下载安装包。
//!
//! 安全模型：
//! 1. 清单必须来自 `https://`、本地路径或 UNC 路径；`http://` 必须显式
//!    `SDW_UPDATE_ALLOW_HTTP=1`（局域网/测试）。
//! 2. 配置了 `SDW_UPDATE_PUBKEY` 时，清单必须带 `<清单>.sig` 的 Ed25519 签名。
//! 3. 安装包大小必须匹配，SHA-256 必须匹配。
//! 4. 清单里的下载地址同样受 1 的协议限制，不能借更新器访问任意 scheme。

use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine;
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use url::Url;

pub const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
pub const MAX_SIGNATURE_BYTES: u64 = 4 * 1024;
pub const DEFAULT_MAX_INSTALLER_BYTES: u64 = 512 * 1024 * 1024;

// 更新源地址、验签公钥、日志上传地址等基础设施配置全部来自 `.env` / 环境变量；
// 源码不内置域名或密钥。发布私钥只放在发布机，不进仓库/安装包。

#[derive(Debug, Error)]
pub enum UpdateError {
    #[error("更新源已关闭：未配置 SDW_UPDATE_URL（在 .env 中设置，显式设为空则关闭）")]
    NotConfigured,
    #[error("更新地址不合法：{0}")]
    InvalidUrl(String),
    #[error("更新地址不允许：{0}（只允许 https；http 需要 SDW_UPDATE_ALLOW_HTTP=1）")]
    InsecureUrl(String),
    #[error("读取更新清单失败：{0}")]
    Fetch(String),
    #[error("更新清单不合法：{0}")]
    InvalidManifest(String),
    #[error("更新清单超过大小限制")]
    ManifestTooLarge,
    #[error("更新清单签名缺失")]
    MissingSignature,
    #[error("更新清单签名无效")]
    BadSignature,
    #[error("更新公钥不合法（需要 64 位十六进制）")]
    InvalidPublicKey,
    #[error("下载安装包失败：{0}")]
    Download(String),
    #[error("安装包大小不符：期望 {expected}，实际 {actual}")]
    SizeMismatch { expected: u64, actual: u64 },
    #[error("安装包 SHA-256 不符")]
    HashMismatch,
    #[error("安装包超过大小限制")]
    InstallerTooLarge,
    #[error("写文件失败：{0}")]
    Io(String),
    #[error("当前平台不支持自动安装：{0}")]
    UnsupportedPlatform(String),
}

impl UpdateError {
    /// 稳定的机器可读错误码，给 CLI/验收/前端判断用。
    pub fn code(&self) -> &'static str {
        match self {
            UpdateError::NotConfigured => "not_configured",
            UpdateError::InvalidUrl(_) => "invalid_url",
            UpdateError::InsecureUrl(_) => "insecure_url",
            UpdateError::Fetch(_) => "fetch_failed",
            UpdateError::InvalidManifest(_) => "invalid_manifest",
            UpdateError::ManifestTooLarge => "manifest_too_large",
            UpdateError::MissingSignature => "missing_signature",
            UpdateError::BadSignature => "bad_signature",
            UpdateError::InvalidPublicKey => "invalid_public_key",
            UpdateError::Download(_) => "download_failed",
            UpdateError::SizeMismatch { .. } => "size_mismatch",
            UpdateError::HashMismatch => "hash_mismatch",
            UpdateError::InstallerTooLarge => "installer_too_large",
            UpdateError::Io(_) => "io_error",
            UpdateError::UnsupportedPlatform(_) => "unsupported_platform",
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct UpdateManifest {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub published_at: String,
    /// 发布清单里固定的安装包签名叶子证书 SHA-256。
    /// 由发布脚本在 Ed25519 签名前写入；客户端只在密码学校验通过后采信。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer_sha256: Option<String>,
    /// 同一份签名清单里的 Android 安装包；桌面端与手机端各自选择。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mobile: Option<MobileUpdatePackage>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct MobileUpdatePackage {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub available: bool,
    pub notes: String,
    pub published_at: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default)]
    pub signer_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mobile: Option<MobileUpdatePackage>,
    pub checked_at_ms: i64,
}

#[derive(Debug, Clone)]
enum Source {
    Http(Url),
    Local(PathBuf),
}

#[derive(Debug, Clone)]
pub struct UpdateClient {
    source: Source,
    public_key: Option<[u8; 32]>,
    allow_http: bool,
    max_installer_bytes: u64,
    http: reqwest::Client,
}

impl UpdateClient {
    /// 从环境变量构造：`SDW_UPDATE_URL` + 可选 `SDW_UPDATE_PUBKEY`。
    ///
    /// `.env` 由进程启动时加载；未设置或为空表示关闭。
    pub fn settings_from_env() -> (Option<String>, Option<String>) {
        resolve_update_settings(
            std::env::var("SDW_UPDATE_URL").ok().as_deref(),
            std::env::var("SDW_UPDATE_PUBKEY").ok().as_deref(),
        )
    }

    pub fn from_env() -> Result<Self, UpdateError> {
        let (url, key) = Self::settings_from_env();
        let url = url.ok_or(UpdateError::NotConfigured)?;
        Self::new(&url, key.as_deref())
    }

    /// 当前更新客户端是否会在拉清单时强制校验发布公钥签名。
    pub fn requires_manifest_signature(&self) -> bool {
        self.public_key.is_some()
    }

    pub fn new(manifest_url: &str, public_key_hex: Option<&str>) -> Result<Self, UpdateError> {
        let allow_http = std::env::var("SDW_UPDATE_ALLOW_HTTP").as_deref() == Ok("1");
        Self::with_options(
            manifest_url,
            public_key_hex,
            allow_http,
            DEFAULT_MAX_INSTALLER_BYTES,
        )
    }

    pub fn with_options(
        manifest_url: &str,
        public_key_hex: Option<&str>,
        allow_http: bool,
        max_installer_bytes: u64,
    ) -> Result<Self, UpdateError> {
        let source = parse_source(manifest_url, allow_http)?;
        let public_key = match public_key_hex.map(str::trim).filter(|v| !v.is_empty()) {
            Some(hex) => Some(parse_hex32(hex).ok_or(UpdateError::InvalidPublicKey)?),
            None => None,
        };
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(600))
            .user_agent(concat!("SDWorkflow/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| UpdateError::Fetch(error_chain(&e)))?;
        Ok(Self {
            source,
            public_key,
            allow_http,
            max_installer_bytes,
            http,
        })
    }

    /// 拉清单、验签、比较版本。`current` 是当前运行的版本。
    pub async fn check(&self, current: &str) -> Result<UpdateInfo, UpdateError> {
        let current_version = Version::parse(current)
            .map_err(|e| UpdateError::InvalidManifest(format!("当前版本: {e}")))?;
        let bytes = self.fetch_manifest().await?;
        let manifest = self.parse_manifest(&bytes)?;
        let latest_version = Version::parse(&manifest.version)
            .map_err(|e| UpdateError::InvalidManifest(format!("版本号: {e}")))?;
        Ok(UpdateInfo {
            current_version: current.to_string(),
            latest_version: manifest.version,
            available: is_newer(&latest_version, &current_version),
            notes: manifest.notes,
            published_at: manifest.published_at,
            url: manifest.url,
            sha256: manifest.sha256,
            size: manifest.size,
            signer_sha256: manifest.signer_sha256,
            mobile: manifest.mobile,
            checked_at_ms: sdw_domain::time::now_ms(),
        })
    }

    /// 下载并校验安装包，返回落盘路径。不会启动安装程序。
    pub async fn download(
        &self,
        info: &UpdateInfo,
        dest_dir: &Path,
    ) -> Result<PathBuf, UpdateError> {
        let file_name = format!(
            "SDWorkflow-{}-setup.exe",
            sanitize_version(&info.latest_version)
        );
        self.download_verified(&info.url, &info.sha256, info.size, dest_dir, &file_name)
            .await
    }

    /// 下载并校验移动端 APK，返回落盘路径。不会启动 Android 安装器。
    pub async fn download_mobile(
        &self,
        package: &MobileUpdatePackage,
        dest_dir: &Path,
    ) -> Result<PathBuf, UpdateError> {
        let file_name = format!("SDWorkflow-{}.apk", sanitize_version(&package.version));
        self.download_verified(
            &package.url,
            &package.sha256,
            package.size,
            dest_dir,
            &file_name,
        )
        .await
    }

    async fn download_verified(
        &self,
        url: &str,
        expected_sha256: &str,
        expected_size: u64,
        dest_dir: &Path,
        file_name: &str,
    ) -> Result<PathBuf, UpdateError> {
        let source = parse_source(url, self.allow_http)?;
        tokio::fs::create_dir_all(dest_dir)
            .await
            .map_err(|e| UpdateError::Io(format!("{}: {e}", dest_dir.display())))?;
        let final_path = dest_dir.join(file_name);
        let part_path = dest_dir.join(format!("{file_name}.part"));
        let _ = tokio::fs::remove_file(&part_path).await;

        let result = match source {
            Source::Local(path) => self.download_local(&path, &part_path, expected_size).await,
            Source::Http(url) => self.download_http(&url, &part_path, expected_size).await,
        };
        if let Err(error) = result {
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(error);
        }

        let actual = tokio::fs::metadata(&part_path)
            .await
            .map_err(|e| UpdateError::Io(e.to_string()))?
            .len();
        if actual != expected_size {
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(UpdateError::SizeMismatch {
                expected: expected_size,
                actual,
            });
        }
        let digest = hash_file(&part_path).await?;
        if !digest.eq_ignore_ascii_case(expected_sha256) {
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(UpdateError::HashMismatch);
        }

        if tokio::fs::try_exists(&final_path).await.unwrap_or(false) {
            let _ = tokio::fs::remove_file(&final_path).await;
        }
        tokio::fs::rename(&part_path, &final_path)
            .await
            .map_err(|e| UpdateError::Io(format!("{}: {e}", final_path.display())))?;
        Ok(final_path)
    }

    async fn fetch_manifest(&self) -> Result<Vec<u8>, UpdateError> {
        let bytes = self.fetch_bytes(&self.source, MAX_MANIFEST_BYTES).await?;
        if let Some(key) = self.public_key {
            let signature_source = sibling(&self.source, ".sig");
            let signature = self
                .fetch_bytes(&signature_source, MAX_SIGNATURE_BYTES)
                .await
                .map_err(|error| match error {
                    UpdateError::Fetch(_) => UpdateError::MissingSignature,
                    other => other,
                })?;
            verify_signature(&key, &bytes, &signature)?;
        }
        Ok(bytes)
    }

    fn parse_manifest(&self, bytes: &[u8]) -> Result<UpdateManifest, UpdateError> {
        let manifest: UpdateManifest = serde_json::from_slice(bytes)
            .map_err(|e| UpdateError::InvalidManifest(e.to_string()))?;
        if !is_sha256(&manifest.sha256) {
            return Err(UpdateError::InvalidManifest(
                "sha256 必须是 64 位十六进制".into(),
            ));
        }
        if manifest.size == 0 || manifest.size > self.max_installer_bytes {
            return Err(UpdateError::InvalidManifest(format!(
                "size 不合法：{}",
                manifest.size
            )));
        }
        let signer_sha256 = manifest
            .signer_sha256
            .as_deref()
            .map(normalize_signer_hex)
            .transpose()?
            .flatten();
        // 下载地址在 check 阶段就做协议校验，避免“检查通过、下载才发现”。
        parse_source(&manifest.url, self.allow_http)?;
        if let Some(mobile) = &manifest.mobile {
            Version::parse(mobile.version.trim())
                .map_err(|e| UpdateError::InvalidManifest(format!("mobile.version: {e}")))?;
            if !is_sha256(&mobile.sha256) {
                return Err(UpdateError::InvalidManifest(
                    "mobile.sha256 必须是 64 位十六进制".into(),
                ));
            }
            if mobile.size == 0 || mobile.size > self.max_installer_bytes {
                return Err(UpdateError::InvalidManifest(format!(
                    "mobile.size 不合法：{}",
                    mobile.size
                )));
            }
            parse_source(&mobile.url, self.allow_http)?;
        }
        Ok(UpdateManifest {
            signer_sha256,
            ..manifest
        })
    }

    async fn fetch_bytes(&self, source: &Source, limit: u64) -> Result<Vec<u8>, UpdateError> {
        match source {
            Source::Local(path) => {
                let meta = tokio::fs::metadata(path)
                    .await
                    .map_err(|e| UpdateError::Fetch(format!("{}: {e}", path.display())))?;
                if meta.len() > limit {
                    return Err(UpdateError::ManifestTooLarge);
                }
                let bytes = tokio::fs::read(path)
                    .await
                    .map_err(|e| UpdateError::Fetch(format!("{}: {e}", path.display())))?;
                if bytes.len() as u64 > limit {
                    return Err(UpdateError::ManifestTooLarge);
                }
                Ok(bytes)
            }
            Source::Http(url) => {
                let mut response = self
                    .http
                    .get(url.clone())
                    .send()
                    .await
                    .map_err(|e| UpdateError::Fetch(error_chain(&e)))?;
                if !response.status().is_success() {
                    return Err(UpdateError::Fetch(format!("HTTP {}", response.status())));
                }
                if response
                    .content_length()
                    .map(|len| len > limit)
                    .unwrap_or(false)
                {
                    return Err(UpdateError::ManifestTooLarge);
                }
                let mut out = Vec::new();
                while let Some(chunk) = response
                    .chunk()
                    .await
                    .map_err(|e| UpdateError::Fetch(error_chain(&e)))?
                {
                    if out.len() as u64 + chunk.len() as u64 > limit {
                        return Err(UpdateError::ManifestTooLarge);
                    }
                    out.extend_from_slice(&chunk);
                }
                Ok(out)
            }
        }
    }

    async fn download_local(
        &self,
        source: &Path,
        dest: &Path,
        expected: u64,
    ) -> Result<(), UpdateError> {
        let meta = tokio::fs::metadata(source)
            .await
            .map_err(|e| UpdateError::Download(format!("{}: {e}", source.display())))?;
        if meta.len() > self.max_installer_bytes {
            return Err(UpdateError::InstallerTooLarge);
        }
        let mut reader = tokio::io::BufReader::new(
            tokio::fs::File::open(source)
                .await
                .map_err(|e| UpdateError::Download(format!("{}: {e}", source.display())))?,
        );
        let mut writer = tokio::fs::File::create(dest)
            .await
            .map_err(|e| UpdateError::Io(format!("{}: {e}", dest.display())))?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut written = 0u64;
        loop {
            let read = reader
                .read(&mut buf)
                .await
                .map_err(|e| UpdateError::Download(error_chain(&e)))?;
            if read == 0 {
                break;
            }
            written += read as u64;
            if written > self.max_installer_bytes {
                return Err(UpdateError::InstallerTooLarge);
            }
            writer
                .write_all(&buf[..read])
                .await
                .map_err(|e| UpdateError::Io(e.to_string()))?;
        }
        writer
            .flush()
            .await
            .map_err(|e| UpdateError::Io(e.to_string()))?;
        if written != expected {
            return Err(UpdateError::SizeMismatch {
                expected,
                actual: written,
            });
        }
        Ok(())
    }

    async fn download_http(
        &self,
        url: &Url,
        dest: &Path,
        expected: u64,
    ) -> Result<(), UpdateError> {
        let mut response = self
            .http
            .get(url.clone())
            .send()
            .await
            .map_err(|e| UpdateError::Download(error_chain(&e)))?;
        if !response.status().is_success() {
            return Err(UpdateError::Download(format!("HTTP {}", response.status())));
        }
        if response
            .content_length()
            .map(|len| len > self.max_installer_bytes)
            .unwrap_or(false)
        {
            return Err(UpdateError::InstallerTooLarge);
        }
        let mut writer = tokio::fs::File::create(dest)
            .await
            .map_err(|e| UpdateError::Io(format!("{}: {e}", dest.display())))?;
        let mut written = 0u64;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| UpdateError::Download(error_chain(&e)))?
        {
            written += chunk.len() as u64;
            if written > self.max_installer_bytes {
                return Err(UpdateError::InstallerTooLarge);
            }
            writer
                .write_all(&chunk)
                .await
                .map_err(|e| UpdateError::Io(e.to_string()))?;
        }
        writer
            .flush()
            .await
            .map_err(|e| UpdateError::Io(e.to_string()))?;
        if written != expected {
            return Err(UpdateError::SizeMismatch {
                expected,
                actual: written,
            });
        }
        Ok(())
    }
}

/// 解析更新源设置。
///
/// - `url_env == None` / `Some("")`（未配置或显式设空）：关闭自动更新；
/// - `url_env == Some(url)`：启用更新源；公钥只在显式设置 `SDW_UPDATE_PUBKEY` 时带上，
///   避免把公钥套到不匹配的本地未签名清单上。
pub fn resolve_update_settings(
    url_env: Option<&str>,
    key_env: Option<&str>,
) -> (Option<String>, Option<String>) {
    let key = key_env
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    match url_env.map(str::trim).filter(|value| !value.is_empty()) {
        Some(url) => (Some(url.to_string()), key),
        None => (None, None),
    }
}

/// 更新判定的版本规则。
///
/// 基础版本（major/minor/patch/prerelease）变大才算常规升级；基础版本相同但
/// build metadata（打包时间哈希）不同也视为新包。这样版本号里不用重复写时间，
/// 推广站点的清单也始终能覆盖旧构建。
fn is_newer(latest: &Version, current: &Version) -> bool {
    match latest.cmp_precedence(current) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => {
            let latest_build = latest.build.as_str();
            !latest_build.is_empty() && latest_build != current.build.as_str()
        }
    }
}

fn parse_source(raw: &str, allow_http: bool) -> Result<Source, UpdateError> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(UpdateError::NotConfigured);
    }
    if raw.starts_with("http://") || raw.starts_with("https://") || raw.starts_with("file:") {
        let url = Url::parse(raw).map_err(|e| UpdateError::InvalidUrl(format!("{raw}: {e}")))?;
        match url.scheme() {
            "https" => Ok(Source::Http(url)),
            "http" if allow_http => Ok(Source::Http(url)),
            "http" => Err(UpdateError::InsecureUrl(raw.to_string())),
            "file" => Ok(Source::Local(local_path(&url)?)),
            other => Err(UpdateError::InvalidUrl(format!("{raw}: scheme {other}"))),
        }
    } else if raw.starts_with("\\\\") || raw.starts_with('/') || looks_like_windows_path(raw) {
        Ok(Source::Local(PathBuf::from(raw)))
    } else {
        Err(UpdateError::InvalidUrl(raw.to_string()))
    }
}

fn looks_like_windows_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

fn local_path(url: &Url) -> Result<PathBuf, UpdateError> {
    if url
        .host_str()
        .map(|host| !host.is_empty() && host != "localhost")
        .unwrap_or(false)
    {
        return Err(UpdateError::InvalidUrl(
            "file:// 只支持本机路径；网络共享请直接写 \\\\server\\share\\...".into(),
        ));
    }
    url.to_file_path()
        .map_err(|_| UpdateError::InvalidUrl(url.to_string()))
}

fn sibling(source: &Source, suffix: &str) -> Source {
    match source {
        Source::Local(path) => {
            let mut value = path.as_os_str().to_os_string();
            value.push(suffix);
            Source::Local(PathBuf::from(value))
        }
        Source::Http(url) => {
            let mut url = url.clone();
            let path = format!("{}{suffix}", url.path());
            url.set_path(&path);
            Source::Http(url)
        }
    }
}

fn sanitize_version(version: &str) -> String {
    let cleaned: String = version
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "update".into()
    } else {
        cleaned
    }
}

/// 把 reqwest 的 source 链展开，区分 DNS / TLS / 连接超时。
fn error_chain(error: &dyn std::error::Error) -> String {
    let mut out = error.to_string();
    let mut current = error.source();
    while let Some(source) = current {
        out.push_str(": ");
        out.push_str(&source.to_string());
        current = source.source();
    }
    out
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn parse_hex32(value: &str) -> Option<[u8; 32]> {
    let value = value.trim();
    if value.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(out)
}

fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn normalize_signer_hex(raw: &str) -> Result<Option<String>, UpdateError> {
    let normalized: String = raw
        .chars()
        .filter(|ch| !ch.is_ascii_whitespace() && *ch != ':' && *ch != '-')
        .collect::<String>()
        .to_ascii_lowercase();
    if normalized.is_empty() {
        return Ok(None);
    }
    if normalized.len() != 64 || !normalized.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err(UpdateError::InvalidManifest(
            "signer_sha256 必须是 64 位十六进制".into(),
        ));
    }
    Ok(Some(normalized))
}

fn verify_signature(key: &[u8; 32], manifest: &[u8], raw: &[u8]) -> Result<(), UpdateError> {
    let text = std::str::from_utf8(raw).unwrap_or("").trim();
    let signature = if text.is_empty() {
        raw.to_vec()
    } else {
        base64::engine::general_purpose::STANDARD
            .decode(text)
            .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(text))
            .unwrap_or_else(|_| raw.to_vec())
    };
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key)
        .verify(manifest, &signature)
        .map_err(|_| UpdateError::BadSignature)
}

async fn hash_file(path: &Path) -> Result<String, UpdateError> {
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|e| UpdateError::Io(format!("{}: {e}", path.display())))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buf)
            .await
            .map_err(|e| UpdateError::Io(e.to_string()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(to_hex(&hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    const EXE: &[u8] = b"fake-setup-binary";

    struct Fixture {
        dir: PathBuf,
        public_hex: String,
        key: Ed25519KeyPair,
    }

    fn fixture() -> Fixture {
        let dir = std::env::temp_dir().join(format!("sdw-update-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let key = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let public_hex = to_hex(key.public_key().as_ref());
        Fixture {
            dir,
            public_hex,
            key,
        }
    }

    impl Fixture {
        fn sha(&self) -> String {
            to_hex(&Sha256::digest(EXE))
        }

        fn manifest(&self, version: &str, sha: &str, size: u64) -> UpdateManifest {
            UpdateManifest {
                version: version.into(),
                url: self.dir.join("setup.exe").display().to_string(),
                sha256: sha.into(),
                size,
                notes: "test".into(),
                published_at: "2026-12-07T00:00:00Z".into(),
                signer_sha256: None,
                mobile: None,
            }
        }

        fn write(&self, manifest: &UpdateManifest, signed: bool) -> PathBuf {
            std::fs::write(self.dir.join("setup.exe"), EXE).unwrap();
            let bytes = serde_json::to_vec(manifest).unwrap();
            let path = self.dir.join("manifest.json");
            std::fs::write(&path, &bytes).unwrap();
            if signed {
                let sig = self.key.sign(&bytes);
                std::fs::write(
                    self.dir.join("manifest.json.sig"),
                    base64::engine::general_purpose::STANDARD.encode(sig.as_ref()),
                )
                .unwrap();
            }
            path
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[tokio::test]
    async fn detects_available_update_and_downloads() {
        let f = fixture();
        let manifest = f.manifest("3.0.0", &f.sha(), EXE.len() as u64);
        let path = f.write(&manifest, true);
        let client = UpdateClient::with_options(
            path.to_str().unwrap(),
            Some(&f.public_hex),
            false,
            DEFAULT_MAX_INSTALLER_BYTES,
        )
        .unwrap();
        let info = client.check("2.0.0-alpha.1").await.unwrap();
        assert!(info.available);
        assert_eq!(info.latest_version, "3.0.0");

        let dest = f.dir.join("downloads");
        let setup = client.download(&info, &dest).await.unwrap();
        assert_eq!(std::fs::read(setup).unwrap(), EXE);
        assert!(!dest.join("SDWorkflow-3.0.0-setup.exe.part").exists());
    }

    #[tokio::test]
    async fn mobile_package_roundtrips_and_bad_metadata_is_rejected() {
        let f = fixture();
        let apk = b"fake-apk";
        let apk_path = f.dir.join("SDWorkflow-mobile.apk");
        std::fs::write(&apk_path, apk).unwrap();
        let mut manifest = f.manifest("3.0.0", &f.sha(), EXE.len() as u64);
        manifest.mobile = Some(MobileUpdatePackage {
            version: "3.0.0".into(),
            url: apk_path.display().to_string(),
            sha256: to_hex(&Sha256::digest(apk)),
            size: apk.len() as u64,
        });
        let path = f.write(&manifest, true);
        let client = UpdateClient::with_options(
            path.to_str().unwrap(),
            Some(&f.public_hex),
            false,
            DEFAULT_MAX_INSTALLER_BYTES,
        )
        .unwrap();
        let info = client.check("2.0.0-alpha.1").await.unwrap();
        assert_eq!(info.mobile, manifest.mobile);
        let dest = f.dir.join("mobile-downloads");
        let downloaded = client
            .download_mobile(info.mobile.as_ref().unwrap(), &dest)
            .await
            .unwrap();
        assert_eq!(std::fs::read(downloaded).unwrap(), apk);
        assert!(!dest.join("SDWorkflow-3.0.0.apk.part").exists());

        let mut bad = manifest;
        bad.mobile.as_mut().unwrap().sha256 = "not-a-sha".into();
        let path = f.write(&bad, true);
        let client = UpdateClient::with_options(
            path.to_str().unwrap(),
            Some(&f.public_hex),
            false,
            DEFAULT_MAX_INSTALLER_BYTES,
        )
        .unwrap();
        assert!(matches!(
            client.check("2.0.0-alpha.1").await.unwrap_err(),
            UpdateError::InvalidManifest(_)
        ));
    }

    #[tokio::test]
    async fn mobile_download_rejects_hash_mismatch() {
        let f = fixture();
        let apk = b"fake-apk";
        let apk_path = f.dir.join("SDWorkflow-mobile.apk");
        std::fs::write(&apk_path, apk).unwrap();
        let package = MobileUpdatePackage {
            version: "3.0.0".into(),
            url: apk_path.display().to_string(),
            sha256: "0".repeat(64),
            size: apk.len() as u64,
        };
        let client = UpdateClient::with_options(
            f.dir.join("manifest.json").to_str().unwrap(),
            None,
            false,
            DEFAULT_MAX_INSTALLER_BYTES,
        )
        .unwrap();
        assert!(matches!(
            client
                .download_mobile(&package, &f.dir.join("downloads"))
                .await,
            Err(UpdateError::HashMismatch)
        ));
    }

    #[test]
    fn manifest_signature_requirement_matches_public_key_configuration() {
        let unverified = UpdateClient::with_options(
            "https://updates.example/manifest.json",
            None,
            false,
            DEFAULT_MAX_INSTALLER_BYTES,
        )
        .unwrap();
        assert!(!unverified.requires_manifest_signature());

        let key = "a".repeat(64);
        let verified = UpdateClient::with_options(
            "https://updates.example/manifest.json",
            Some(&key),
            false,
            DEFAULT_MAX_INSTALLER_BYTES,
        )
        .unwrap();
        assert!(verified.requires_manifest_signature());
    }

    #[tokio::test]
    async fn same_or_older_version_is_not_available() {
        let f = fixture();
        for version in ["2.0.0-alpha.1", "1.9.0"] {
            let manifest = f.manifest(version, &f.sha(), EXE.len() as u64);
            let path = f.write(&manifest, false);
            let client = UpdateClient::with_options(
                path.to_str().unwrap(),
                None,
                false,
                DEFAULT_MAX_INSTALLER_BYTES,
            )
            .unwrap();
            let info = client.check("2.0.0-alpha.1").await.unwrap();
            assert!(!info.available, "{version}");
        }
    }

    #[tokio::test]
    async fn signature_is_required_when_public_key_is_configured() {
        let f = fixture();
        let manifest = f.manifest("3.0.0", &f.sha(), EXE.len() as u64);
        let path = f.write(&manifest, false);
        let client = UpdateClient::with_options(
            path.to_str().unwrap(),
            Some(&f.public_hex),
            false,
            DEFAULT_MAX_INSTALLER_BYTES,
        )
        .unwrap();
        assert!(matches!(
            client.check("2.0.0").await.unwrap_err(),
            UpdateError::MissingSignature
        ));
    }

    #[tokio::test]
    async fn tampered_manifest_fails_signature() {
        let f = fixture();
        let manifest = f.manifest("3.0.0", &f.sha(), EXE.len() as u64);
        let path = f.write(&manifest, true);
        // 签名后改内容
        let mut changed = manifest.clone();
        changed.notes = "tampered".into();
        std::fs::write(&path, serde_json::to_vec(&changed).unwrap()).unwrap();
        let client = UpdateClient::with_options(
            path.to_str().unwrap(),
            Some(&f.public_hex),
            false,
            DEFAULT_MAX_INSTALLER_BYTES,
        )
        .unwrap();
        assert!(matches!(
            client.check("2.0.0").await.unwrap_err(),
            UpdateError::BadSignature
        ));
    }

    #[tokio::test]
    async fn download_rejects_bad_hash_and_keeps_no_partial() {
        let f = fixture();
        let manifest = f.manifest("3.0.0", &"0".repeat(64), EXE.len() as u64);
        let path = f.write(&manifest, false);
        let client = UpdateClient::with_options(
            path.to_str().unwrap(),
            None,
            false,
            DEFAULT_MAX_INSTALLER_BYTES,
        )
        .unwrap();
        let info = client.check("2.0.0").await.unwrap();
        let dest = f.dir.join("downloads");
        assert!(matches!(
            client.download(&info, &dest).await.unwrap_err(),
            UpdateError::HashMismatch
        ));
        assert!(!dest.join("SDWorkflow-3.0.0-setup.exe.part").exists());
        assert!(!dest.join("SDWorkflow-3.0.0-setup.exe").exists());
    }

    #[tokio::test]
    async fn download_rejects_size_mismatch() {
        let f = fixture();
        let manifest = f.manifest("3.0.0", &f.sha(), EXE.len() as u64 + 10);
        let path = f.write(&manifest, false);
        let client = UpdateClient::with_options(
            path.to_str().unwrap(),
            None,
            false,
            DEFAULT_MAX_INSTALLER_BYTES,
        )
        .unwrap();
        let info = client.check("2.0.0").await.unwrap();
        assert!(matches!(
            client
                .download(&info, &f.dir.join("downloads"))
                .await
                .unwrap_err(),
            UpdateError::SizeMismatch { .. }
        ));
    }

    #[tokio::test]
    async fn manifest_validation_rejects_bad_fields() {
        let f = fixture();
        let client = UpdateClient::with_options(
            f.dir.join("manifest.json").to_str().unwrap(),
            None,
            false,
            DEFAULT_MAX_INSTALLER_BYTES,
        )
        .unwrap();

        let mut manifest = f.manifest("3.0.0", "zzz", EXE.len() as u64);
        std::fs::write(
            f.dir.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            client.check("2.0.0").await.unwrap_err(),
            UpdateError::InvalidManifest(_)
        ));

        manifest.sha256 = f.sha();
        manifest.size = 0;
        std::fs::write(
            f.dir.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            client.check("2.0.0").await.unwrap_err(),
            UpdateError::InvalidManifest(_)
        ));

        manifest.size = DEFAULT_MAX_INSTALLER_BYTES + 1;
        std::fs::write(
            f.dir.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            client.check("2.0.0").await.unwrap_err(),
            UpdateError::InvalidManifest(_)
        ));

        manifest.size = EXE.len() as u64;
        manifest.signer_sha256 = Some("not-a-sha256".into());
        std::fs::write(
            f.dir.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            client.check("2.0.0").await.unwrap_err(),
            UpdateError::InvalidManifest(_)
        ));
    }

    #[tokio::test]
    async fn manifest_signer_fingerprint_is_forwarded() {
        let f = fixture();
        let mut manifest = f.manifest("3.0.0", &f.sha(), EXE.len() as u64);
        let fingerprint = "AB".repeat(32);
        manifest.signer_sha256 = Some(fingerprint.clone());
        let path = f.write(&manifest, true);
        let client = UpdateClient::with_options(
            path.to_str().unwrap(),
            Some(&f.public_hex),
            false,
            DEFAULT_MAX_INSTALLER_BYTES,
        )
        .unwrap();
        let info = client.check("2.0.0").await.unwrap();
        assert_eq!(
            info.signer_sha256.as_deref(),
            Some(fingerprint.to_ascii_lowercase().as_str())
        );
    }

    #[test]
    fn update_settings_require_explicit_env_url_and_key() {
        // 未设置/显式空 → 关闭（公钥也忽略）。
        let (url, key) = resolve_update_settings(None, Some("abc"));
        assert!(url.is_none());
        assert!(key.is_none());
        let (url, key) = resolve_update_settings(Some("  "), Some("abc"));
        assert!(url.is_none());
        assert!(key.is_none());

        // 显式地址（测试/镜像/UNC）没有公钥时不套默认公钥。
        let (url, key) = resolve_update_settings(Some("/tmp/manifest.json"), None);
        assert_eq!(url.as_deref(), Some("/tmp/manifest.json"));
        assert!(key.is_none());

        // 显式地址 + 显式公钥。
        let (url, key) = resolve_update_settings(Some("https://example.com/m.json"), Some("k"));
        assert_eq!(url.as_deref(), Some("https://example.com/m.json"));
        assert_eq!(key.as_deref(), Some("k"));
    }

    #[test]
    fn build_hash_change_is_available_without_timestamp() {
        // 同一基础版本、不同打包哈希：视为新包，不依赖哈希的字典序。
        let current = Version::parse("2.0.0-alpha.1+sdworkflow.aaaaaaaa").unwrap();
        let latest = Version::parse("2.0.0-alpha.1+sdworkflow.bbbbbbbb").unwrap();
        assert!(is_newer(&latest, &current));
        assert!(is_newer(&current, &latest));
        assert_eq!(latest.cmp_precedence(&current), std::cmp::Ordering::Equal);

        // 哈希相同 / 清单不带 build metadata：不算更新。
        assert!(!is_newer(&current, &current));
        let plain = Version::parse("2.0.0-alpha.1").unwrap();
        assert!(!is_newer(&plain, &current));
        // 旧客户端没有哈希、新包有：算更新。
        assert!(is_newer(&current, &plain));
    }

    #[test]
    fn update_urls_are_scheme_limited() {
        assert!(matches!(
            parse_source("http://example.com/m.json", false).unwrap_err(),
            UpdateError::InsecureUrl(_)
        ));
        assert!(parse_source("http://127.0.0.1:9/m.json", true).is_ok());
        assert!(matches!(
            parse_source("ftp://example.com/m.json", false).unwrap_err(),
            UpdateError::InvalidUrl(_)
        ));
        assert!(parse_source("/tmp/m.json", false).is_ok());
        assert!(parse_source(r"C:\updates\m.json", false).is_ok());
        assert!(parse_source(r"\\server\share\m.json", false).is_ok());
    }

    #[test]
    fn version_sanitize_blocks_path_tricks() {
        assert_eq!(sanitize_version("../../evil"), ".._.._evil");
        assert_eq!(sanitize_version("2.0.0-alpha.1"), "2.0.0-alpha.1");
    }

    #[test]
    fn public_key_parsing_is_strict() {
        assert!(parse_hex32(&"a".repeat(64)).is_some());
        assert!(parse_hex32("abc").is_none());
        assert!(parse_hex32(&"z".repeat(64)).is_none());
    }

    #[test]
    fn signature_url_is_a_sibling() {
        let source = parse_source("https://example.com/a/manifest.json?x=1", false).unwrap();
        match sibling(&source, ".sig") {
            Source::Http(url) => {
                assert_eq!(url.as_str(), "https://example.com/a/manifest.json.sig?x=1")
            }
            _ => panic!("expected http"),
        }
    }

    #[test]
    fn local_signature_is_a_sibling() {
        let source = parse_source("/tmp/manifest.json", false).unwrap();
        match sibling(&source, ".sig") {
            Source::Local(path) => assert_eq!(path, PathBuf::from("/tmp/manifest.json.sig")),
            _ => panic!("expected local"),
        }
    }
}
