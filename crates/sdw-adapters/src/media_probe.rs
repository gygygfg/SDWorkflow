//! 媒体体检：图片读头部尺寸，音视频走 ffprobe。
//!
//! 这里只返回事实，不决定 pass/warn/fail；判定在 `sdw-app::asset`，
//! 这样没有 ffmpeg 的测试环境也能覆盖质量策略。

use std::io::Cursor;

use sdw_app::ports::{MediaFacts, MediaProbe, MediaProbeOutcome};

use crate::hidden_command;
use sdw_domain::asset::AssetKind;

pub struct FfmpegMediaProbe;

impl Default for FfmpegMediaProbe {
    fn default() -> Self {
        Self::new()
    }
}

impl FfmpegMediaProbe {
    pub fn new() -> Self {
        Self
    }
}

impl MediaProbe for FfmpegMediaProbe {
    fn probe(&self, bytes: &[u8], kind: AssetKind, extension: &str) -> MediaProbeOutcome {
        match kind {
            AssetKind::Image => probe_image(bytes),
            AssetKind::Video | AssetKind::Audio => probe_av(bytes, extension),
            AssetKind::Text | AssetKind::Other => MediaProbeOutcome::Unsupported,
        }
    }
}

fn probe_image(bytes: &[u8]) -> MediaProbeOutcome {
    if bytes.is_empty() {
        return MediaProbeOutcome::Invalid("空图片".into());
    }
    let reader = match image::ImageReader::new(Cursor::new(bytes)).with_guessed_format() {
        Ok(reader) => reader,
        Err(error) => return MediaProbeOutcome::Invalid(format!("图片格式识别失败: {error}")),
    };
    match reader.into_dimensions() {
        Ok((width, height)) => MediaProbeOutcome::Facts(MediaFacts {
            width: Some(width),
            height: Some(height),
            has_video: false,
            has_audio: false,
            ..MediaFacts::default()
        }),
        Err(error) => MediaProbeOutcome::Invalid(format!("图片解码失败: {error}")),
    }
}

fn probe_av(bytes: &[u8], extension: &str) -> MediaProbeOutcome {
    if bytes.is_empty() {
        return MediaProbeOutcome::Invalid("空媒体文件".into());
    }
    let extension = sanitize_extension(extension);
    let stamp = uuid::Uuid::now_v7();
    let input = std::env::temp_dir().join(format!("sdw-probe-{stamp}.{extension}"));
    if let Err(error) = std::fs::write(&input, bytes) {
        return MediaProbeOutcome::Invalid(format!("写入临时文件失败: {error}"));
    }
    let result = hidden_command("ffprobe")
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_streams",
            "-show_format",
        ])
        .arg(&input)
        .output();
    let _ = std::fs::remove_file(&input);
    let output = match result {
        Ok(output) => output,
        Err(_) => return MediaProbeOutcome::Unavailable("ffprobe 不可用".into()),
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return MediaProbeOutcome::Invalid(format!(
            "ffprobe 失败: {}",
            stderr.chars().take(200).collect::<String>()
        ));
    }
    let value: serde_json::Value = match serde_json::from_slice(&output.stdout) {
        Ok(value) => value,
        Err(error) => return MediaProbeOutcome::Invalid(format!("ffprobe 输出无效: {error}")),
    };
    let mut facts = MediaFacts::default();
    if let Some(streams) = value["streams"].as_array() {
        for stream in streams {
            match stream["codec_type"].as_str() {
                Some("video") => {
                    facts.has_video = true;
                    facts.width = stream["width"].as_u64().map(|value| value as u32);
                    facts.height = stream["height"].as_u64().map(|value| value as u32);
                }
                Some("audio") => facts.has_audio = true,
                _ => {}
            }
        }
    }
    let seconds = value["format"]["duration"]
        .as_str()
        .and_then(|text| text.parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value >= 0.0);
    facts.duration_ms = seconds.map(|value| (value * 1000.0).round() as u64);
    MediaProbeOutcome::Facts(facts)
}

fn sanitize_extension(extension: &str) -> String {
    let ext = extension.trim().to_ascii_lowercase();
    if !ext.is_empty() && ext.len() <= 8 && ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        ext
    } else {
        "bin".into()
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(width, height, image::Rgba([1, 2, 3, 255]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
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
    fn probe_reads_image_dimensions_without_decoding_pixels() {
        let outcome = FfmpegMediaProbe::new().probe(&png(320, 180), AssetKind::Image, "png");
        match outcome {
            MediaProbeOutcome::Facts(facts) => {
                assert_eq!(facts.width, Some(320));
                assert_eq!(facts.height, Some(180));
                assert!(!facts.has_video && !facts.has_audio);
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn probe_marks_corrupt_images_invalid() {
        let outcome = FfmpegMediaProbe::new().probe(b"not an image", AssetKind::Image, "png");
        assert!(matches!(outcome, MediaProbeOutcome::Invalid(_)));
    }

    #[test]
    fn probe_reads_audio_duration_when_ffprobe_available() {
        if hidden_command("ffprobe").arg("-version").output().is_err() {
            return;
        }
        let bytes = wav_silence(600);
        let outcome = FfmpegMediaProbe::new().probe(&bytes, AssetKind::Audio, "wav");
        match outcome {
            MediaProbeOutcome::Facts(facts) => {
                assert!(facts.has_audio);
                let duration = facts.duration_ms.unwrap_or(0);
                assert!((500..=700).contains(&duration), "{duration}");
            }
            other => panic!("unexpected: {other:?}"),
        }
    }
}
