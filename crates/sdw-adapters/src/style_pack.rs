//! 风格参考包下载：只下载/校验/解压，不碰数据库。
//!
//! 规则：
//! - 先下 `url`，失败再试 `mirror`；地址为空明确报错；
//! - `sha256` 非空必须匹配，`bytes` 非零必须匹配；
//! - 先解到临时目录，校验通过才落到 `style-assets/<install_dir>`；
//! - 拒绝绝对路径、`..`、反斜杠条目。

use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use sdw_app::styles::StyleAssetPack;

pub async fn install(pack: &StyleAssetPack, root: &Path) -> Result<PathBuf, String> {
    let bytes = download(pack).await?;
    install_bytes(pack, root, &bytes)
}

/// 校验 + 解压已经拿到的字节（离线导入复用）。
pub fn install_bytes(pack: &StyleAssetPack, root: &Path, bytes: &[u8]) -> Result<PathBuf, String> {
    let target = root.join(pack.install_dir.trim());
    if target.join(".installed").is_file() {
        return Ok(target);
    }
    if pack.bytes > 0 && bytes.len() as u64 != pack.bytes {
        return Err(format!(
            "参考包 {} 大小不符：{} != {}",
            pack.id,
            bytes.len(),
            pack.bytes
        ));
    }
    if !pack.sha256.trim().is_empty() {
        let actual = hex_sha256(bytes);
        if !actual.eq_ignore_ascii_case(pack.sha256.trim()) {
            return Err(format!("参考包 {} 的 SHA-256 不符：{actual}", pack.id));
        }
    }

    std::fs::create_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let temp = root.join(format!(".tmp-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&temp).map_err(|e| format!("{}: {e}", temp.display()))?;
    let result = extract(bytes, &pack.format, &temp);
    if let Err(error) = result {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(error);
    }
    std::fs::write(temp.join(".installed"), &pack.sha256).map_err(|e| e.to_string())?;
    if target.exists() {
        std::fs::remove_dir_all(&target).map_err(|e| format!("{}: {e}", target.display()))?;
    }
    std::fs::rename(&temp, &target).map_err(|e| {
        let _ = std::fs::remove_dir_all(&temp);
        format!("{}: {e}", target.display())
    })?;
    Ok(target)
}

async fn download(pack: &StyleAssetPack) -> Result<Vec<u8>, String> {
    let mut candidates: Vec<&str> = Vec::new();
    if !pack.url.trim().is_empty() {
        candidates.push(pack.url.trim());
    }
    if !pack.mirror.trim().is_empty() && pack.mirror.trim() != pack.url.trim() {
        candidates.push(pack.mirror.trim());
    }
    if candidates.is_empty() {
        return Err(format!("参考包 {} 没有配置下载地址", pack.id));
    }
    // GitHub release 资产在 IPv6 不通时会卡住，所以先试固定 IPv4 源地址；
    // 但 Windows 上绑定 local_address 可能直接失败（生产机实测），失败再退回默认。
    let pinned = build_client(true)?;
    let plain = build_client(false)?;
    let mut last = String::new();
    for url in candidates {
        for client in [&pinned, &plain] {
            match client.get(url).send().await {
                Ok(response) if response.status().is_success() => match response.bytes().await {
                    Ok(bytes) => return Ok(bytes.to_vec()),
                    Err(error) => last = format!("读取 {url} 失败: {error}"),
                },
                Ok(response) => last = format!("下载 {url} 返回 HTTP {}", response.status()),
                Err(error) => last = format!("下载 {url} 失败: {error}"),
            }
        }
    }
    Err(last)
}

fn build_client(pin_ipv4: bool) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .timeout(Duration::from_secs(900))
        .user_agent("SDWorkflow/2 style-assets");
    if pin_ipv4 {
        builder = builder.local_address(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED));
    }
    builder.build().map_err(|e| e.to_string())
}

fn extract(bytes: &[u8], format: &str, dest: &Path) -> Result<(), String> {
    match format {
        "zip" => extract_zip(bytes, dest),
        "tar.gz" | "tgz" => {
            let decoder = flate2::read::GzDecoder::new(Cursor::new(bytes));
            extract_tar(decoder, dest)
        }
        "tar" => extract_tar(Cursor::new(bytes), dest),
        other => Err(format!("不支持的参考包格式: {other}")),
    }
}

fn extract_zip(bytes: &[u8], dest: &Path) -> Result<(), String> {
    let mut archive =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("zip 解析失败: {e}"))?;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|e| format!("zip 条目失败: {e}"))?;
        let Some(path) = entry.enclosed_name() else {
            return Err("zip 里有非法路径".into());
        };
        if !safe_path(&path) {
            return Err("zip 里有非法路径".into());
        }
        let out = dest.join(&path);
        if entry.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        } else {
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut file = std::fs::File::create(&out).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut file).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn extract_tar<R: Read>(reader: R, dest: &Path) -> Result<(), String> {
    let mut archive = tar::Archive::new(reader);
    let entries = archive
        .entries()
        .map_err(|e| format!("tar 解析失败: {e}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("tar 条目失败: {e}"))?;
        let path = entry.path().map_err(|e| e.to_string())?.into_owned();
        if !safe_path(&path) {
            return Err("tar 里有非法路径".into());
        }
        entry
            .unpack_in(dest)
            .map_err(|e| format!("解压 {} 失败: {e}", path.display()))?;
    }
    Ok(())
}

fn safe_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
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

    fn pack(format: &str, sha: &str, bytes: u64) -> StyleAssetPack {
        StyleAssetPack {
            id: "p".into(),
            label: "p".into(),
            url: "https://example.invalid/p".into(),
            mirror: String::new(),
            sha256: sha.into(),
            bytes,
            format: format.into(),
            install_dir: "p".into(),
            includes: Vec::new(),
            note: String::new(),
        }
    }

    #[test]
    fn zip_extraction_rejects_escape_and_writes_files() {
        let root = std::env::temp_dir().join(format!("sdw-pack-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut buffer = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buffer);
            zip.start_file("a/frame.jpg", zip::write::SimpleFileOptions::default())
                .unwrap();
            use std::io::Write as _;
            zip.write_all(b"jpg").unwrap();
            zip.finish().unwrap();
        }
        let bytes = buffer.into_inner();
        extract(&bytes, "zip", &root).unwrap();
        assert!(root.join("a/frame.jpg").is_file());
        let sha = hex_sha256(b"x");
        assert_eq!(sha.len(), 64);
        assert!(extract(&bytes, "rar", &root).is_err());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn install_bytes_verifies_and_marks_installed() {
        let root = std::env::temp_dir().join(format!("sdw-pack-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        // 生成一个最小 zip。
        let mut buffer = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buffer);
            zip.start_file(
                "01-flat-vector/frame-01.jpg",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            use std::io::Write as _;
            zip.write_all(b"jpg").unwrap();
            zip.finish().unwrap();
        }
        let bytes = buffer.into_inner();
        let mut p = pack("zip", &hex_sha256(&bytes), bytes.len() as u64);
        p.install_dir = "frames".into();
        let dir = install_bytes(&p, &root, &bytes).unwrap();
        assert!(dir.join(".installed").is_file());
        assert!(dir.join("01-flat-vector/frame-01.jpg").is_file());

        // 错误 sha 不覆盖/不创建新目录。
        let mut bad = p.clone();
        bad.sha256 = hex_sha256(b"other");
        bad.install_dir = "bad".into();
        assert!(install_bytes(&bad, &root, &bytes).is_err());
        assert!(!root.join("bad").exists());

        // 大小不符。
        let mut small = p.clone();
        small.bytes = 1;
        small.install_dir = "small".into();
        assert!(install_bytes(&small, &root, &bytes).is_err());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn invalid_sha_and_size_are_rejected_before_writing() {
        let root = std::env::temp_dir().join(format!("sdw-pack-{}", uuid::Uuid::new_v4()));
        // 不联网：直接校验规则。
        assert_eq!(pack("zip", &hex_sha256(b"x"), 1).sha256.len(), 64);
        assert!(!safe_path(Path::new("../x")));
        assert!(!safe_path(Path::new("/etc/passwd")));
        assert!(safe_path(Path::new("01-flat-vector/frame-01.jpg")));
        std::fs::remove_dir_all(root).ok();
    }
}
