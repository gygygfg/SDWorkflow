//! ffmpeg 适配器安全边界探针：
//! - 命令行注入（ffmpeg.rs:155 run_ffmpeg，args 通过 Command::args 传 argv，不经 shell）
//! - 原型污染字样探针（ffmpeg.rs:228 build_args root/spec、ffmpeg.rs:374 target）
//! 所有探针都在临时目录内运行，不访问外部资源，不执行任何破坏性命令。

use std::path::{Path, PathBuf};

use base64::Engine;
use sdw_adapters::FfmpegComposer;
use sdw_app::ports::{ComposeClip, ComposeSpec, ComposeSubtitle, ComposeOverlay, VideoComposer};
use sdw_domain::asset::AssetKind;
use sdw_domain::ids::ProjectId;

const CMD_PROBE: &str = "; printf __CR_PROBE_CMD__; #";
const PROTO_PROBE: &str = "__proto__[polluted]=__CR_PROBE_PROTO__";
const TINY_PNG_BASE64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

fn tiny_png() -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(TINY_PNG_BASE64)
        .unwrap()
}

fn temp_root(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sdw-probe-{tag}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn clip(rel_path: &str, duration_ms: u64) -> ComposeClip {
    ComposeClip {
        rel_path: rel_path.into(),
        kind: AssetKind::Image,
        start_ms: 0,
        duration_ms,
        transition: None,
        source_in_ms: 0,
        speed: 1.0,
        volume: 1.0,
        fade_in_ms: 0,
        fade_out_ms: 0,
    }
}

fn spec(id: &str, clips: Vec<ComposeClip>) -> ComposeSpec {
    ComposeSpec {
        id: id.into(),
        project_id: ProjectId::new(),
        width: 32,
        height: 32,
        fps: 10,
        clips,
        overlays: Vec::new(),
        audio: Vec::new(),
        subtitles: Vec::new(),
    }
}

/// 递归检查目录内是否存在名为 `name` 的条目。
fn contains_entry_named(dir: &Path, name: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy() == name {
            return true;
        }
        if entry.path().is_dir() && contains_entry_named(&entry.path(), name) {
            return true;
        }
    }
    false
}

/// 递归检查目录内是否有任何路径包含 `../` 越界形态。
fn contains_parent_escape(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let text = entry.path().to_string_lossy().to_string();
        if text.contains("/../") || text.ends_with("/..") {
            return true;
        }
        if entry.path().is_dir() && contains_parent_escape(&entry.path()) {
            return true;
        }
    }
    false
}

#[test]
fn run_ffmpeg_missing_probe_path_is_literal_not_shell_ffmpeg_rs_155() {
    let root = temp_root("cmd-missing");
    let composer = FfmpegComposer::new(&root);
    // 含 shell 元字符的 rel_path 不存在：必须在 build_args 的路径存在性校验处被拒，
    // 错误信息原样回显路径，证明 `;` 没有被 shell 解释执行。
    let error = composer
        .compose(&spec("cmd1", vec![clip(CMD_PROBE, 500)]))
        .unwrap_err();
    assert!(error.contains("素材文件不存在"), "{error}");
    assert!(error.contains(CMD_PROBE), "{error}");
    assert!(!contains_entry_named(&root, "__CR_PROBE_CMD__"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn run_ffmpeg_existing_probe_file_passed_as_argv_ffmpeg_rs_155() {
    let root = temp_root("cmd-existing");
    // 文件名就是探针字符串：若走 shell 解析，`;` 会截断命令；argv 方式则作为单个
    // 输入文件名传给 ffmpeg，合法图片可正常合成，且不会执行探针命令。
    // 必须在 build_args 存在性校验前写好（build_args 只检查 exists）。
    let file = root.join(CMD_PROBE);
    std::fs::write(&file, tiny_png()).unwrap();
    let composer = FfmpegComposer::new(&root);
    if composer.is_available() {
        let (rel_path, bytes, _) = composer
            .compose(&spec("cmd2", vec![clip(CMD_PROBE, 500)]))
            .unwrap();
        assert!(bytes > 0);
        assert!(composer.read(&rel_path).is_ok());
    } else {
        let error = composer
            .compose(&spec("cmd2", vec![clip(CMD_PROBE, 500)]))
            .unwrap_err();
        assert!(error.contains("ffmpeg 启动失败"), "{error}");
    }
    assert!(!contains_entry_named(&root, "__CR_PROBE_CMD__"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn build_args_root_probe_is_literal_path_ffmpeg_rs_228() {
    let root = temp_root("proto-root");
    let composer = FfmpegComposer::new(&root);
    // root 参数拼出的路径只能落在 root 内，探针字符串按字面量处理。
    let error = composer
        .compose(&spec("proto1", vec![clip(PROTO_PROBE, 500)]))
        .unwrap_err();
    assert!(error.contains("素材文件不存在"), "{error}");
    assert!(error.contains(PROTO_PROBE), "{error}");
    assert!(!contains_entry_named(&root, "__proto__"));
    // 导出读取入口也必须拒绝非 exports/ 前缀的路径。
    let read_error = composer.read(PROTO_PROBE).unwrap_err();
    assert!(read_error.contains("导出路径不合法"), "{read_error}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn build_args_spec_probe_fields_are_not_interpreted_ffmpeg_rs_228() {
    let root = temp_root("proto-spec");
    std::fs::write(root.join("a.png"), tiny_png()).unwrap();
    let mut s = spec(PROTO_PROBE, vec![clip("a.png", 500)]);
    s.overlays = vec![ComposeOverlay {
        rel_path: PROTO_PROBE.into(),
        kind: AssetKind::Image,
        start_ms: 0,
        duration_ms: 200,
        source_in_ms: 0,
        speed: 1.0,
        fade_in_ms: 0,
        fade_out_ms: 0,
        x: 0.0,
        y: 0.0,
        scale: 0.5,
        opacity: 1.0,
    }];
    s.subtitles = vec![ComposeSubtitle {
        start_ms: 0,
        end_ms: 200,
        text: PROTO_PROBE.into(),
    }];
    let composer = FfmpegComposer::new(&root);
    let error = composer.compose(&s).unwrap_err();
    assert!(error.contains("叠加素材文件不存在"), "{error}");
    assert!(error.contains(PROTO_PROBE), "{error}");
    assert!(!contains_entry_named(&root, "__proto__"));
    assert!(!contains_parent_escape(&root));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn build_args_target_probe_stays_inside_root_ffmpeg_rs_374() {
    let root = temp_root("proto-target");
    std::fs::write(root.join("a.png"), tiny_png()).unwrap();
    let project_id = ProjectId::new();
    let mut s = spec(PROTO_PROBE, vec![clip("a.png", 500)]);
    s.project_id = project_id;
    let composer = FfmpegComposer::new(&root);
    // 目标文件名携带探针字符串；无论 ffmpeg 是否可用，目标路径必须留在
    // root/exports 下，不能污染 root 顶层。
    let result = composer.compose(&s);
    assert!(root.join("exports").is_dir());
    assert!(!root.join(format!("{PROTO_PROBE}.mp4")).exists());
    assert!(!contains_entry_named(&root, "__proto__"));
    assert!(!contains_parent_escape(&root));
    let rel = format!("exports/{project_id}/{PROTO_PROBE}.mp4");
    if composer.is_available() {
        let (written, bytes, _) = result.unwrap();
        assert_eq!(written, rel);
        assert!(bytes > 0);
        assert!(root.join(&rel).is_file());
        assert!(composer.read(&rel).is_ok());
    } else {
        let error = result.unwrap_err();
        assert!(error.contains("ffmpeg 启动失败"), "{error}");
    }
    let _ = std::fs::remove_dir_all(root);
}
