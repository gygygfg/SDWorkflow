//! LocalBlobStore 补测：root()、remove 的非法路径/不存在/删除成功/IO 错误。

use std::path::PathBuf;

use sdw_adapters::LocalBlobStore;
use sdw_app::ports::{BlobError, BlobStore};

fn temp_root() -> PathBuf {
    std::env::temp_dir().join(format!("sdw-blob-extra-{}", uuid::Uuid::new_v4()))
}

#[test]
fn root_returns_configured_path_blobs_rs_18() {
    let root = temp_root();
    let store = LocalBlobStore::new(&root);
    assert_eq!(store.root(), root.as_path());
    assert_eq!(
        store.path_for("projects/p/assets/a.png"),
        root.join("projects/p/assets/a.png")
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn remove_rejects_unsafe_path_blobs_rs_63() {
    let root = temp_root();
    let store = LocalBlobStore::new(&root);
    for bad in [
        "",
        "/etc/passwd",
        "../x",
        "projects/../etc/passwd",
        "projects//x",
    ] {
        let error = store.remove(bad).unwrap_err();
        assert!(matches!(error, BlobError::Invalid(_)), "{bad}: {error:?}");
    }
}

#[test]
fn remove_missing_file_returns_false_blobs_rs_68() {
    let root = temp_root();
    let store = LocalBlobStore::new(&root);
    assert!(!store.remove("projects/p/assets/missing.png").unwrap());
}

#[test]
fn remove_directory_path_returns_io_error_blobs_rs_69() {
    let root = temp_root();
    let store = LocalBlobStore::new(&root);
    let dir = root.join("projects/p/assets/dir");
    std::fs::create_dir_all(&dir).unwrap();
    let error = store.remove("projects/p/assets/dir").unwrap_err();
    assert!(matches!(error, BlobError::Io(_)), "{error:?}");
    let _ = std::fs::remove_dir_all(root);
}
