//! 本地 `.sdwpack` 读写器。zip 内含 manifest + assets/。

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use sdw_app::ports::{PackEntry, PackReader, PackWriter};
use sdw_domain::ids::ProjectId;

/// 单个包最多多少个条目（含 manifest/assets）。
pub const MAX_PACK_ENTRIES: usize = 20_000;
/// 解压后总字节上限，防止压缩炸弹（上传本体由 HTTP 层限制在 64 MB）。
pub const MAX_UNPACKED_BYTES: u64 = 2 * 1024 * 1024 * 1024;

pub struct LocalPackWriter {
    root: PathBuf,
}

impl LocalPackWriter {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl PackWriter for LocalPackWriter {
    fn root(&self) -> Option<&Path> {
        Some(&self.root)
    }

    fn write(
        &self,
        project_id: &ProjectId,
        pack_id: &str,
        entries: &[PackEntry],
    ) -> Result<(String, u64, String), String> {
        let rel_path = format!("packs/{project_id}/{pack_id}.zip");
        let target = self.root.join(&rel_path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let file =
            std::fs::File::create(&target).map_err(|e| format!("{}: {e}", target.display()))?;
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);

        for entry in entries {
            if entry.path.starts_with('/') || entry.path.contains("..") {
                return Err(format!("非法打包路径: {}", entry.path));
            }
            zip.start_file(&entry.path, options)
                .map_err(|e| format!("zip start {}: {e}", entry.path))?;
            zip.write_all(&entry.bytes)
                .map_err(|e| format!("zip write {}: {e}", entry.path))?;
        }
        zip.finish().map_err(|e| format!("zip finish: {e}"))?;

        let mut bytes = Vec::new();
        std::fs::File::open(&target)
            .and_then(|mut f| f.read_to_end(&mut bytes))
            .map_err(|e| format!("{}: {e}", target.display()))?;
        let sha = hex_sha256(&bytes);
        Ok((rel_path, bytes.len() as u64, sha))
    }

    fn read(&self, rel_path: &str) -> Result<Vec<u8>, String> {
        if !is_safe_rel_path(rel_path) {
            return Err("打包路径不合法".into());
        }
        std::fs::read(self.root.join(rel_path)).map_err(|e| format!("{rel_path}: {e}"))
    }

    fn store(
        &self,
        project_id: &ProjectId,
        pack_id: &str,
        bytes: &[u8],
    ) -> Result<(String, u64, String), String> {
        if !is_safe_rel_path(&format!("packs/{project_id}/{pack_id}.zip"))
            || pack_id.is_empty()
            || pack_id.contains('/')
        {
            return Err("打包 id 不合法".into());
        }
        let rel_path = format!("packs/{project_id}/{pack_id}.zip");
        let target = self.root.join(&rel_path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&target, bytes).map_err(|e| format!("{}: {e}", target.display()))?;
        Ok((rel_path, bytes.len() as u64, hex_sha256(bytes)))
    }
}

/// 读取 `.sdwpack`：只允许 `manifest.json` / `assets/*` 这类相对路径，
/// 条目数量和总解压大小都有上限。
pub struct ZipPackReader;

impl PackReader for ZipPackReader {
    fn unpack(&self, bytes: &[u8]) -> Result<Vec<PackEntry>, String> {
        if bytes.is_empty() {
            return Err("打包内容为空".into());
        }
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
            .map_err(|e| format!("不是合法的 .sdwpack（zip）: {e}"))?;
        if archive.len() > MAX_PACK_ENTRIES {
            return Err(format!(
                "打包条目过多（{} > {MAX_PACK_ENTRIES}）",
                archive.len()
            ));
        }
        let mut entries = Vec::with_capacity(archive.len());
        let mut total: u64 = 0;
        for index in 0..archive.len() {
            let mut file = archive
                .by_index(index)
                .map_err(|e| format!("读取打包条目失败: {e}"))?;
            let name = file.name().to_string();
            if file.is_dir() {
                continue;
            }
            if !is_safe_entry_path(&name) {
                return Err(format!("非法的打包条目: {name}"));
            }
            total = total.saturating_add(file.size());
            if total > MAX_UNPACKED_BYTES {
                return Err(format!("打包解压后超过 {MAX_UNPACKED_BYTES} 字节上限"));
            }
            let mut content = Vec::with_capacity(file.size().min(8 * 1024 * 1024) as usize);
            file.read_to_end(&mut content)
                .map_err(|e| format!("读取 {name} 失败: {e}"))?;
            entries.push(PackEntry {
                path: name,
                bytes: content,
            });
        }
        Ok(entries)
    }
}

fn is_safe_entry_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn is_safe_rel_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && path.starts_with("packs/")
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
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

    fn temp_root() -> PathBuf {
        std::env::temp_dir().join(format!("sdw-pack-test-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn writes_and_reads_zip() {
        let root = temp_root();
        let writer = LocalPackWriter::new(&root);
        let pid = ProjectId::new();
        let entries = vec![
            PackEntry {
                path: "manifest.json".into(),
                bytes: b"{\"a\":1}".to_vec(),
            },
            PackEntry {
                path: "assets/a.png".into(),
                bytes: b"png".to_vec(),
            },
        ];
        let (rel, size, sha) = writer.write(&pid, "pack1", &entries).unwrap();
        assert_eq!(rel, format!("packs/{pid}/pack1.zip"));
        assert!(size > 0);
        assert_eq!(sha.len(), 64);
        let bytes = writer.read(&rel).unwrap();
        assert_eq!(bytes.len() as u64, size);

        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut manifest = String::new();
        archive
            .by_name("manifest.json")
            .unwrap()
            .read_to_string(&mut manifest)
            .unwrap();
        assert_eq!(manifest, "{\"a\":1}");
    }

    #[test]
    fn rejects_unsafe_paths() {
        let root = temp_root();
        let writer = LocalPackWriter::new(&root);
        let pid = ProjectId::new();
        assert!(writer
            .write(
                &pid,
                "p",
                &[PackEntry {
                    path: "../x".into(),
                    bytes: vec![]
                }]
            )
            .is_err());
        assert!(writer.read("../etc/passwd").is_err());
        assert!(writer.store(&pid, "../escape", b"x").is_err());
    }

    fn zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buffer = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buffer);
            for (path, bytes) in entries {
                zip.start_file(path, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(bytes).unwrap();
            }
            zip.finish().unwrap();
        }
        buffer.into_inner()
    }

    #[test]
    fn store_keeps_uploaded_pack_bytes() {
        let root = temp_root();
        let writer = LocalPackWriter::new(&root);
        let pid = ProjectId::new();
        let bytes = zip_bytes(&[("manifest.json", b"{}")]);
        let (rel, size, sha) = writer.store(&pid, "pack-imported", &bytes).unwrap();
        assert_eq!(rel, format!("packs/{pid}/pack-imported.zip"));
        assert_eq!(size, bytes.len() as u64);
        assert_eq!(sha, hex_sha256(&bytes));
        assert_eq!(writer.read(&rel).unwrap(), bytes);
    }

    #[test]
    fn unpack_reads_entries_and_rejects_bad_archives() {
        let reader = ZipPackReader;
        let bytes = zip_bytes(&[("manifest.json", b"{\"a\":1}"), ("assets/a.png", b"png")]);
        let entries = reader.unpack(&bytes).unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().any(|e| e.path == "manifest.json"));
        assert!(entries.iter().any(|e| e.path == "assets/a.png"));

        assert!(reader.unpack(b"").is_err());
        assert!(reader.unpack(b"not-a-zip").is_err());

        let unsafe_path = zip_bytes(&[("../escape", b"x")]);
        assert!(reader.unpack(&unsafe_path).is_err());
        let absolute = zip_bytes(&[("/etc/passwd", b"x")]);
        assert!(reader.unpack(&absolute).is_err());
    }
}
