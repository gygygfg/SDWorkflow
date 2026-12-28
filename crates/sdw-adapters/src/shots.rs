//! 用 ffmpeg 做本地镜头切分与运动取证，不调用模型、不产生费用。

use std::path::{Path, PathBuf};

use sdw_app::ports::{
    DetectedShots, DetectedVideo, ShotDetector, ShotMotionEvidence, ShotMotionHint,
};

use crate::hidden_command;

const SCENE_THRESHOLD: f64 = 0.3;
const MIN_SHOT_S: f64 = 0.1;
const MOTION_WIDTH: usize = 64;
const MOTION_HEIGHT: usize = 36;
const MOTION_FRAME_BYTES: usize = MOTION_WIDTH * MOTION_HEIGHT;
const TARGET_MOTION_FPS: f64 = 4.0;
const MIN_MOTION_FPS: f64 = 0.25;
const MAX_MOTION_FRAMES: f64 = 6000.0;
const FREEZE_MEAN_DIFF: f64 = 0.75;
const FREEZE_CHANGED_RATIO: f64 = 0.005;
const CHANGED_PIXEL_DELTA: u8 = 12;
const TARGET_GLOBAL_SHIFT_SAMPLE_S: f64 = 0.5;
const MAX_GLOBAL_SHIFT_PAIRS: usize = 240;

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
        let (path, _guard) = write_temp_video(bytes, extension)?;
        detect_path(&path)
    }

    fn analyze_motion(
        &self,
        bytes: &[u8],
        extension: &str,
        shots: &[(f64, f64)],
    ) -> Result<Vec<ShotMotionEvidence>, String> {
        let (path, _guard) = write_temp_video(bytes, extension)?;
        analyze_motion_path(&path, shots)
    }

    fn detect_with_motion(&self, bytes: &[u8], extension: &str) -> Result<DetectedVideo, String> {
        let (path, _guard) = write_temp_video(bytes, extension)?;
        let shots = detect_path(&path)?;
        match analyze_motion_path(&path, &shots.shots) {
            Ok(evidence) if evidence.len() == shots.shots.len() => Ok(DetectedVideo {
                shots,
                motion_evidence: evidence,
                motion_error: None,
            }),
            Ok(evidence) => {
                let shot_count = shots.shots.len();
                Ok(DetectedVideo {
                    shots,
                    motion_evidence: Vec::new(),
                    motion_error: Some(format!(
                        "运动证据数量与镜头数不一致：证据 {}，镜头 {shot_count}",
                        evidence.len()
                    )),
                })
            }
            Err(error) => Ok(DetectedVideo {
                shots,
                motion_evidence: Vec::new(),
                motion_error: Some(error),
            }),
        }
    }
}

struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn write_temp_video(bytes: &[u8], extension: &str) -> Result<(PathBuf, TempFile), String> {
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
    let guard = TempFile(path.clone());
    std::fs::write(&path, bytes).map_err(|e| format!("写入临时视频失败: {e}"))?;
    Ok((path, guard))
}

fn detect_path(path: &Path) -> Result<DetectedShots, String> {
    let duration = probe_duration(path)?;
    if duration <= 0.0 {
        return Err("视频时长无效".into());
    }
    let cuts = detect_cuts(path)?;
    Ok(DetectedShots {
        duration_s: round3(duration),
        shots: build_shots(duration, cuts),
    })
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

fn analyze_motion_path(
    path: &Path,
    shots: &[(f64, f64)],
) -> Result<Vec<ShotMotionEvidence>, String> {
    if shots.is_empty() {
        return Ok(Vec::new());
    }
    let duration = shots.iter().map(|(_, end)| *end).fold(0.0_f64, f64::max);
    if duration <= 0.0 {
        return Err("运动取证缺少有效视频时长".into());
    }
    let sample_fps = (MAX_MOTION_FRAMES / duration)
        .min(TARGET_MOTION_FPS)
        .max(MIN_MOTION_FPS);
    let filter =
        format!("fps={sample_fps:.3},scale={MOTION_WIDTH}:{MOTION_HEIGHT}:flags=area,format=gray");
    let output = hidden_command("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args([
            "-vf", &filter, "-an", "-f", "rawvideo", "-pix_fmt", "gray", "pipe:1",
        ])
        .output()
        .map_err(|e| format!("ffmpeg 运动取证启动失败: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "ffmpeg 运动取证失败: {}",
            String::from_utf8_lossy(&output.stderr)
                .chars()
                .take(300)
                .collect::<String>()
        ));
    }
    if output.stdout.is_empty() {
        return Err("ffmpeg 运动取证没有输出灰度帧".into());
    }
    let remainder = output.stdout.len() % MOTION_FRAME_BYTES;
    if remainder != 0 {
        return Err(format!(
            "ffmpeg 运动取证输出不是完整灰度帧（多余 {remainder} 字节）"
        ));
    }
    let raw_frames = output
        .stdout
        .chunks_exact(MOTION_FRAME_BYTES)
        .collect::<Vec<_>>();
    if raw_frames.len() > (MAX_MOTION_FRAMES as usize).saturating_add(60) {
        return Err(format!(
            "运动取证抽样帧过多：{}（上限 {MAX_MOTION_FRAMES}）",
            raw_frames.len()
        ));
    }

    let sample_interval_s = 1.0 / sample_fps;
    let mut evidence = Vec::with_capacity(shots.len());
    for (start_s, end_s) in shots {
        let start_index = first_frame_at_or_after(*start_s, sample_fps, raw_frames.len());
        let end_index = first_frame_at_or_after(*end_s, sample_fps, raw_frames.len());
        let selected = if start_index < end_index {
            &raw_frames[start_index..end_index]
        } else {
            let nearest = (((start_s + end_s) * 0.5 * sample_fps).round() as isize)
                .clamp(0, raw_frames.len().saturating_sub(1) as isize)
                as usize;
            &raw_frames[nearest..nearest + 1]
        };
        evidence.push(compute_motion_evidence(
            *start_s,
            *end_s,
            sample_interval_s,
            selected,
        ));
    }
    Ok(evidence)
}

fn first_frame_at_or_after(time_s: f64, fps: f64, frame_count: usize) -> usize {
    ((time_s * fps - 1e-9).ceil().max(0.0) as usize).min(frame_count)
}

fn compute_motion_evidence(
    start_s: f64,
    end_s: f64,
    sample_interval_s: f64,
    frames: &[&[u8]],
) -> ShotMotionEvidence {
    let mean_luma = if frames.is_empty() {
        0.0
    } else {
        let sum = frames
            .iter()
            .flat_map(|frame| frame.iter())
            .map(|pixel| f64::from(*pixel))
            .sum::<f64>();
        sum / (frames.len() * MOTION_FRAME_BYTES) as f64
    };
    if frames.len() < 2 {
        return ShotMotionEvidence {
            start_s: round3(start_s),
            end_s: round3(end_s),
            sampled_frames: frames.len() as u32,
            sample_interval_s: round3(sample_interval_s),
            mean_luma: round3(mean_luma),
            mean_frame_diff: 0.0,
            changed_pixel_ratio: 0.0,
            freeze_ratio: 0.0,
            global_shift_x_pct_per_s: 0.0,
            global_shift_y_pct_per_s: 0.0,
            motion_hint: ShotMotionHint::InsufficientSamples,
        };
    }

    let pairs = frames.len() - 1;
    let mut diff_sum = 0.0;
    let mut changed_sum = 0.0;
    let mut frozen_pairs = 0usize;
    for pair in frames.windows(2) {
        let (mean_diff, changed_ratio) = frame_difference(pair[0], pair[1]);
        diff_sum += mean_diff;
        changed_sum += changed_ratio;
        if mean_diff <= FREEZE_MEAN_DIFF && changed_ratio <= FREEZE_CHANGED_RATIO {
            frozen_pairs += 1;
        }
    }
    let mean_frame_diff = diff_sum / pairs as f64;
    let changed_pixel_ratio = changed_sum / pairs as f64;
    let freeze_ratio = frozen_pairs as f64 / pairs as f64;
    let global_shift = estimate_global_shift(frames, sample_interval_s);
    let motion_hint = if freeze_ratio >= 0.85 {
        ShotMotionHint::Frozen
    } else if global_shift.is_some() {
        ShotMotionHint::GlobalShift
    } else {
        ShotMotionHint::Moving
    };
    let (global_shift_x_pct_per_s, global_shift_y_pct_per_s) = global_shift.unwrap_or((0.0, 0.0));

    ShotMotionEvidence {
        start_s: round3(start_s),
        end_s: round3(end_s),
        sampled_frames: frames.len() as u32,
        sample_interval_s: round3(sample_interval_s),
        mean_luma: round3(mean_luma),
        mean_frame_diff: round3(mean_frame_diff),
        changed_pixel_ratio: round4(changed_pixel_ratio),
        freeze_ratio: round4(freeze_ratio),
        global_shift_x_pct_per_s: round3(global_shift_x_pct_per_s),
        global_shift_y_pct_per_s: round3(global_shift_y_pct_per_s),
        motion_hint,
    }
}

fn frame_difference(previous: &[u8], current: &[u8]) -> (f64, f64) {
    let mut diff_sum = 0.0;
    let mut changed = 0usize;
    for (left, right) in previous.iter().zip(current) {
        let delta = u8::abs_diff(*left, *right);
        diff_sum += f64::from(delta);
        if delta >= CHANGED_PIXEL_DELTA {
            changed += 1;
        }
    }
    (
        diff_sum / MOTION_FRAME_BYTES as f64,
        changed as f64 / MOTION_FRAME_BYTES as f64,
    )
}

fn estimate_global_shift(frames: &[&[u8]], sample_interval_s: f64) -> Option<(f64, f64)> {
    if frames.len() < 2 {
        return None;
    }
    let preferred_stride = (TARGET_GLOBAL_SHIFT_SAMPLE_S / sample_interval_s)
        .round()
        .max(1.0) as usize;
    // 极短镜头也要能用相邻帧判断平移，长视频则把总比较次数限制在固定上限。
    let stride = preferred_stride.min(frames.len() - 1);
    let starts =
        global_shift_pair_starts(frames.len() - 1 - stride, stride, MAX_GLOBAL_SHIFT_PAIRS);
    let mut shifts = Vec::new();
    for start in &starts {
        if let Some((dx, dy)) = estimate_translation(frames[*start], frames[start + stride]) {
            shifts.push((dx as f64, dy as f64));
        }
    }
    let tested = starts.len();
    if tested == 0 || shifts.len() * 5 < tested * 3 {
        return None;
    }

    let elapsed_s = stride as f64 * sample_interval_s;
    let avg_dx = shifts.iter().map(|(dx, _)| dx).sum::<f64>() / shifts.len() as f64;
    let avg_dy = shifts.iter().map(|(_, dy)| dy).sum::<f64>() / shifts.len() as f64;
    let x_pct_per_s = avg_dx / MOTION_WIDTH as f64 * 100.0 / elapsed_s;
    let y_pct_per_s = avg_dy / MOTION_HEIGHT as f64 * 100.0 / elapsed_s;
    if x_pct_per_s.abs().max(y_pct_per_s.abs()) < 0.2 {
        return None;
    }

    let use_x = x_pct_per_s.abs() >= y_pct_per_s.abs();
    let dominant_sign = if use_x {
        x_pct_per_s.signum()
    } else {
        y_pct_per_s.signum()
    };
    let agreeing = shifts
        .iter()
        .filter(|(dx, dy)| {
            let value = if use_x { *dx } else { *dy };
            value.signum() == dominant_sign
        })
        .count();
    (agreeing * 5 >= shifts.len() * 3).then_some((x_pct_per_s, y_pct_per_s))
}

fn global_shift_pair_starts(last_start: usize, stride: usize, max_pairs: usize) -> Vec<usize> {
    let stepwise_count = last_start / stride.max(1) + 1;
    if stepwise_count <= max_pairs {
        return (0..=last_start).step_by(stride.max(1)).collect();
    }
    if max_pairs <= 1 {
        return vec![0];
    }
    (0..max_pairs)
        .map(|index| index * last_start / (max_pairs - 1))
        .collect()
}

fn estimate_translation(previous: &[u8], current: &[u8]) -> Option<(isize, isize)> {
    let base = frame_difference(previous, current).0;
    if base < 1.0 {
        return None;
    }
    let mut best: Option<(f64, isize, isize)> = None;
    for dy in -3_isize..=3 {
        for dx in -6_isize..=6 {
            if dx == 0 && dy == 0 {
                continue;
            }
            let width = MOTION_WIDTH as isize - dx.abs();
            let height = MOTION_HEIGHT as isize - dy.abs();
            if width <= 0 || height <= 0 {
                continue;
            }
            let mut diff_sum = 0.0;
            for y in 0..MOTION_HEIGHT {
                let previous_y = y as isize - dy;
                if previous_y < 0 || previous_y >= MOTION_HEIGHT as isize {
                    continue;
                }
                for x in 0..MOTION_WIDTH {
                    let previous_x = x as isize - dx;
                    if previous_x < 0 || previous_x >= MOTION_WIDTH as isize {
                        continue;
                    }
                    let current_value = current[y * MOTION_WIDTH + x];
                    let previous_value =
                        previous[previous_y as usize * MOTION_WIDTH + previous_x as usize];
                    diff_sum += f64::from(u8::abs_diff(current_value, previous_value));
                }
            }
            let mean = diff_sum / (width * height) as f64;
            if best.is_none_or(|(best_mean, _, _)| mean < best_mean) {
                best = Some((mean, dx, dy));
            }
        }
    }
    let (best_mean, dx, dy) = best?;
    (best_mean <= base * 0.65 && best_mean <= 8.0).then_some((dx, dy))
}

fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

fn round4(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn constant_frame(value: u8) -> Vec<u8> {
        vec![value; MOTION_FRAME_BYTES]
    }

    fn gradient_frame(shift_x: isize) -> Vec<u8> {
        let mut frame = Vec::with_capacity(MOTION_FRAME_BYTES);
        for y in 0..MOTION_HEIGHT {
            for x in 0..MOTION_WIDTH {
                let source_x = (x as isize - shift_x).clamp(0, MOTION_WIDTH as isize - 1);
                let value = source_x * 17 + y as isize * 31 + source_x * y as isize * 7;
                frame.push(value.rem_euclid(251) as u8);
            }
        }
        frame
    }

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
    fn motion_evidence_detects_frozen_global_shift_and_local_motion() {
        let frozen_frame = constant_frame(84);
        let frozen = compute_motion_evidence(
            0.0,
            2.0,
            0.5,
            &[&frozen_frame, &frozen_frame, &frozen_frame],
        );
        assert_eq!(frozen.motion_hint, ShotMotionHint::Frozen);
        assert_eq!(frozen.freeze_ratio, 1.0);
        assert_eq!(frozen.mean_frame_diff, 0.0);

        let first = gradient_frame(0);
        let shifted = gradient_frame(2);
        let shifted_evidence = compute_motion_evidence(0.0, 0.5, 0.25, &[&first, &shifted]);
        assert_eq!(shifted_evidence.motion_hint, ShotMotionHint::GlobalShift);
        assert!(shifted_evidence.global_shift_x_pct_per_s > 2.0);
        assert_eq!(shifted_evidence.global_shift_y_pct_per_s, 0.0);

        let inverted = first.iter().map(|value| 255 - value).collect::<Vec<_>>();
        let moving = compute_motion_evidence(0.0, 1.0, 1.0, &[&first, &inverted]);
        assert_eq!(moving.motion_hint, ShotMotionHint::Moving);
        assert!(moving.mean_frame_diff > 20.0);

        let insufficient = compute_motion_evidence(0.0, 0.5, 0.5, &[&first]);
        assert_eq!(
            insufficient.motion_hint,
            ShotMotionHint::InsufficientSamples
        );
        assert_eq!(insufficient.sampled_frames, 1);
    }

    #[test]
    fn global_shift_pair_sampling_is_bounded_and_covers_the_shot() {
        assert_eq!(global_shift_pair_starts(10, 2, 20), vec![0, 2, 4, 6, 8, 10]);
        let bounded = global_shift_pair_starts(10_000, 2, MAX_GLOBAL_SHIFT_PAIRS);
        assert_eq!(bounded.len(), MAX_GLOBAL_SHIFT_PAIRS);
        assert_eq!(bounded.first(), Some(&0));
        assert_eq!(bounded.last(), Some(&10_000));
        assert!(bounded.windows(2).all(|pair| pair[0] < pair[1]));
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
        let detailed = FfmpegShotDetector::new()
            .detect_with_motion(&bytes, "mp4")
            .unwrap();
        assert_eq!(detailed.motion_evidence.len(), detailed.shots.shots.len());
        assert!(detailed.motion_evidence[0].sampled_frames >= 2);
        assert!(detailed.motion_error.is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn static_video_produces_frozen_motion_evidence() {
        if hidden_command("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("sdw-static-shot-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("static.mp4");
        let status = hidden_command("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=gray:duration=2:size=128x72:rate=10",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        let bytes = std::fs::read(&path).unwrap();
        let result = FfmpegShotDetector::new()
            .detect_with_motion(&bytes, "mp4")
            .unwrap();
        assert_eq!(result.shots.shots.len(), 1);
        assert_eq!(result.motion_evidence.len(), 1);
        assert_eq!(
            result.motion_evidence[0].motion_hint,
            ShotMotionHint::Frozen
        );
        assert!(result.motion_evidence[0].freeze_ratio >= 0.8);
        assert_eq!(result.motion_evidence[0].sampled_frames, 8);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
