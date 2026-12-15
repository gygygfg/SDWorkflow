//! 本地内容寻址存储。路径跟 `SDW_HOME` 走，适合单机桌面产品。

use std::path::{Path, PathBuf};

use sdw_app::ports::{BlobError, BlobStore};
use sdw_domain::ids::ProjectId;

pub struct LocalBlobStore {
    root: PathBuf,
}

impl LocalBlobStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn path_for(&self, rel_path: &str) -> PathBuf {
        self.root.join(rel_path)
    }
}

impl BlobStore for LocalBlobStore {
    fn put(
        &self,
        project_id: &ProjectId,
        hash: &str,
        extension: &str,
        bytes: &[u8],
    ) -> Result<String, BlobError> {
        if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(BlobError::Invalid("hash 必须是 64 位十六进制".into()));
        }
        if extension.is_empty()
            || extension.len() > 16
            || !extension.chars().all(|c| c.is_ascii_alphanumeric())
        {
            return Err(BlobError::Invalid("扩展名不合法".into()));
        }

        let rel_path = format!("projects/{project_id}/assets/{hash}.{extension}");
        let target = self.root.join(&rel_path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| BlobError::Io(format!("{}: {e}", parent.display())))?;
        }
        if !target.exists() {
            std::fs::write(&target, bytes)
                .map_err(|e| BlobError::Io(format!("{}: {e}", target.display())))?;
        }
        Ok(rel_path)
    }

    fn exists(&self, rel_path: &str) -> bool {
        is_safe_rel_path(rel_path) && self.root.join(rel_path).is_file()
    }

    fn remove(&self, rel_path: &str) -> Result<bool, BlobError> {
        if !is_safe_rel_path(rel_path) {
            return Err(BlobError::Invalid("素材路径不合法".into()));
        }
        let path = self.root.join(rel_path);
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(BlobError::Io(format!("{}: {error}", path.display()))),
        }
    }

    fn read(&self, rel_path: &str) -> Result<Vec<u8>, BlobError> {
        if !is_safe_rel_path(rel_path) {
            return Err(BlobError::Invalid("素材路径不合法".into()));
        }
        let path = self.root.join(rel_path);
        std::fs::read(&path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                BlobError::NotFound(rel_path.to_string())
            } else {
                BlobError::Io(format!("{}: {e}", path.display()))
            }
        })
    }
}

fn is_safe_rel_path(rel_path: &str) -> bool {
    !rel_path.is_empty()
        && !rel_path.starts_with('/')
        && rel_path.starts_with("projects/")
        && rel_path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root() -> PathBuf {
        std::env::temp_dir().join(format!("sdw-blob-test-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn writes_content_addressed_file_and_is_idempotent() {
        let root = temp_root();
        let store = LocalBlobStore::new(&root);
        let pid = ProjectId::new();
        let hash = "a".repeat(64);

        let rel = store.put(&pid, &hash, "png", b"data").unwrap();
        let path = store.path_for(&rel);
        assert_eq!(std::fs::read(&path).unwrap(), b"data");
        assert_eq!(store.read(&rel).unwrap(), b"data");

        // 第二次写入不改动已有文件。
        let rel2 = store.put(&pid, &hash, "png", b"other").unwrap();
        assert_eq!(rel, rel2);
        assert_eq!(store.read(&rel).unwrap(), b"data");

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn read_rejects_traversal_and_missing_file() {
        let root = temp_root();
        let store = LocalBlobStore::new(&root);
        assert!(matches!(
            store.read("../etc/passwd").unwrap_err(),
            BlobError::Invalid(_)
        ));
        assert!(matches!(
            store.read("projects/x/../../y").unwrap_err(),
            BlobError::Invalid(_)
        ));
        assert!(matches!(
            store.read("projects/x/assets/missing.png").unwrap_err(),
            BlobError::NotFound(_)
        ));
    }

    #[test]
    fn rejects_bad_hash_and_extension() {
        let root = temp_root();
        let store = LocalBlobStore::new(&root);
        let pid = ProjectId::new();
        assert!(store.put(&pid, "short", "png", b"x").is_err());
        assert!(store.put(&pid, &"z".repeat(64), "png", b"x").is_err());
        assert!(store.put(&pid, &"a".repeat(64), "../x", b"x").is_err());
        assert!(store.put(&pid, &"a".repeat(64), "", b"x").is_err());
    }
}
