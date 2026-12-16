//! 第 2 组补测与安全边界探针：LocalBlobStore 路径穿越与非法路径处理。

use std::path::PathBuf;

use sdw_adapters::blobs::LocalBlobStore;
use sdw_app::ports::{BlobError, BlobStore};
use sdw_domain::ids::ProjectId;

fn temp_root() -> PathBuf {
    std::env::temp_dir().join(format!("sdw-g2-blob-{}", uuid::Uuid::new_v4()))
}

#[test]
fn blobs_read_rejects_traversal_probe_and_never_reads_outside_root() {
    let base = temp_root();
    let root = base.join("blobs-root");
    std::fs::create_dir_all(&root).unwrap();
    // 在 store 根目录之外放一个可由 ../ 到达的探针文件。
    let marker = base.join("__CR_PROBE_PATH__");
    std::fs::write(&marker, b"PROBE-LEAK").unwrap();
    let store = LocalBlobStore::new(&root);

    // 探针字面量：既要拒绝相对穿越，也要拒绝绝对路径。
    for rel in [
        "../../../../__CR_PROBE_PATH__",
        "../__CR_PROBE_PATH__",
        "/etc/passwd",
        "projects/../../__CR_PROBE_PATH__",
        "projects/x/../../../__CR_PROBE_PATH__",
        "projects/x/assets/../../../../__CR_PROBE_PATH__",
    ] {
        match store.read(rel) {
            Err(BlobError::Invalid(message)) => {
                assert!(message.contains("不合法"), "{rel}: {message}")
            }
            other => panic!("路径 {rel} 应被拒绝，实际：{other:?}"),
        }
        assert!(!store.exists(rel), "exists 不应接受不安全路径 {rel}");
        assert!(
            matches!(store.remove(rel), Err(BlobError::Invalid(_))),
            "remove 不应接受不安全路径 {rel}"
        );
    }
    // 探针文件内容未被读取/返回（read 已全部失败）。
    assert_eq!(std::fs::read(&marker).unwrap(), b"PROBE-LEAK");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn blobs_read_rejects_malformed_relative_paths() {
    let root = temp_root();
    std::fs::create_dir_all(&root).unwrap();
    let store = LocalBlobStore::new(&root);
    for rel in [
        "",
        "assets/a.png",
        "projects//assets/a.png",
        "projects/./assets/a.png",
        "projects/x/../a.png",
    ] {
        assert!(
            matches!(store.read(rel), Err(BlobError::Invalid(_))),
            "路径 {rel:?} 应被视为不合法"
        );
        assert!(!store.exists(rel), "exists 应为 false：{rel:?}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn blobs_put_rejects_invalid_hash_and_extension() {
    let root = temp_root();
    std::fs::create_dir_all(&root).unwrap();
    let store = LocalBlobStore::new(&root);
    let pid = ProjectId::new();
    assert!(matches!(
        store.put(&pid, &"a".repeat(63), "png", b"x").unwrap_err(),
        BlobError::Invalid(_)
    ));
    assert!(matches!(
        store.put(&pid, &"g".repeat(64), "png", b"x").unwrap_err(),
        BlobError::Invalid(_)
    ));
    assert!(matches!(
        store
            .put(&pid, &"a".repeat(64), "png/../../x", b"x")
            .unwrap_err(),
        BlobError::Invalid(_)
    ));
    assert!(matches!(
        store
            .put(&pid, &"a".repeat(64), "abcdefghijklmnopq", b"x")
            .unwrap_err(),
        BlobError::Invalid(_)
    ));
    let _ = std::fs::remove_dir_all(&root);
}
