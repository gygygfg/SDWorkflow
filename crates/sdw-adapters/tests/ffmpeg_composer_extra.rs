//! ffmpeg 合成器补测：空片段/空帧拒绝、缺失素材文件校验与 ffmpeg 失败路径。

use std::path::PathBuf;

use sdw_adapters::FfmpegComposer;
use sdw_app::ports::{
    ComposeAudioClip, ComposeClip, ComposeOverlay, ComposeSpec, FrameSequenceSpec, VideoComposer,
};
use sdw_domain::asset::AssetKind;
use sdw_domain::ids::ProjectId;

fn temp_root(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sdw-ffmpeg-{tag}-{}", uuid::Uuid::new_v4()));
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
        effect: None,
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

#[test]
fn compose_rejects_empty_clips_ffmpeg_rs_34() {
    let root = temp_root("empty-clips");
    let composer = FfmpegComposer::new(&root);
    let error = composer.compose(&spec("e1", Vec::new())).unwrap_err();
    assert!(error.contains("没有可合成片段"), "{error}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn compose_frames_rejects_empty_frames_ffmpeg_rs_71() {
    let root = temp_root("empty-frames");
    let composer = FfmpegComposer::new(&root);
    let spec = FrameSequenceSpec {
        project_id: ProjectId::new(),
        width: 32,
        height: 32,
        fps: 10,
        frames: Vec::new(),
    };
    let error = composer.compose_frames(&spec).unwrap_err();
    assert!(error.contains("没有可合成的帧"), "{error}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn compose_frames_missing_file_errors_ffmpeg_rs_115() {
    let root = temp_root("missing-frame");
    let composer = FfmpegComposer::new(&root);
    let spec = FrameSequenceSpec {
        project_id: ProjectId::new(),
        width: 32,
        height: 32,
        fps: 10,
        frames: vec!["missing.png".into()],
    };
    let error = composer.compose_frames(&spec).unwrap_err();
    assert!(error.contains("素材文件不存在"), "{error}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn compose_missing_main_clip_errors_ffmpeg_rs_231() {
    let root = temp_root("missing-clip");
    let composer = FfmpegComposer::new(&root);
    let error = composer
        .compose(&spec("m1", vec![clip("missing.png", 500)]))
        .unwrap_err();
    assert!(error.contains("素材文件不存在"), "{error}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn compose_missing_overlay_errors_ffmpeg_rs_249() {
    let root = temp_root("missing-overlay");
    std::fs::write(root.join("a.png"), b"not-a-real-png").unwrap();
    let composer = FfmpegComposer::new(&root);
    let mut s = spec("o1", vec![clip("a.png", 500)]);
    s.overlays = vec![ComposeOverlay {
        rel_path: "missing-overlay.png".into(),
        kind: AssetKind::Image,
        start_ms: 0,
        duration_ms: 200,
        effect: None,
        source_in_ms: 0,
        speed: 1.0,
        fade_in_ms: 0,
        fade_out_ms: 0,
        x: 0.0,
        y: 0.0,
        scale: 0.5,
        opacity: 1.0,
    }];
    let error = composer.compose(&s).unwrap_err();
    assert!(error.contains("叠加素材文件不存在"), "{error}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn compose_missing_audio_errors_ffmpeg_rs_269() {
    let root = temp_root("missing-audio");
    std::fs::write(root.join("a.png"), b"not-a-real-png").unwrap();
    let composer = FfmpegComposer::new(&root);
    let mut s = spec("a1", vec![clip("a.png", 500)]);
    s.audio = vec![ComposeAudioClip {
        rel_path: "missing.wav".into(),
        start_ms: 0,
        duration_ms: 200,
        source_in_ms: 0,
        speed: 1.0,
        volume: 1.0,
        fade_in_ms: 0,
        fade_out_ms: 0,
    }];
    let error = composer.compose(&s).unwrap_err();
    assert!(error.contains("音频文件不存在"), "{error}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn compose_reports_ffmpeg_failure_stderr_ffmpeg_rs_162() {
    let root = temp_root("ffmpeg-fail");
    let composer = FfmpegComposer::new(&root);
    if !composer.is_available() {
        let _ = std::fs::remove_dir_all(root);
        return;
    }
    // 扩展名是 png 但内容损坏，ffmpeg 会以非 0 退出。
    std::fs::write(root.join("a.png"), b"definitely not a png").unwrap();
    let error = composer
        .compose(&spec("f1", vec![clip("a.png", 500)]))
        .unwrap_err();
    assert!(error.contains("ffmpeg 失败"), "{error}");
    let _ = std::fs::remove_dir_all(root);
}
