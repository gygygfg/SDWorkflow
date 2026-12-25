//! 用 ffmpeg 从视频里抽一帧（镜头分析用），纯本地计算、不调用模型。

use std::path::PathBuf;

use sdw_app::ports::{AssetBytes, FrameExtractor};

use crate::hidden_command;

/// 抽帧最长边；过大的帧会浪费带宽和 token，统一缩到 1280。
const MAX_WIDTH: u32 = 1280;

pub struct FfmpegFrameExtractor;

impl Default for FfmpegFrameExtractor {
    fn default() -> Self {
        Self::new()
    }
}

impl FfmpegFrameExtractor {
    pub fn new() -> Self {
        Self
    }
}

impl FrameExtractor for FfmpegFrameExtractor {
    fn extract(&self, bytes: &[u8], extension: &str, at_s: f64) -> Result<AssetBytes, String> {
        self.extract_many(bytes, extension, &[at_s])?
            .into_iter()
            .next()
            .ok_or_else(|| "没有抽到帧".to_string())
    }

    fn extract_last(&self, bytes: &[u8], extension: &str) -> Result<AssetBytes, String> {
        if bytes.is_empty() {
            return Err("视频文件为空".into());
        }
        let ext = sanitize_extension(extension);
        let stamp = uuid::Uuid::now_v7();
        let input = std::env::temp_dir().join(format!("sdw-lastframe-in-{stamp}.{ext}"));
        let output = std::env::temp_dir().join(format!("sdw-lastframe-out-{stamp}.jpg"));
        let _guard = TempFiles([input.clone(), output.clone()]);
        std::fs::write(&input, bytes).map_err(|e| format!("写入临时视频失败: {e}"))?;
        // 取最后 1 秒倒序抽第一帧，拿到真正的最后一帧；视频不足 1 秒时从头开始。
        let scale = format!("reverse,scale='min({MAX_WIDTH},iw)':-2");
        let status = hidden_command("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-sseof",
                "-1",
                "-i",
            ])
            .arg(&input)
            .args(["-frames:v", "1", "-vf", &scale, "-q:v", "3"])
            .arg(&output)
            .status()
            .map_err(|e| format!("ffmpeg 启动失败: {e}"))?;
        if !status.success() {
            return Err("ffmpeg 末帧抽取失败".into());
        }
        let frame = std::fs::read(&output).map_err(|e| format!("读取末帧结果失败: {e}"))?;
        if frame.is_empty() {
            return Err("末帧结果为空".into());
        }
        Ok(AssetBytes {
            bytes: frame,
            mime: "image/jpeg".into(),
        })
    }

    /// 逐镜头分析一次抽很多帧；临时视频只写一次，避免整段视频被反复落盘。
    fn extract_many(
        &self,
        bytes: &[u8],
        extension: &str,
        times: &[f64],
    ) -> Result<Vec<AssetBytes>, String> {
        let mut frames = Vec::with_capacity(times.len());
        self.extract_many_with(bytes, extension, times, &mut |_, frame| {
            frames.push(frame);
            Ok(())
        })?;
        Ok(frames)
    }

    fn extract_many_with(
        &self,
        bytes: &[u8],
        extension: &str,
        times: &[f64],
        visit: &mut dyn FnMut(f64, AssetBytes) -> Result<(), String>,
    ) -> Result<(), String> {
        if bytes.is_empty() {
            return Err("视频文件为空".into());
        }
        if times.iter().any(|at_s| !at_s.is_finite() || *at_s < 0.0) {
            return Err("抽帧时间无效".into());
        }
        let ext = sanitize_extension(extension);
        let stamp = uuid::Uuid::now_v7();
        let input = std::env::temp_dir().join(format!("sdw-frame-in-{stamp}.{ext}"));
        let _guard = TempFiles([input.clone()]);
        std::fs::write(&input, bytes).map_err(|e| format!("写入临时视频失败: {e}"))?;

        let scale = format!("scale='min({MAX_WIDTH},iw)':-2");
        for (index, at_s) in times.iter().enumerate() {
            let output = std::env::temp_dir().join(format!("sdw-frame-out-{stamp}-{index}.jpg"));
            let frame = extract_one(&input, &output, &scale, *at_s);
            let _ = std::fs::remove_file(&output);
            visit(*at_s, frame?)?;
        }
        Ok(())
    }
}

fn extract_one(
    input: &std::path::Path,
    output: &std::path::Path,
    scale: &str,
    at_s: f64,
) -> Result<AssetBytes, String> {
    let status = hidden_command("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .arg("-ss")
        .arg(format!("{at_s:.3}"))
        .arg("-i")
        .arg(input)
        .args(["-frames:v", "1", "-vf", scale, "-q:v", "3"])
        .arg(output)
        .status()
        .map_err(|e| format!("ffmpeg 启动失败: {e}"))?;
    if !status.success() {
        return Err("ffmpeg 抽帧失败".into());
    }
    if !output.exists() {
        return Err("ffmpeg 没有输出帧".into());
    }
    let frame = std::fs::read(output).map_err(|e| format!("读取抽帧结果失败: {e}"))?;
    if frame.is_empty() {
        return Err("抽帧结果为空".into());
    }
    Ok(AssetBytes {
        bytes: frame,
        mime: "image/jpeg".into(),
    })
}

struct TempFiles<const N: usize>([PathBuf; N]);

impl<const N: usize> Drop for TempFiles<N> {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn sanitize_extension(extension: &str) -> String {
    let ext: String = extension
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect();
    if ext.is_empty() {
        "mp4".to_string()
    } else {
        ext
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn make_video(dir: &Path) -> PathBuf {
        let path = dir.join("clip.mp4");
        let status = hidden_command("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=320x180:rate=10",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        path
    }

    #[test]
    fn extracts_jpeg_frame_at_requested_time() {
        if hidden_command("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("sdw-frame-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = make_video(&dir);
        let bytes = std::fs::read(&path).unwrap();

        let frame = FfmpegFrameExtractor::new()
            .extract(&bytes, "mp4", 1.0)
            .unwrap();
        assert_eq!(frame.mime, "image/jpeg");
        assert_eq!(&frame.bytes[..2], &[0xFF, 0xD8]);
        assert!(frame.bytes.len() > 100);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn extracts_last_frame_distinct_from_first() {
        if hidden_command("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("sdw-frame-last-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = make_video(&dir);
        let bytes = std::fs::read(&path).unwrap();
        let extractor = FfmpegFrameExtractor::new();
        let first = extractor.extract(&bytes, "mp4", 0.0).unwrap();
        let last = extractor.extract_last(&bytes, "mp4").unwrap();
        assert_eq!(last.mime, "image/jpeg");
        assert_eq!(&last.bytes[..2], &[0xFF, 0xD8]);
        assert_ne!(first.bytes, last.bytes, "末帧不应误抽成首帧");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_invalid_inputs() {
        let extractor = FfmpegFrameExtractor::new();
        assert!(extractor.extract(b"", "mp4", 1.0).is_err());
        assert!(extractor.extract(b"not-a-video", "mp4", 1.0).is_err());
        assert!(extractor.extract(b"x", "mp4", -1.0).is_err());
    }
}
