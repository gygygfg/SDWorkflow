//! ffmpeg 时间轴合成器：图片/视频 clip + 转场 + 音频 + 字幕 → H.264/AAC MP4。
//!
//! 时间轴上的片段是顺序拼接的；带转场时用 `xfade` 重叠前后片段，输出总时长
//! 会相应缩短，音频/字幕时间戳按同一张映射表平移，保证仍然对齐。

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

use sdw_app::ports::{
    ComposeClip, ComposeSpec, ComposeTransition, FrameSequenceSpec, VideoComposer,
};
use sdw_domain::asset::AssetKind;

pub struct FfmpegComposer {
    root: PathBuf,
}

impl FfmpegComposer {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl VideoComposer for FfmpegComposer {
    fn compose(&self, spec: &ComposeSpec) -> Result<(String, u64, String), String> {
        if spec.clips.is_empty() {
            return Err("没有可合成片段".into());
        }
        let rel_path = format!("exports/{}/{}.mp4", spec.project_id, spec.id);
        let target = self.root.join(&rel_path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let (args, temp_files) = build_args(&self.root, spec, &target)?;
        let result = run_ffmpeg(&args);
        for file in temp_files {
            let _ = std::fs::remove_file(file);
        }
        result?;
        let mut bytes = Vec::new();
        std::fs::File::open(&target)
            .and_then(|mut f| f.read_to_end(&mut bytes))
            .map_err(|e| format!("{}: {e}", target.display()))?;
        Ok((rel_path, bytes.len() as u64, hex_sha256(&bytes)))
    }

    fn read(&self, rel_path: &str) -> Result<Vec<u8>, String> {
        if !is_safe_rel_path(rel_path) {
            return Err("导出路径不合法".into());
        }
        std::fs::read(self.root.join(rel_path)).map_err(|e| format!("{rel_path}: {e}"))
    }

    fn is_available(&self) -> bool {
        Command::new("ffmpeg").arg("-version").output().is_ok()
    }

    fn subtitle_font_available(&self) -> bool {
        subtitle_font().is_some()
    }

    fn compose_frames(&self, spec: &FrameSequenceSpec) -> Result<Vec<u8>, String> {
        if spec.frames.is_empty() {
            return Err("没有可合成的帧".into());
        }
        let extension = frame_extension(spec)?;
        let stamp = uuid::Uuid::now_v7();
        let dir = self.root.join("exports/.tmp").join(format!("seq-{stamp}"));
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let result = compose_frames_in(&self.root, spec, &extension, &dir);
        let _ = std::fs::remove_dir_all(&dir);
        result
    }
}

/// 序列帧统一用第一张的扩展名；混用格式直接拒绝，避免 ffmpeg 读错文件。
fn frame_extension(spec: &FrameSequenceSpec) -> Result<String, String> {
    let mut extension: Option<String> = None;
    for rel in &spec.frames {
        let ext = std::path::Path::new(rel)
            .extension()
            .and_then(|value| value.to_str())
            .map(|value| value.to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp") {
            return Err(format!("序列帧只支持图片素材: {rel}"));
        }
        match &extension {
            Some(expected) if expected != &ext => {
                return Err("序列帧的图片格式必须一致".into());
            }
            Some(_) => {}
            None => extension = Some(ext),
        }
    }
    extension.ok_or_else(|| "没有可合成的帧".to_string())
}

fn compose_frames_in(
    root: &Path,
    spec: &FrameSequenceSpec,
    extension: &str,
    dir: &Path,
) -> Result<Vec<u8>, String> {
    for (index, rel) in spec.frames.iter().enumerate() {
        let source = root.join(rel);
        if !source.is_file() {
            return Err(format!("素材文件不存在: {}", source.display()));
        }
        let target = dir.join(format!("{index:04}.{extension}"));
        std::fs::copy(&source, &target).map_err(|e| format!("{}: {e}", target.display()))?;
    }
    let output = dir.join("out.mp4");
    let filter = format!(
        "scale={w}:{h}:force_original_aspect_ratio=decrease,\
         pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,setsar=1,format=yuv420p",
        w = spec.width,
        h = spec.height,
    );
    let args = vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-y".to_string(),
        "-framerate".to_string(),
        spec.fps.to_string(),
        "-i".to_string(),
        dir.join(format!("%04d.{extension}"))
            .to_string_lossy()
            .to_string(),
        "-vf".to_string(),
        filter,
        "-c:v".to_string(),
        "libx264".to_string(),
        "-preset".to_string(),
        "veryfast".to_string(),
        "-pix_fmt".to_string(),
        "yuv420p".to_string(),
        "-movflags".to_string(),
        "+faststart".to_string(),
        output.to_string_lossy().to_string(),
    ];
    run_ffmpeg(&args)?;
    std::fs::read(&output).map_err(|e| format!("{}: {e}", output.display()))
}

fn run_ffmpeg(args: &[String]) -> Result<(), String> {
    let output = Command::new("ffmpeg")
        .args(args)
        .output()
        .map_err(|e| format!("ffmpeg 启动失败: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(format!(
        "ffmpeg 失败: {}",
        stderr.chars().take(500).collect::<String>()
    ))
}

/// 原时间轴时间 → 输出时间（转场重叠后整体提前）。
#[derive(Debug, Clone, PartialEq, Eq)]
struct TimelineMap {
    starts: Vec<u64>,
    shifts: Vec<u64>,
    total_ms: u64,
}

impl TimelineMap {
    fn new(clips: &[ComposeClip]) -> Self {
        let mut starts = Vec::with_capacity(clips.len());
        let mut shifts = Vec::with_capacity(clips.len());
        let mut start = 0u64;
        let mut shift = 0u64;
        for (index, clip) in clips.iter().enumerate() {
            if index > 0 {
                if let Some((_, duration)) = clip.transition {
                    shift = shift.saturating_add(duration);
                }
            }
            starts.push(start);
            shifts.push(shift);
            start = start.saturating_add(clip.duration_ms);
        }
        let overlaps: u64 = clips
            .iter()
            .skip(1)
            .filter_map(|clip| clip.transition.map(|(_, duration)| duration))
            .sum();
        let total_ms = start.saturating_sub(overlaps);
        Self {
            starts,
            shifts,
            total_ms,
        }
    }

    fn map_ms(&self, t: u64) -> u64 {
        if self.starts.is_empty() {
            return 0;
        }
        let index = match self.starts.binary_search(&t) {
            Ok(index) => index,
            Err(0) => 0,
            Err(index) => index - 1,
        };
        t.saturating_sub(self.shifts[index])
    }
}

fn build_args(
    root: &Path,
    spec: &ComposeSpec,
    target: &Path,
) -> Result<(Vec<String>, Vec<PathBuf>), String> {
    let map = TimelineMap::new(&spec.clips);
    let mut args = vec!["-y".to_string()];

    // 输入顺序：主轨片段 → 叠加片段 → 音频片段。滤镜里用索引引用。
    for clip in &spec.clips {
        let source = root.join(&clip.rel_path);
        if !source.exists() {
            return Err(format!("素材文件不存在: {}", source.display()));
        }
        let seconds = ms_to_secs(clip.duration_ms);
        if clip.kind == AssetKind::Image {
            args.extend([
                "-loop".to_string(),
                "1".to_string(),
                "-framerate".to_string(),
                spec.fps.to_string(),
            ]);
        }
        args.extend(["-t".to_string(), seconds, "-i".to_string()]);
        args.push(source.to_string_lossy().to_string());
    }
    let overlay_base = spec.clips.len();
    for overlay in &spec.overlays {
        let source = root.join(&overlay.rel_path);
        if !source.exists() {
            return Err(format!("叠加素材文件不存在: {}", source.display()));
        }
        if overlay.kind == AssetKind::Image {
            args.extend([
                "-loop".to_string(),
                "1".to_string(),
                "-framerate".to_string(),
                spec.fps.to_string(),
            ]);
        }
        args.extend([
            "-t".to_string(),
            ms_to_secs(overlay.duration_ms),
            "-i".to_string(),
        ]);
        args.push(source.to_string_lossy().to_string());
    }
    for audio in &spec.audio {
        let source = root.join(&audio.rel_path);
        if !source.exists() {
            return Err(format!("音频文件不存在: {}", source.display()));
        }
        args.extend([
            "-t".to_string(),
            ms_to_secs(audio.duration_ms),
            "-i".to_string(),
            source.to_string_lossy().to_string(),
        ]);
    }

    let mut filters = Vec::new();
    for (index, clip) in spec.clips.iter().enumerate() {
        filters.push(format!(
            "[{index}:v]scale={w}:{h}:force_original_aspect_ratio=decrease,\
             pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,setsar=1,settb=AVTB,format=yuv420p,\
             trim=duration={sec},setpts=PTS-STARTPTS,fps={fps}[v{index}]",
            w = spec.width,
            h = spec.height,
            fps = spec.fps,
            sec = ms_to_secs(clip.duration_ms),
        ));
    }

    let video_label = build_video_chain(&spec.clips, &mut filters)?;
    let video_label = build_overlay_chain(spec, &map, overlay_base, &mut filters, video_label)?;

    let mut audio_label = None;
    if !spec.audio.is_empty() {
        let base = spec.clips.len() + spec.overlays.len();
        for (index, audio) in spec.audio.iter().enumerate() {
            let input = base + index;
            let start = map.map_ms(audio.start_ms);
            filters.push(format!(
                "[{input}:a]atrim=duration={},asetpts=PTS-STARTPTS,\
                 adelay={}|{},volume=1[a{index}]",
                ms_to_secs(audio.duration_ms),
                start,
                start,
            ));
        }
        let inputs: String = (0..spec.audio.len())
            .map(|index| format!("[a{index}]"))
            .collect();
        filters.push(format!(
            "{inputs}amix=inputs={}:normalize=0:dropout_transition=0[aout]",
            spec.audio.len()
        ));
        filters.push(format!(
            "[aout]atrim=duration={},asetpts=PTS-STARTPTS[aout2]",
            ms_to_secs(map.total_ms.max(1))
        ));
        audio_label = Some("aout2".to_string());
    }

    let mut temp_files = Vec::new();
    let mut final_label = video_label;
    if !spec.subtitles.is_empty() {
        let font = subtitle_font().ok_or_else(|| {
            "导出字幕需要字体：设置 SDW_SUBTITLE_FONT 指向一个 .ttf/.ttc 文件".to_string()
        })?;
        let tmp_dir = root.join("exports/.tmp");
        std::fs::create_dir_all(&tmp_dir).map_err(|e| format!("{}: {e}", tmp_dir.display()))?;
        let font_size = (spec.height / 22).max(16);
        let margin = (spec.height / 14).max(16);
        let mut current = final_label;
        let mut count = 0;
        for (index, subtitle) in spec.subtitles.iter().enumerate() {
            let start = map.map_ms(subtitle.start_ms);
            let end = map.map_ms(subtitle.end_ms).max(start + 1);
            let text = subtitle.text.trim();
            if text.is_empty() {
                continue;
            }
            let text_file = tmp_dir.join(format!("{}-{index}.txt", spec.id));
            std::fs::write(&text_file, text)
                .map_err(|e| format!("{}: {e}", text_file.display()))?;
            temp_files.push(text_file.clone());
            let next = format!("sub{count}");
            filters.push(format!(
                "[{current}]drawtext=fontfile={font}:textfile={text}:expansion=none:\
                 enable='between(t,{start},{end})':x=(w-text_w)/2:y=h-text_h-{margin}:\
                 fontsize={font_size}:fontcolor=white:borderw=2:bordercolor=black:line_spacing=8[{next}]",
                font = filter_path(&font),
                text = filter_path(&text_file),
                start = ms_to_secs(start),
                end = ms_to_secs(end),
            ));
            current = next;
            count += 1;
        }
        final_label = current;
    }

    args.extend([
        "-filter_complex".into(),
        filters.join(";"),
        "-map".into(),
        format!("[{final_label}]"),
    ]);
    if let Some(label) = audio_label {
        args.extend(["-map".into(), format!("[{label}]")]);
        args.extend(["-c:a".into(), "aac".into(), "-b:a".into(), "192k".into()]);
    } else {
        args.push("-an".into());
    }
    args.extend([
        "-t".into(),
        ms_to_secs(map.total_ms.max(1)),
        "-c:v".into(),
        "libx264".into(),
        "-preset".into(),
        "veryfast".into(),
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-movflags".into(),
        "+faststart".into(),
        target.to_string_lossy().to_string(),
    ]);
    Ok((args, temp_files))
}

/// 无转场边界用 concat，连续转场用 xfade；返回最终视频标签。
fn build_video_chain(clips: &[ComposeClip], filters: &mut Vec<String>) -> Result<String, String> {
    let mut groups: Vec<(usize, usize)> = Vec::new();
    let mut start = 0usize;
    for index in 1..clips.len() {
        if clips[index].transition.is_none() {
            groups.push((start, index - 1));
            start = index;
        }
    }
    groups.push((start, clips.len() - 1));

    let mut group_label =
        |group_index: usize, (from, to): (usize, usize)| -> Result<String, String> {
            if from == to {
                return Ok(format!("v{from}"));
            }
            let mut label = format!("v{from}");
            let mut elapsed = clips[from].duration_ms;
            for index in from + 1..=to {
                let (kind, duration) = clips[index]
                    .transition
                    .ok_or_else(|| "转场分组内部缺少转场".to_string())?;
                let previous = clips[index - 1].duration_ms;
                let duration = duration.min(previous).min(clips[index].duration_ms);
                if duration == 0 {
                    return Err("转场时长必须大于 0".into());
                }
                let offset = elapsed.saturating_sub(duration);
                let next = format!("x{group_index}_{index}");
                let transition = match kind {
                    ComposeTransition::Fade => "fade",
                    ComposeTransition::Dissolve => "dissolve",
                };
                filters.push(format!(
                "[{label}][v{index}]xfade=transition={transition}:duration={}:offset={}[{next}]",
                ms_to_secs(duration),
                ms_to_secs(offset)
            ));
                elapsed = offset.saturating_add(clips[index].duration_ms);
                label = next;
            }
            Ok(label)
        };

    let mut labels = Vec::with_capacity(groups.len());
    for (index, group) in groups.iter().enumerate() {
        labels.push(group_label(index, *group)?);
    }
    if labels.len() == 1 {
        return Ok(labels.remove(0));
    }
    let inputs: String = labels.iter().map(|label| format!("[{label}]")).collect();
    filters.push(format!("{inputs}concat=n={}:v=1:a=0[vcat]", labels.len()));
    Ok("vcat".to_string())
}

/// 叠加轨：缩放 + 透明度 + 时间窗口，从下往上依次 overlay。
fn build_overlay_chain(
    spec: &ComposeSpec,
    map: &TimelineMap,
    input_base: usize,
    filters: &mut Vec<String>,
    mut current: String,
) -> Result<String, String> {
    let total = map.total_ms.max(1);
    for (index, overlay) in spec.overlays.iter().enumerate() {
        let start = map.map_ms(overlay.start_ms);
        let end = map
            .map_ms(overlay.start_ms.saturating_add(overlay.duration_ms))
            .max(start + 1);
        if start >= total {
            continue;
        }
        let opacity = sanitize(overlay.opacity, 0.0, 1.0);
        let x = sanitize(overlay.x, -1.0, 1.0);
        let y = sanitize(overlay.y, -1.0, 1.0);
        let scale = sanitize(overlay.scale, 0.05, 1.0);
        let width = ((spec.width as f64 * scale).round() as u32).max(2);
        let height = ((spec.height as f64 * scale).round() as u32).max(2);
        let seconds = ms_to_secs(overlay.duration_ms);
        let start_s = ms_to_secs(start);
        let end_s = ms_to_secs(end.min(total));
        filters.push(format!(
            "[{input}:v]scale={width}:{height}:force_original_aspect_ratio=decrease,setsar=1,\
             trim=duration={seconds},setpts=PTS-STARTPTS+{start_s}/TB,fps={fps},\
             format=rgba,colorchannelmixer=aa={opacity}[ov{index}]",
            input = input_base + index,
            fps = spec.fps,
        ));
        let next = format!("vov{index}");
        filters.push(format!(
            "[{current}][ov{index}]overlay=x='(W-w)/2+{x}*(W/2)':y='(H-h)/2+{y}*(H/2)':\
             eof_action=pass:enable='between(t,{start_s},{end_s})'[{next}]"
        ));
        current = next;
    }
    Ok(current)
}

fn sanitize(value: f64, min: f64, max: f64) -> f64 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        0.0
    }
}

fn subtitle_font() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("SDW_SUBTITLE_FONT") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    const CANDIDATES: &[&str] = &[
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/arphic/uming.ttc",
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\msyh.ttf",
        "C:\\Windows\\Fonts\\simhei.ttf",
        "C:\\Windows\\Fonts\\arial.ttf",
    ];
    CANDIDATES
        .iter()
        .map(PathBuf::from)
        .find(|path| path.is_file())
}

fn filter_path(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    format!("'{}'", text.replace(':', "\\:").replace('\'', "\\'"))
}

fn ms_to_secs(ms: u64) -> String {
    format!("{:.3}", ms as f64 / 1000.0)
}

fn is_safe_rel_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && path.starts_with("exports/")
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use sdw_app::ports::ComposeAudioClip;
    use sdw_domain::ids::ProjectId;

    fn png(width: u32, height: u32) -> Vec<u8> {
        png_color(width, height, [10, 20, 30, 255])
    }

    fn png_color(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(width, height, image::Rgba(color));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    fn clip(rel_path: &str, duration_ms: u64) -> ComposeClip {
        ComposeClip {
            rel_path: rel_path.into(),
            kind: AssetKind::Image,
            duration_ms,
            transition: None,
        }
    }

    fn spec(root: &Path) -> ComposeSpec {
        let id = uuid::Uuid::new_v4().to_string();
        std::fs::write(root.join("a.png"), png(8, 8)).unwrap();
        ComposeSpec {
            id,
            project_id: ProjectId::new(),
            width: 64,
            height: 36,
            fps: 10,
            clips: vec![clip("a.png", 300)],
            overlays: Vec::new(),
            audio: Vec::new(),
            subtitles: Vec::new(),
        }
    }

    #[test]
    fn build_args_has_scale_concat_and_output() {
        let root = std::env::temp_dir();
        let spec = spec(&root);
        let (args, temp) = build_args(&root, &spec, &root.join("out.mp4")).unwrap();
        let joined = args.join(" ");
        assert!(temp.is_empty());
        assert!(joined.contains("-loop 1"));
        assert!(joined.contains("scale=64:36"));
        assert!(joined.contains("trim=duration=0.300"));
        assert!(joined.contains("-map [v0]"));
        assert!(joined.contains("libx264"));
        assert!(joined.ends_with("out.mp4"));
    }

    #[test]
    fn transitions_use_xfade_and_shift_time() {
        let root = std::env::temp_dir();
        let mut spec = spec(&root);
        spec.clips = vec![clip("a.png", 1000), {
            let mut clip = clip("a.png", 1000);
            clip.transition = Some((ComposeTransition::Fade, 400));
            clip
        }];
        let (args, _) = build_args(&root, &spec, &root.join("out.mp4")).unwrap();
        let joined = args.join(" ");
        assert!(joined.contains("xfade=transition=fade:duration=0.400:offset=0.600"));
        // 总时长 = 2000 - 400。
        assert!(joined.contains("-t 1.600"));

        let map = TimelineMap::new(&spec.clips);
        assert_eq!(map.total_ms, 1600);
        assert_eq!(map.map_ms(0), 0);
        assert_eq!(map.map_ms(1200), 800);
        assert_eq!(map.map_ms(1900), 1500);
    }

    #[test]
    fn mixed_cut_and_transition_groups_are_concatenated() {
        let root = std::env::temp_dir();
        let mut spec = spec(&root);
        spec.clips = vec![
            clip("a.png", 1000),
            {
                let mut clip = clip("a.png", 1000);
                clip.transition = Some((ComposeTransition::Dissolve, 200));
                clip
            },
            clip("a.png", 1000),
        ];
        let (args, _) = build_args(&root, &spec, &root.join("out.mp4")).unwrap();
        let joined = args.join(" ");
        assert!(joined.contains("xfade=transition=dissolve"));
        assert!(joined.contains("concat=n=2:v=1:a=0[vcat]"));
        assert!(joined.contains("-t 2.800"));
    }

    #[test]
    fn audio_and_subtitles_are_burned_with_shifted_timing() {
        let root = std::env::temp_dir().join(format!("sdw-sub-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.png"), png(8, 8)).unwrap();
        if std::env::var("SDW_SUBTITLE_FONT").is_err() && subtitle_font().is_none() {
            return;
        }
        let mut spec = spec(&root);
        spec.clips = vec![clip("a.png", 1000), {
            let mut clip = clip("a.png", 1000);
            clip.transition = Some((ComposeTransition::Fade, 400));
            clip
        }];
        spec.subtitles = vec![sdw_app::ports::ComposeSubtitle {
            start_ms: 1200,
            end_ms: 1800,
            text: "Hello".into(),
        }];
        let (args, temp) = build_args(&root, &spec, &root.join("out.mp4")).unwrap();
        let joined = args.join(" ");
        assert!(joined.contains("drawtext=fontfile="));
        assert!(joined.contains("between(t,0.800,1.400)"));
        assert_eq!(temp.len(), 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn map_clamps_past_the_end() {
        let map = TimelineMap::new(&[clip("a", 1000), clip("b", 1000)]);
        assert_eq!(map.total_ms, 2000);
        assert_eq!(map.map_ms(5000), 5000);
    }

    #[test]
    fn overlay_args_add_scale_alpha_and_time_window() {
        let root = std::env::temp_dir();
        let mut spec = spec(&root);
        spec.overlays = vec![sdw_app::ports::ComposeOverlay {
            rel_path: "a.png".into(),
            kind: AssetKind::Image,
            start_ms: 100,
            duration_ms: 300,
            x: 0.5,
            y: -0.25,
            scale: 0.4,
            opacity: 0.6,
        }];
        let (args, _) = build_args(&root, &spec, &root.join("out.mp4")).unwrap();
        let joined = args.join(" ");
        // 主轨 0，叠加是第 1 个输入；音频若存在会排在后面。
        assert!(joined.contains("[1:v]scale=26:14:force_original_aspect_ratio=decrease"));
        assert!(joined.contains("colorchannelmixer=aa=0.6[ov0]"));
        assert!(joined.contains("overlay=x='(W-w)/2+0.5*(W/2)'"));
        assert!(joined.contains("enable='between(t,0.100,0.300)'"));
        assert!(joined.contains("[v0][ov0]overlay="));
    }

    #[test]
    fn ffmpeg_composites_overlay_when_available() {
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let root = std::env::temp_dir().join(format!("sdw-overlay-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("base.png"), png_color(64, 36, [0, 200, 0, 255])).unwrap();
        std::fs::write(root.join("ov.png"), png_color(32, 18, [220, 0, 0, 255])).unwrap();
        let mut spec = spec(&root);
        spec.width = 64;
        spec.height = 36;
        spec.fps = 10;
        spec.clips = vec![clip("base.png", 1000)];
        spec.overlays = vec![sdw_app::ports::ComposeOverlay {
            rel_path: "ov.png".into(),
            kind: AssetKind::Image,
            start_ms: 100,
            duration_ms: 500,
            x: 0.0,
            y: 0.0,
            scale: 0.5,
            opacity: 1.0,
        }];
        let composer = FfmpegComposer::new(&root);
        let (rel, size, _) = composer.compose(&spec).unwrap();
        assert!(size > 0);
        let output = composer.root().join(&rel);
        let frame = |seconds: &str, name: &str| {
            let path = root.join(name);
            let result = Command::new("ffmpeg")
                .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
                .arg(&output)
                .args(["-ss", seconds, "-frames:v", "1"])
                .arg(&path)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            image::open(&path).unwrap().to_rgba8()
        };
        let center = |img: &image::RgbaImage| {
            let pixel = img.get_pixel(img.width() / 2, img.height() / 2).0;
            (pixel[0] as i32, pixel[1] as i32)
        };
        // 0s：叠加还没开始，中心是主轨绿色。
        let before = center(&frame("0", "before.png"));
        assert!(before.1 > 150 && before.0 < 120, "before={before:?}");
        // 0.30s：叠加窗口内，中心是红色。
        let during = center(&frame("0.30", "during.png"));
        assert!(during.0 > 150 && during.1 < 120, "during={during:?}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ffmpeg_renders_mp4_when_available() {
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let root = std::env::temp_dir().join(format!("sdw-export-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let spec = spec(&root);
        let composer = FfmpegComposer::new(&root);
        let (rel, size, sha) = composer.compose(&spec).unwrap();
        assert!(size > 0);
        assert_eq!(sha.len(), 64);
        assert!(composer.read(&rel).unwrap().len() as u64 == size);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ffmpeg_renders_transition_and_audio_when_available() {
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let root = std::env::temp_dir().join(format!("sdw-export-av-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.png"), png(8, 8)).unwrap();
        // 生成 1.2s 正弦波音频。
        let status = Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1.2",
                "-c:a",
                "pcm_s16le",
                "audio.wav",
            ])
            .current_dir(&root)
            .status()
            .unwrap();
        assert!(status.success());
        let mut spec = spec(&root);
        spec.clips = vec![clip("a.png", 1000), {
            let mut clip = clip("a.png", 1000);
            clip.transition = Some((ComposeTransition::Fade, 400));
            clip
        }];
        spec.audio = vec![ComposeAudioClip {
            rel_path: "audio.wav".into(),
            start_ms: 0,
            duration_ms: 1200,
        }];
        let composer = FfmpegComposer::new(&root);
        let (rel, size, _) = composer.compose(&spec).unwrap();
        assert!(size > 0);
        // 输出应该同时有视频和音频流。
        let probe = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_type",
                "-of",
                "csv=p=0",
                composer.root().join(&rel).to_str().unwrap(),
            ])
            .output()
            .unwrap();
        let streams = String::from_utf8_lossy(&probe.stdout);
        assert!(streams.contains("video"), "{streams}");
        assert!(streams.contains("audio"), "{streams}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ffmpeg_burns_subtitles_when_available() {
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        if std::env::var("SDW_SUBTITLE_FONT").is_err() && subtitle_font().is_none() {
            return;
        }
        let root = std::env::temp_dir().join(format!("sdw-export-sub-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut spec = spec(&root);
        spec.subtitles = vec![sdw_app::ports::ComposeSubtitle {
            start_ms: 0,
            end_ms: 300,
            text: "Hello".into(),
        }];
        let composer = FfmpegComposer::new(&root);
        let (rel, size, _) = composer.compose(&spec).unwrap();
        assert!(size > 0);
        // 临时 textfile 已清理，不会留在导出目录。
        assert!(!root.join("exports/.tmp").read_dir().unwrap().any(|entry| {
            entry
                .map(|entry| entry.path().extension().is_some_and(|ext| ext == "txt"))
                .unwrap_or(false)
        }));
        std::fs::remove_dir_all(root).unwrap();
        let _ = rel;
    }

    #[test]
    fn ffmpeg_composes_frame_sequence_when_available() {
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let root = std::env::temp_dir().join(format!("sdw-seq-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.png"), png(8, 8)).unwrap();
        std::fs::write(root.join("b.png"), png(8, 8)).unwrap();
        let spec = FrameSequenceSpec {
            project_id: ProjectId::new(),
            width: 64,
            height: 36,
            fps: 12,
            frames: vec!["a.png".into(), "b.png".into()],
        };
        let composer = FfmpegComposer::new(&root);
        let bytes = composer.compose_frames(&spec).unwrap();
        assert!(!bytes.is_empty());
        // 临时序列目录已经清理。
        let tmp = root.join("exports/.tmp");
        assert!(tmp
            .read_dir()
            .map(|mut it| it.next().is_none())
            .unwrap_or(true));

        let output = root.join("seq.mp4");
        std::fs::write(&output, &bytes).unwrap();
        let probe = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-count_frames",
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=nb_read_frames",
                "-of",
                "csv=p=0",
            ])
            .arg(&output)
            .output()
            .unwrap();
        let frames = String::from_utf8_lossy(&probe.stdout).trim().to_string();
        assert_eq!(frames, "2");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn frame_sequence_rejects_mixed_or_unknown_formats() {
        let spec = FrameSequenceSpec {
            project_id: ProjectId::new(),
            width: 64,
            height: 36,
            fps: 12,
            frames: vec!["a.png".into(), "b.png".into()],
        };
        assert!(frame_extension(&spec).is_ok());
        let mut mixed = spec.clone();
        mixed.frames[1] = "b.jpg".into();
        assert!(frame_extension(&mixed).unwrap_err().contains("一致"));
        let mut unknown = spec;
        unknown.frames = vec!["a.gif".into()];
        assert!(frame_extension(&unknown).unwrap_err().contains("图片素材"));
    }

    #[test]
    fn rejects_unsafe_paths() {
        let root = std::env::temp_dir();
        let composer = FfmpegComposer::new(&root);
        assert!(composer.read("../etc/passwd").is_err());
    }
}
