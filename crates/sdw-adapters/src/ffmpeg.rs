//! ffmpeg 时间轴合成器：图片/视频 clip + 转场 + 音频 + 字幕 → H.264/AAC MP4。
//!
//! 时间轴上的片段是顺序拼接的；带转场时用 `xfade` 重叠前后片段，输出总时长
//! 会相应缩短，音频/字幕时间戳按同一张映射表平移，保证仍然对齐。

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use sha2::{Digest, Sha256};

use crate::hidden_command;

use sdw_app::ports::{
    ComposeClip, ComposeEffect, ComposeSpec, ComposeTransition, FrameSequenceSpec, VideoComposer,
};
use sdw_domain::asset::AssetKind;
use sdw_domain::timeline::EffectKind;

pub struct FfmpegComposer {
    root: PathBuf,
    ffmpeg_available: std::sync::OnceLock<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EncoderBackend {
    Nvenc,
    Qsv,
    Amf,
    VideoToolbox,
    Software,
}

impl EncoderBackend {
    const HARDWARE: [Self; 4] = [Self::Nvenc, Self::Qsv, Self::Amf, Self::VideoToolbox];

    fn name(self) -> &'static str {
        match self {
            Self::Nvenc => "h264_nvenc",
            Self::Qsv => "h264_qsv",
            Self::Amf => "h264_amf",
            Self::VideoToolbox => "h264_videotoolbox",
            Self::Software => "libx264",
        }
    }

    fn encode_args(self) -> &'static [&'static str] {
        match self {
            Self::Nvenc => &[
                "-c:v",
                "h264_nvenc",
                "-preset",
                "p4",
                "-tune",
                "hq",
                "-rc",
                "vbr",
                "-cq",
                "23",
                "-b:v",
                "0",
                "-pix_fmt",
                "yuv420p",
            ],
            Self::Qsv => &[
                "-c:v",
                "h264_qsv",
                "-preset",
                "medium",
                "-global_quality",
                "23",
            ],
            Self::Amf => &[
                "-c:v", "h264_amf", "-quality", "balanced", "-rc", "cqp", "-qp_i", "23", "-qp_p",
                "23",
            ],
            Self::VideoToolbox => &["-c:v", "h264_videotoolbox", "-b:v", "8000k"],
            Self::Software => &[
                "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p",
            ],
        }
    }

    fn decode_args(self) -> &'static [&'static str] {
        match self {
            Self::Nvenc => &["-hwaccel", "cuda"],
            Self::Qsv => &["-hwaccel", "qsv"],
            Self::Amf => &["-hwaccel", "d3d11va"],
            Self::VideoToolbox => &["-hwaccel", "videotoolbox"],
            Self::Software => &[],
        }
    }

    fn is_hardware(self) -> bool {
        self != Self::Software
    }
}

static SELECTED_ENCODER: OnceLock<EncoderBackend> = OnceLock::new();

fn selected_encoder() -> EncoderBackend {
    *SELECTED_ENCODER.get_or_init(|| {
        let encoders = ffmpeg_capabilities("-encoders");
        for backend in EncoderBackend::HARDWARE {
            if encoders.contains(backend.name()) && probe_encoder(backend) {
                return backend;
            }
        }
        EncoderBackend::Software
    })
}

fn ffmpeg_capabilities(flag: &str) -> String {
    hidden_command("ffmpeg")
        .args(["-hide_banner", flag])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .unwrap_or_default()
}

fn probe_encoder(backend: EncoderBackend) -> bool {
    hidden_command("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=640x360:r=24",
            "-frames:v",
            "1",
        ])
        .args(backend.encode_args())
        .args(["-f", "null", "-"])
        .output()
        .is_ok_and(|output| output.status.success())
}

impl FfmpegComposer {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            ffmpeg_available: std::sync::OnceLock::new(),
        }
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
        if spec.id.is_empty()
            || spec.id.contains('/')
            || spec.id.contains('\\')
            || spec.id.contains("..")
        {
            return Err("导出文件名不合法".into());
        }
        let rel_path = format!("exports/{}/{}.mp4", spec.project_id, spec.id);
        let target = self.root.join(&rel_path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let backend = selected_encoder();
        let (args, temp_files) =
            build_args_with_encoder(&self.root, spec, &target, backend, backend.is_hardware())?;
        let mut result = run_ffmpeg(&args);
        if result.is_err() && backend.is_hardware() {
            let software = EncoderBackend::Software;
            let (fallback, _) =
                build_args_with_encoder(&self.root, spec, &target, software, false)?;
            let hardware_error = result.err().unwrap_or_default();
            result = run_ffmpeg(&fallback).map_err(|software_error| {
                format!(
                    "{} 硬件编码失败：{hardware_error}；软件回退也失败：{software_error}",
                    backend.name()
                )
            });
        }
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

    fn write_export(&self, rel_path: &str, bytes: &[u8]) -> Result<(), String> {
        if !is_safe_rel_path(rel_path) {
            return Err("导出路径不合法".into());
        }
        let target = self.root.join(rel_path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&target, bytes).map_err(|e| format!("{}: {e}", target.display()))
    }

    fn export_root(&self) -> Option<PathBuf> {
        Some(self.root.clone())
    }

    fn is_available(&self) -> bool {
        // 每次界面刷新都会检查导出条件；缓存探测结果，避免反复起 ffmpeg 子进程。
        *self
            .ffmpeg_available
            .get_or_init(|| hidden_command("ffmpeg").arg("-version").output().is_ok())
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
    let input = dir
        .join(format!("%04d.{extension}"))
        .to_string_lossy()
        .to_string();
    let backend = selected_encoder();
    let args = build_sequence_args(&input, &filter, &output, spec.fps, backend);
    let result = run_ffmpeg(&args);
    if result.is_err() && backend.is_hardware() {
        let software = EncoderBackend::Software;
        let fallback = build_sequence_args(&input, &filter, &output, spec.fps, software);
        let hardware_error = result.err().unwrap_or_default();
        run_ffmpeg(&fallback).map_err(|software_error| {
            format!(
                "{} 硬件编码失败：{hardware_error}；软件回退也失败：{software_error}",
                backend.name()
            )
        })?;
    } else {
        result?;
    }
    std::fs::read(&output).map_err(|e| format!("{}: {e}", output.display()))
}

fn build_sequence_args(
    input: &str,
    filter: &str,
    output: &Path,
    fps: u32,
    backend: EncoderBackend,
) -> Vec<String> {
    let mut args = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-y".into(),
        "-framerate".into(),
        fps.to_string(),
        "-i".into(),
        input.to_string(),
        "-vf".into(),
        filter.to_string(),
    ];
    args.extend(
        backend
            .encode_args()
            .iter()
            .map(|value| (*value).to_string()),
    );
    args.extend([
        "-movflags".into(),
        "+faststart".into(),
        output.to_string_lossy().to_string(),
    ]);
    args
}

fn run_ffmpeg(args: &[String]) -> Result<(), String> {
    let output = hidden_command("ffmpeg")
        .arg("-xerror")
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
        let mut shift = 0u64;
        for (index, clip) in clips.iter().enumerate() {
            if index > 0 {
                let previous = &clips[index - 1];
                let previous_end = previous.start_ms.saturating_add(previous.duration_ms);
                // 只有首尾相接的片段才应用转场；有空隙时不跨空隙叠化。
                if clip.start_ms <= previous_end {
                    if let Some((_, duration)) = clip.transition {
                        let duration = duration.min(previous.duration_ms).min(clip.duration_ms);
                        shift = shift.saturating_add(duration);
                    }
                }
            }
            starts.push(clip.start_ms);
            shifts.push(shift);
        }
        let total_overlaps = shifts.last().copied().unwrap_or(0);
        let last_end = clips
            .iter()
            .map(|clip| clip.start_ms.saturating_add(clip.duration_ms))
            .max()
            .unwrap_or(0);
        let total_ms = last_end.saturating_sub(total_overlaps);
        Self {
            starts,
            shifts,
            total_ms,
        }
    }

    fn extend_to(&mut self, original_end_ms: u64) {
        let total_overlaps = self.shifts.last().copied().unwrap_or(0);
        self.total_ms = self
            .total_ms
            .max(original_end_ms.saturating_sub(total_overlaps));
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
        if t < self.starts[0] {
            return t;
        }
        t.saturating_sub(self.shifts[index])
    }
}

#[cfg(test)]
fn build_args(
    root: &Path,
    spec: &ComposeSpec,
    target: &Path,
) -> Result<(Vec<String>, Vec<PathBuf>), String> {
    build_args_with_encoder(root, spec, target, EncoderBackend::Software, false)
}

fn build_args_with_encoder(
    root: &Path,
    spec: &ComposeSpec,
    target: &Path,
    backend: EncoderBackend,
    hardware_decode: bool,
) -> Result<(Vec<String>, Vec<PathBuf>), String> {
    let mut ordered = spec.clone();
    ordered.clips.sort_by_key(|clip| clip.start_ms);
    let spec = &ordered;
    let mut map = TimelineMap::new(&spec.clips);
    let mut extra_end = 0u64;
    for overlay in &spec.overlays {
        extra_end = extra_end.max(overlay.start_ms.saturating_add(overlay.duration_ms));
    }
    for audio in &spec.audio {
        extra_end = extra_end.max(audio.start_ms.saturating_add(audio.duration_ms));
    }
    for subtitle in &spec.subtitles {
        extra_end = extra_end.max(subtitle.end_ms);
    }
    map.extend_to(extra_end);
    let mut args = vec!["-y".to_string()];

    // 输入顺序：主轨片段 → 叠加片段 → 音频片段。滤镜里用索引引用。
    for clip in &spec.clips {
        let source = root.join(&clip.rel_path);
        if !source.exists() {
            return Err(format!("素材文件不存在: {}", source.display()));
        }
        let source_ms = source_duration_ms(clip.kind, clip.duration_ms, clip.speed);
        let seconds = ms_to_secs(if clip.kind == AssetKind::Image {
            clip.duration_ms
        } else {
            source_ms
        });
        if clip.kind == AssetKind::Image {
            args.extend([
                "-loop".to_string(),
                "1".to_string(),
                "-framerate".to_string(),
                spec.fps.to_string(),
            ]);
        } else if clip.kind == AssetKind::Video && hardware_decode {
            args.extend(
                backend
                    .decode_args()
                    .iter()
                    .map(|value| (*value).to_string()),
            );
        }
        if clip.source_in_ms > 0 {
            args.extend(["-ss".to_string(), ms_to_secs(clip.source_in_ms)]);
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
        } else if overlay.kind == AssetKind::Video && hardware_decode {
            args.extend(
                backend
                    .decode_args()
                    .iter()
                    .map(|value| (*value).to_string()),
            );
        }
        let source_ms = source_duration_ms(overlay.kind, overlay.duration_ms, overlay.speed);
        if overlay.source_in_ms > 0 {
            args.extend(["-ss".to_string(), ms_to_secs(overlay.source_in_ms)]);
        }
        args.extend([
            "-t".to_string(),
            ms_to_secs(if overlay.kind == AssetKind::Image {
                overlay.duration_ms
            } else {
                source_ms
            }),
            "-i".to_string(),
        ]);
        args.push(source.to_string_lossy().to_string());
    }
    for audio in &spec.audio {
        let source = root.join(&audio.rel_path);
        if !source.exists() {
            return Err(format!("音频文件不存在: {}", source.display()));
        }
        let source_ms = source_duration_ms(AssetKind::Audio, audio.duration_ms, audio.speed);
        if audio.source_in_ms > 0 {
            args.extend(["-ss".to_string(), ms_to_secs(audio.source_in_ms)]);
        }
        args.extend([
            "-t".to_string(),
            ms_to_secs(source_ms),
            "-i".to_string(),
            source.to_string_lossy().to_string(),
        ]);
    }

    let mut filters = Vec::new();
    for (index, clip) in spec.clips.iter().enumerate() {
        let speed = sanitize(clip.speed, 0.1, 8.0);
        let plain_speed = clip.kind == AssetKind::Image || (speed - 1.0).abs() < 0.0005;
        let mut chain = if plain_speed {
            format!(
                "[{index}:v]scale={w}:{h}:force_original_aspect_ratio=decrease,\
                 pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,setsar=1,settb=AVTB,format=yuv420p,\
                 trim=duration={sec},setpts=PTS-STARTPTS,fps={fps}",
                w = spec.width,
                h = spec.height,
                fps = spec.fps,
                sec = ms_to_secs(clip.duration_ms),
            )
        } else {
            let source_sec = ms_to_secs(source_duration_ms(clip.kind, clip.duration_ms, speed));
            let timeline_sec = ms_to_secs(clip.duration_ms);
            format!(
                "[{index}:v]scale={w}:{h}:force_original_aspect_ratio=decrease,\
                 pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,setsar=1,settb=AVTB,format=yuv420p,\
                 trim=duration={source_sec},setpts=(PTS-STARTPTS)/{speed},fps={fps},\
                 trim=duration={timeline_sec}",
                w = spec.width,
                h = spec.height,
                fps = spec.fps,
            )
        };
        append_effect_chain(
            &mut chain,
            clip.effect.as_ref(),
            clip.duration_ms,
            spec.width,
            spec.height,
            spec.fps,
        );
        chain.push_str(&format!("[v{index}]"));
        filters.push(chain);
    }

    let video_label = build_video_chain(spec, &map, &mut filters)?;
    let video_label = build_overlay_chain(spec, &map, overlay_base, &mut filters, video_label)?;

    let mut audio_label = None;
    if !spec.audio.is_empty() {
        let base = spec.clips.len() + spec.overlays.len();
        for (index, audio) in spec.audio.iter().enumerate() {
            let input = base + index;
            let start = map.map_ms(audio.start_ms);
            let speed = sanitize(audio.speed, 0.1, 8.0);
            let source_sec = ms_to_secs(source_duration_ms(
                AssetKind::Audio,
                audio.duration_ms,
                speed,
            ));
            let mut chain = format!("[{input}:a]atrim=duration={source_sec},asetpts=PTS-STARTPTS");
            let atempo = atempo_chain(speed);
            if !atempo.is_empty() {
                chain.push(',');
                chain.push_str(&atempo);
            }
            let volume = sanitize(audio.volume, 0.0, 2.0);
            chain.push_str(&format!(",adelay={start}|{start},volume={volume}"));
            let fade_in = audio.fade_in_ms.min(audio.duration_ms);
            let fade_out = audio.fade_out_ms.min(audio.duration_ms);
            if fade_in > 0 {
                chain.push_str(&format!(",afade=t=in:st=0:d={}", ms_to_secs(fade_in)));
            }
            if fade_out > 0 {
                let start_fade = audio.duration_ms.saturating_sub(fade_out);
                chain.push_str(&format!(
                    ",afade=t=out:st={}:d={}",
                    ms_to_secs(start_fade),
                    ms_to_secs(fade_out)
                ));
            }
            chain.push_str(&format!("[a{index}]"));
            filters.push(chain);
        }
        if spec.audio.len() == 1 {
            // 单轨音频不需要 amix：跳过混音器，也兼容不认识 normalize=0 的旧版 ffmpeg。
            filters.push(format!(
                "[a0]atrim=duration={},asetpts=PTS-STARTPTS[aout2]",
                ms_to_secs(map.total_ms.max(1))
            ));
        } else {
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
        }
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
    args.extend(["-t".into(), ms_to_secs(map.total_ms.max(1))]);
    args.extend(
        backend
            .encode_args()
            .iter()
            .map(|value| (*value).to_string()),
    );
    args.extend([
        "-movflags".into(),
        "+faststart".into(),
        target.to_string_lossy().to_string(),
    ]);
    Ok((args, temp_files))
}

fn append_effect_chain(
    chain: &mut String,
    effect: Option<&ComposeEffect>,
    clip_duration_ms: u64,
    width: u32,
    height: u32,
    fps: u32,
) {
    let Some(effect) = effect else {
        return;
    };
    let duration_ms = effect.duration_ms.clamp(1, clip_duration_ms.max(1));
    let duration_sec = duration_ms as f64 / 1000.0;
    let duration_s = ms_to_secs(duration_ms);
    match effect.kind {
        EffectKind::Fade => {
            if effect_direction_enabled(effect.params.get("in")) {
                chain.push_str(&format!(",fade=t=in:st=0:d={duration_s}"));
            }
            if effect_direction_enabled(effect.params.get("out")) {
                let fade_out_start = clip_duration_ms.saturating_sub(duration_ms);
                chain.push_str(&format!(
                    ",fade=t=out:st={}:d={duration_s}",
                    ms_to_secs(fade_out_start)
                ));
            }
        }
        EffectKind::WhipPan => {
            let blur = effect_param_f64(effect.params.get("blur_px"), 24.0, 0.0, 128.0);
            let max_x = match effect
                .params
                .get("direction")
                .and_then(serde_json::Value::as_str)
            {
                Some("right_to_left") => {
                    format!("(iw-ow)*max(0,1-min(t/{duration_sec:.4},1))")
                }
                _ => format!("(iw-ow)*min(t/{duration_sec:.4},1)"),
            };
            chain.push_str(&format!(
                ",gblur=sigma={blur:.3}:enable='lte(t,{duration_s})',\
                 crop=w=trunc(iw*0.82):h=ih:x='{max_x}':y=0,scale={width}:{height}"
            ));
        }
        EffectKind::FreezeZoom => {
            let frames = ((duration_ms as f64 / 1000.0) * fps as f64).max(1.0);
            let hold_frames =
                (effect_param_f64(effect.params.get("hold_ms"), 350.0, 0.0, duration_ms as f64)
                    / 1000.0
                    * fps as f64)
                    .min(frames);
            let zoom = effect_param_f64(effect.params.get("zoom"), 1.12, 1.0, 4.0);
            let active_frames = (frames - hold_frames).max(1.0);
            let progress = format!("min(max(on-{hold_frames:.3},0)/{active_frames:.3},1)");
            chain.push_str(&format!(
                ",zoompan=z='1+{:.4}*sin(PI*{progress})':\
                 x='iw/2-(iw/zoom/2)':y='ih/2-(ih/zoom/2)':\
                 d=1:s={width}x{height}:fps={fps}",
                zoom - 1.0,
            ));
        }
        EffectKind::TitlePop => {
            let frames = ((duration_ms as f64 / 1000.0) * fps as f64).max(1.0);
            let from = effect_param_f64(effect.params.get("from_scale"), 0.92, 0.1, 3.0);
            let to = effect_param_f64(effect.params.get("to_scale"), 1.0, 0.1, 3.0);
            let bounce = effect_param_f64(effect.params.get("bounce"), 0.04, 0.0, 1.0);
            let progress = format!("min(on/{frames:.3},1)");
            chain.push_str(&format!(
                ",zoompan=z='{from:.4}+{delta:.4}*(1-pow(1-{progress},3))+\
                 {bounce:.4}*sin(PI*{progress})':\
                 x='iw/2-(iw/zoom/2)':y='ih/2-(ih/zoom/2)':\
                 d=1:s={width}x{height}:fps={fps}",
                delta = to - from,
            ));
        }
    }
}

fn effect_direction_enabled(value: Option<&serde_json::Value>) -> bool {
    match value {
        None => true,
        Some(serde_json::Value::Bool(enabled)) => *enabled,
        Some(serde_json::Value::String(value)) => !matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "none" | "cut" | "off"
        ),
        Some(_) => true,
    }
}

fn effect_param_f64(value: Option<&serde_json::Value>, fallback: f64, min: f64, max: f64) -> f64 {
    value
        .and_then(serde_json::Value::as_f64)
        .filter(|value| value.is_finite())
        .unwrap_or(fallback)
        .clamp(min, max)
}

/// 保留主轨空隙（黑场），无转场边界用 concat，连续转场用 xfade；返回最终视频标签。
fn build_video_chain(
    spec: &ComposeSpec,
    map: &TimelineMap,
    filters: &mut Vec<String>,
) -> Result<String, String> {
    let clips = &spec.clips;
    if clips.is_empty() {
        return Err("没有可合成片段".into());
    }
    let mut labels = Vec::new();
    let mut gap_count = 0usize;
    let mut push_gap = |duration_ms: u64, labels: &mut Vec<String>, filters: &mut Vec<String>| {
        if duration_ms == 0 {
            return;
        }
        let label = format!("gap{gap_count}");
        gap_count += 1;
        filters.push(format!(
            "color=c=black:s={w}x{h}:r={fps}:d={duration},setsar=1,format=yuv420p[{label}]",
            w = spec.width,
            h = spec.height,
            fps = spec.fps,
            duration = ms_to_secs(duration_ms),
        ));
        labels.push(label);
    };

    let mut index = 0usize;
    let mut previous_end = 0u64;
    while index < clips.len() {
        let clip = &clips[index];
        if index == 0 {
            push_gap(clip.start_ms, &mut labels, filters);
        } else if clip.start_ms > previous_end {
            push_gap(clip.start_ms - previous_end, &mut labels, filters);
        }

        let from = index;
        let mut to = index;
        while to + 1 < clips.len() {
            let current = &clips[to];
            let next = &clips[to + 1];
            let current_end = current.start_ms.saturating_add(current.duration_ms);
            if next.start_ms == current_end && next.transition.is_some() {
                to += 1;
            } else {
                break;
            }
        }
        labels.push(build_video_group(clips, from, to, filters)?);
        previous_end = clips[to].start_ms.saturating_add(clips[to].duration_ms);
        index = to + 1;
    }

    let base_end = map.map_ms(previous_end);
    if map.total_ms > base_end {
        push_gap(map.total_ms - base_end, &mut labels, filters);
    }

    if labels.len() == 1 {
        return Ok(labels.remove(0));
    }
    let inputs: String = labels.iter().map(|label| format!("[{label}]")).collect();
    filters.push(format!("{inputs}concat=n={}:v=1:a=0[vcat]", labels.len()));
    Ok("vcat".to_string())
}

fn build_video_group(
    clips: &[ComposeClip],
    from: usize,
    to: usize,
    filters: &mut Vec<String>,
) -> Result<String, String> {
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
        let next = format!("x{from}_{index}");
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
        let speed = sanitize(overlay.speed, 0.1, 8.0);
        let plain_speed = overlay.kind == AssetKind::Image || (speed - 1.0).abs() < 0.0005;
        let start_s = ms_to_secs(start);
        let end_s = ms_to_secs(end.min(total));
        let mut chain = if plain_speed {
            format!(
                "[{input}:v]scale={width}:{height}:force_original_aspect_ratio=decrease,setsar=1,\
                 trim=duration={seconds},setpts=PTS-STARTPTS+{start_s}/TB,fps={fps}",
                input = input_base + index,
                fps = spec.fps,
            )
        } else {
            let source_sec =
                ms_to_secs(source_duration_ms(overlay.kind, overlay.duration_ms, speed));
            format!(
                "[{input}:v]scale={width}:{height}:force_original_aspect_ratio=decrease,setsar=1,\
                 trim=duration={source_sec},setpts=(PTS-STARTPTS)/{speed}+{start_s}/TB,\
                 fps={fps}",
                input = input_base + index,
                fps = spec.fps,
            )
        };
        append_effect_chain(
            &mut chain,
            overlay.effect.as_ref(),
            overlay.duration_ms,
            width,
            height,
            spec.fps,
        );
        chain.push_str(",format=rgba");
        let fade_in = overlay.fade_in_ms.min(overlay.duration_ms);
        let fade_out = overlay.fade_out_ms.min(overlay.duration_ms);
        if fade_in > 0 {
            chain.push_str(&format!(
                ",fade=t=in:st=0:d={}:alpha=1",
                ms_to_secs(fade_in)
            ));
        }
        if fade_out > 0 {
            let fade_start = overlay.duration_ms.saturating_sub(fade_out);
            chain.push_str(&format!(
                ",fade=t=out:st={}:d={}:alpha=1",
                ms_to_secs(fade_start),
                ms_to_secs(fade_out)
            ));
        }
        chain.push_str(&format!(",colorchannelmixer=aa={opacity}[ov{index}]"));
        filters.push(chain);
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

/// 时间轴显示时长对应的源素材时长：倍速越高，需要的源片段越长。
fn source_duration_ms(kind: AssetKind, duration_ms: u64, speed: f64) -> u64 {
    if kind == AssetKind::Image {
        return duration_ms.max(1);
    }
    let speed = sanitize(speed, 0.1, 8.0);
    ((duration_ms as f64) * speed).round().max(1.0) as u64
}

/// ffmpeg 的 atempo 单次只接受 0.5..=2.0，超出范围时串联多级。
fn atempo_chain(speed: f64) -> String {
    let mut speed = sanitize(speed, 0.1, 8.0);
    if (speed - 1.0).abs() < 0.0005 {
        return String::new();
    }
    let mut parts = Vec::new();
    while speed > 2.0 {
        parts.push("atempo=2.0".to_string());
        speed /= 2.0;
    }
    while speed < 0.5 {
        parts.push("atempo=0.5".to_string());
        speed /= 0.5;
    }
    if (speed - 1.0).abs() >= 0.0005 {
        parts.push(format!("atempo={speed:.6}"));
    }
    parts.join(",")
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
        clip_at(rel_path, 0, duration_ms)
    }

    fn clip_at(rel_path: &str, start_ms: u64, duration_ms: u64) -> ComposeClip {
        ComposeClip {
            rel_path: rel_path.into(),
            kind: AssetKind::Image,
            start_ms,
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
    fn hardware_backends_prefer_nvidia_and_keep_software_fallback() {
        assert!(EncoderBackend::Nvenc.encode_args().contains(&"h264_nvenc"));
        assert!(EncoderBackend::Nvenc.decode_args().contains(&"cuda"));
        assert!(EncoderBackend::Qsv.encode_args().contains(&"h264_qsv"));
        assert!(EncoderBackend::Software.encode_args().contains(&"libx264"));
        assert!(EncoderBackend::Software.decode_args().is_empty());
    }

    #[test]
    fn transitions_use_xfade_and_shift_time() {
        let root = std::env::temp_dir();
        let mut spec = spec(&root);
        spec.clips = vec![clip("a.png", 1000), {
            let mut clip = clip_at("a.png", 1000, 1000);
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
                let mut clip = clip_at("a.png", 1000, 1000);
                clip.transition = Some((ComposeTransition::Dissolve, 200));
                clip
            },
            clip_at("a.png", 2000, 1000),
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
            let mut clip = clip_at("a.png", 1000, 1000);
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
        let map = TimelineMap::new(&[clip_at("a", 0, 1000), clip_at("b", 1000, 1000)]);
        assert_eq!(map.total_ms, 2000);
        assert_eq!(map.map_ms(5000), 5000);
    }

    #[test]
    fn main_gaps_source_in_speed_and_audio_controls_are_rendered() {
        let root = std::env::temp_dir().join(format!("sdw-ctrl-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.png"), png(8, 8)).unwrap();
        std::fs::write(root.join("audio.wav"), b"placeholder").unwrap();
        let mut spec = spec(&root);
        let mut first = clip_at("a.png", 0, 1000);
        first.kind = AssetKind::Video;
        first.source_in_ms = 500;
        first.speed = 2.0;
        spec.clips = vec![first, clip_at("a.png", 1500, 1000)];
        spec.audio = vec![ComposeAudioClip {
            rel_path: "audio.wav".into(),
            start_ms: 0,
            duration_ms: 1000,
            source_in_ms: 250,
            speed: 1.0,
            volume: 0.5,
            fade_in_ms: 100,
            fade_out_ms: 200,
        }];
        let (args, _) = build_args(&root, &spec, &root.join("out.mp4")).unwrap();
        let joined = args.join(" ");
        assert!(joined.contains("-ss 0.500"), "{joined}");
        assert!(
            joined.contains("trim=duration=2.000,setpts=(PTS-STARTPTS)/2"),
            "{joined}"
        );
        assert!(
            joined.contains("color=c=black:s=64x36:r=10:d=0.500"),
            "{joined}"
        );
        assert!(joined.contains("-ss 0.250"), "{joined}");
        assert!(
            joined.contains(
                "adelay=0|0,volume=0.5,afade=t=in:st=0:d=0.100,afade=t=out:st=0.800:d=0.200"
            ),
            "{joined}"
        );
        assert!(joined.contains("-t 2.500"), "{joined}");
        assert!(!joined.contains("amix="), "单轨音频不应走 amix: {joined}");
        assert!(
            joined.contains("[a0]atrim=duration=2.500,asetpts=PTS-STARTPTS[aout2]"),
            "{joined}"
        );
        let _ = std::fs::remove_dir_all(root);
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
            effect: None,
            source_in_ms: 0,
            speed: 1.0,
            fade_in_ms: 0,
            fade_out_ms: 0,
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
        // 叠加轨比主轨长时，输出时长会扩展到叠加轨末尾。
        assert!(joined.contains("enable='between(t,0.100,0.400)'"));
        assert!(joined.contains("[vcat][ov0]overlay="));
    }

    #[test]
    fn ffmpeg_composites_overlay_when_available() {
        if hidden_command("ffmpeg").arg("-version").output().is_err() {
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
        let composer = FfmpegComposer::new(&root);
        let (rel, size, _) = composer.compose(&spec).unwrap();
        assert!(size > 0);
        let output = composer.root().join(&rel);
        let frame = |seconds: &str, name: &str| {
            let path = root.join(name);
            let result = hidden_command("ffmpeg")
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
        if hidden_command("ffmpeg").arg("-version").output().is_err() {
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
        if hidden_command("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let root = std::env::temp_dir().join(format!("sdw-export-av-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.png"), png(8, 8)).unwrap();
        // 生成 1.2s 正弦波音频。
        let status = hidden_command("ffmpeg")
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
            let mut clip = clip_at("a.png", 1000, 1000);
            clip.transition = Some((ComposeTransition::Fade, 400));
            clip
        }];
        spec.audio = vec![ComposeAudioClip {
            rel_path: "audio.wav".into(),
            start_ms: 0,
            duration_ms: 1200,
            source_in_ms: 0,
            speed: 1.0,
            volume: 1.0,
            fade_in_ms: 0,
            fade_out_ms: 0,
        }];
        let composer = FfmpegComposer::new(&root);
        let (rel, size, _) = composer.compose(&spec).unwrap();
        assert!(size > 0);
        // 输出应该同时有视频和音频流。
        let probe = hidden_command("ffprobe")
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
        if hidden_command("ffmpeg").arg("-version").output().is_err() {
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
        if hidden_command("ffmpeg").arg("-version").output().is_err() {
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
        let probe = hidden_command("ffprobe")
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

    #[test]
    fn programmatic_effects_use_template_parameters() {
        let effect = ComposeEffect {
            kind: EffectKind::WhipPan,
            duration_ms: 500,
            params: serde_json::json!({
                "direction": "right_to_left",
                "blur_px": 37
            }),
        };
        let mut chain = String::new();
        append_effect_chain(&mut chain, Some(&effect), 3000, 1920, 1080, 30);
        assert!(chain.contains("gblur=sigma=37.000"));
        assert!(chain.contains("max(0,1-min(t/0.5000,1))"));

        let effect = ComposeEffect {
            kind: EffectKind::FreezeZoom,
            duration_ms: 1000,
            params: serde_json::json!({"hold_ms": 400, "zoom": 1.5}),
        };
        chain.clear();
        append_effect_chain(&mut chain, Some(&effect), 3000, 1920, 1080, 30);
        assert!(chain.contains("max(on-12.000,0)"));
        assert!(chain.contains("1+0.5000*sin"));

        let effect = ComposeEffect {
            kind: EffectKind::TitlePop,
            duration_ms: 1000,
            params: serde_json::json!({
                "from_scale": 0.7,
                "to_scale": 1.2,
                "bounce": 0.09
            }),
        };
        chain.clear();
        append_effect_chain(&mut chain, Some(&effect), 3000, 1920, 1080, 30);
        assert!(chain.contains("0.7000+0.5000"));
        assert!(chain.contains("0.0900*sin"));

        let effect = ComposeEffect {
            kind: EffectKind::Fade,
            duration_ms: 400,
            params: serde_json::json!({"in": "fade", "out": false}),
        };
        chain.clear();
        append_effect_chain(&mut chain, Some(&effect), 3000, 1920, 1080, 30);
        assert!(chain.contains("fade=t=in"));
        assert!(!chain.contains("fade=t=out"));
    }

    #[test]
    fn ffmpeg_renders_every_programmatic_effect_when_available() {
        if hidden_command("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let root = std::env::temp_dir().join(format!("sdw-effects-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.png"), png(16, 16)).unwrap();
        let cases = [
            (
                EffectKind::Fade,
                serde_json::json!({"in": true, "out": true}),
            ),
            (
                EffectKind::WhipPan,
                serde_json::json!({"direction": "left_to_right", "blur_px": 16}),
            ),
            (
                EffectKind::FreezeZoom,
                serde_json::json!({"hold_ms": 100, "zoom": 1.2}),
            ),
            (
                EffectKind::TitlePop,
                serde_json::json!({"from_scale": 0.8, "to_scale": 1.0, "bounce": 0.03}),
            ),
        ];
        for (kind, params) in cases {
            let mut spec = spec(&root);
            spec.clips[0].duration_ms = 600;
            spec.clips[0].effect = Some(ComposeEffect {
                kind,
                duration_ms: 300,
                params,
            });
            let composer = FfmpegComposer::new(&root);
            let (_, size, _) = composer
                .compose(&spec)
                .unwrap_or_else(|error| panic!("{kind:?} 应能真实渲染，实际失败: {error}"));
            assert!(size > 0, "{kind:?} 生成了空文件");
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
