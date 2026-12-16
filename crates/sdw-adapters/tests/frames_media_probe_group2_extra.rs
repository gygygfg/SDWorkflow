//! 第 2 组补测：抽帧器与媒体探针的输入校验和分支覆盖。

use std::process::Command;

use sdw_adapters::frames::FfmpegFrameExtractor;
use sdw_adapters::media_probe::FfmpegMediaProbe;
use sdw_app::ports::{FrameExtractor, MediaProbe, MediaProbeOutcome};
use sdw_domain::asset::AssetKind;

fn ffmpeg_available() -> bool {
    Command::new("ffmpeg").arg("-version").output().is_ok()
}

fn ffprobe_available() -> bool {
    Command::new("ffprobe").arg("-version").output().is_ok()
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(width, height, image::Rgba([1, 2, 3, 255]));
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn wav_silence(ms: u32) -> Vec<u8> {
    let rate = 8_000u32;
    let samples = rate as usize * ms as usize / 1000;
    let data_len = (samples * 2) as u32;
    let mut out = Vec::new();
    out.extend(b"RIFF");
    out.extend(&(36 + data_len).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(&16u32.to_le_bytes());
    out.extend(&1u16.to_le_bytes());
    out.extend(&1u16.to_le_bytes());
    out.extend(&rate.to_le_bytes());
    out.extend(&(rate * 2).to_le_bytes());
    out.extend(&2u16.to_le_bytes());
    out.extend(&16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(&data_len.to_le_bytes());
    out.extend(vec![0u8; samples * 2]);
    out
}

#[test]
fn frames_extract_many_rejects_empty_video_bytes() {
    let error = FfmpegFrameExtractor::new()
        .extract_many(b"", "mp4", &[0.0])
        .unwrap_err();
    assert!(error.contains("视频文件为空"), "{error}");
}

#[test]
fn frames_extract_many_rejects_non_finite_and_negative_times() {
    let extractor = FfmpegFrameExtractor::new();
    for bad in [f64::NAN, f64::INFINITY, -0.5] {
        let error = extractor
            .extract_many(b"raw-bytes", "mp4", &[1.0, bad])
            .unwrap_err();
        assert!(error.contains("抽帧时间无效"), "{bad}: {error}");
    }
}

#[test]
fn frames_extract_many_with_empty_times_returns_no_frames() {
    // 空 times 不启动 ffmpeg，直接返回空帧列表（仅写入并清理临时输入）。
    let frames = FfmpegFrameExtractor::new()
        .extract_many(b"some-bytes", "../../evil", &[])
        .unwrap();
    assert!(frames.is_empty());
}

#[test]
fn frames_extract_many_reads_two_jpeg_frames_when_ffmpeg_available() {
    if !ffmpeg_available() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("sdw-g2-frames-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let clip = dir.join("clip.mp4");
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=160x90:rate=10",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&clip)
        .status()
        .unwrap();
    assert!(status.success());
    let bytes = std::fs::read(&clip).unwrap();

    let frames = FfmpegFrameExtractor::new()
        .extract_many(&bytes, "mp4", &[0.2, 1.0])
        .unwrap();
    assert_eq!(frames.len(), 2);
    for frame in &frames {
        assert_eq!(frame.mime, "image/jpeg");
        assert_eq!(&frame.bytes[..2], &[0xFF, 0xD8]);
        assert!(!frame.bytes.is_empty());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn media_probe_reads_image_dimensions() {
    let outcome = FfmpegMediaProbe::new().probe(&png(64, 48), AssetKind::Image, "png");
    match outcome {
        MediaProbeOutcome::Facts(facts) => {
            assert_eq!(facts.width, Some(64));
            assert_eq!(facts.height, Some(48));
            assert!(!facts.has_video);
            assert!(!facts.has_audio);
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn media_probe_empty_image_is_invalid() {
    let outcome = FfmpegMediaProbe::new().probe(b"", AssetKind::Image, "png");
    assert!(
        matches!(outcome, MediaProbeOutcome::Invalid(_)),
        "{outcome:?}"
    );
}

#[test]
fn media_probe_corrupt_image_is_invalid() {
    let outcome = FfmpegMediaProbe::new().probe(b"not an image", AssetKind::Image, "png");
    assert!(
        matches!(outcome, MediaProbeOutcome::Invalid(_)),
        "{outcome:?}"
    );
}

#[test]
fn media_probe_empty_audio_is_invalid() {
    let outcome = FfmpegMediaProbe::new().probe(b"", AssetKind::Audio, "wav");
    match outcome {
        MediaProbeOutcome::Invalid(message) => assert!(message.contains("空媒体文件"), "{message}"),
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn media_probe_audio_facts_or_unavailable() {
    let bytes = wav_silence(600);
    let outcome = FfmpegMediaProbe::new().probe(&bytes, AssetKind::Audio, "wav");
    if ffprobe_available() {
        match outcome {
            MediaProbeOutcome::Facts(facts) => {
                assert!(facts.has_audio, "{facts:?}");
                let duration = facts.duration_ms.unwrap_or(0);
                assert!((500..=700).contains(&duration), "{duration}");
            }
            other => panic!("unexpected: {other:?}"),
        }
    } else {
        match outcome {
            MediaProbeOutcome::Unavailable(message) => {
                assert!(message.contains("ffprobe"), "{message}")
            }
            other => panic!("unexpected when ffprobe missing: {other:?}"),
        }
    }
}
