//! 用 ffmpeg 做本地镜头切分（场景变化检测），不调用模型、不产生费用。

use std::path::{Path, PathBuf};

use sdw_app::ports::{DetectedShots, ShotDetector};

use crate::hidden_command;

const SCENE_THRESHOLD: f64 = 0.3;
const MIN_SHOT_S: f64 = 0.1;

pub struct FfmpegShotDetector;

impl Default for FfmpegShotDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl FfmpegShotDetector {
    pub fn new() -> Self {
        Self
    }
}

impl ShotDetector for FfmpegShotDetector {
    fn detect(&self, bytes: &[u8], extension: &str) -> Result<DetectedShots, String> {
        if bytes.is_empty() {
            return Err("视频文件为空".into());
        }
        let ext: String = extension
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(8)
            .collect();
        let ext = if ext.is_empty() {
            "mp4".to_string()
        } else {
            ext
        };
        let path = std::env::temp_dir().join(format!("sdw-shots-{}.{}", uuid::Uuid::now_v7(), ext));
        let _guard = TempFile(path.clone());
        std::fs::write(&path, bytes).map_err(|e| format!("写入临时视频失败: {e}"))?;

        let duration = probe_duration(&path)?;
        if duration <= 0.0 {
            return Err("视频时长无效".into());
        }
        let cuts = detect_cuts(&path)?;
        Ok(DetectedShots {
            duration_s: round3(duration),
            shots: build_shots(duration, cuts),
        })
    }
}

struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn probe_duration(path: &Path) -> Result<f64, String> {
    let output = hidden_command("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=nw=1:nk=1",
        ])
        .arg(path)
        .output()
        .map_err(|e| format!("ffprobe 启动失败: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "ffprobe 失败: {}",
            String::from_utf8_lossy(&output.stderr)
                .chars()
                .take(300)
                .collect::<String>()
        ));
    }
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<f64>()
        .map_err(|e| format!("ffprobe 时长解析失败: {e}"))
}

fn detect_cuts(path: &Path) -> Result<Vec<f64>, String> {
    let filter = format!("select='gt(scene,{SCENE_THRESHOLD})',showinfo");
    let output = hidden_command("ffmpeg")
        .args(["-hide_banner", "-nostats", "-i"])
        .arg(path)
        .args(["-filter:v", &filter, "-an", "-f", "null", "-"])
        .output()
        .map_err(|e| format!("ffmpeg 启动失败: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "ffmpeg 镜头检测失败: {}",
            String::from_utf8_lossy(&output.stderr)
                .chars()
                .take(300)
                .collect::<String>()
        ));
    }
    Ok(parse_cut_times(&String::from_utf8_lossy(&output.stderr)))
}

fn parse_cut_times(stderr: &str) -> Vec<f64> {
    let mut times = Vec::new();
    for line in stderr.lines() {
        let Some(rest) = line.split("pts_time:").nth(1) else {
            continue;
        };
        let token: String = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        if let Ok(time) = token.parse::<f64>() {
            if time.is_finite() && time > 0.0 {
                times.push(round3(time));
            }
        }
    }
    times.sort_by(f64::total_cmp);
    times.dedup_by(|a, b| (*a - *b).abs() < 0.05);
    times
}

fn build_shots(duration: f64, cuts: Vec<f64>) -> Vec<(f64, f64)> {
    let mut shots = Vec::new();
    let mut start = 0.0;
    for cut in cuts {
        if cut - start < MIN_SHOT_S || duration - cut < MIN_SHOT_S {
            continue;
        }
        shots.push((round3(start), round3(cut)));
        start = cut;
    }
    if duration - start >= MIN_SHOT_S {
        shots.push((round3(start), round3(duration)));
    } else if let Some(last) = shots.last_mut() {
        last.1 = round3(duration);
    }
    if shots.is_empty() {
        shots.push((0.0, round3(duration)));
    }
    shots
}

fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_positive_showinfo_times_and_ignores_noise() {
        let stderr = "[Parsed_showinfo_1 @ 0x1] n:0 pts:0 pts_time:0.0 pos:0\n\
                      [Parsed_showinfo_1 @ 0x1] n:1 pts:512 pts_time:1.024 pos:100\n\
                      [Parsed_showinfo_1 @ 0x1] n:2 pts:1024 pts_time:2.048 pos:200\n";
        assert_eq!(parse_cut_times(stderr), vec![1.024, 2.048]);
    }

    #[test]
    fn builds_contiguous_shots_and_merges_tiny_tail() {
        assert_eq!(
            build_shots(10.0, vec![2.0, 5.0]),
            vec![(0.0, 2.0), (2.0, 5.0), (5.0, 10.0)]
        );
        assert_eq!(build_shots(10.0, vec![9.98]), vec![(0.0, 10.0)]);
        assert_eq!(build_shots(0.5, vec![]), vec![(0.0, 0.5)]);
    }

    #[test]
    fn detects_shots_in_generated_video() {
        if hidden_command("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("sdw-shot-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.mp4");
        let status = hidden_command("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=64x36:rate=10",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        let bytes = std::fs::read(&path).unwrap();
        let result = FfmpegShotDetector::new().detect(&bytes, "mp4").unwrap();
        assert!(
            (result.duration_s - 2.0).abs() < 0.3,
            "{}",
            result.duration_s
        );
        assert!(!result.shots.is_empty());
        assert!((result.shots[0].0 - 0.0).abs() < 0.001);
        assert!((result.shots.last().unwrap().1 - result.duration_s).abs() < 0.11);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
