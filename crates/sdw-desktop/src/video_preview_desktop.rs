//! 本地视频预览：ffmpeg 解码帧到 `Pixels`，音频走 Rune 的独立音频播放器。
//!
//! 原生 `El::video` 的 GPU 视频表面在完整窗口渲染链路中会卡住主线程；这里改用
//! 已验证稳定的普通图片上传路径，帧仍按输入帧率实时解码。

use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rune::{Pixels, Player, Waker};
use serde_json::Value;

const MAX_PREVIEW_WIDTH: u32 = 960;
const MAX_PREVIEW_HEIGHT: u32 = 540;
const DEFAULT_FPS: f64 = 24.0;
const SCALE_FLAGS: &str = "fast_bilinear";
static NEXT_TEMP_FILE: AtomicU64 = AtomicU64::new(1);
static SELECTED_DECODE_BACKEND: OnceLock<DecodeBackend> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DecodeBackend {
    Cuda,
    Qsv,
    D3d11va,
    VideoToolbox,
    None,
}

impl DecodeBackend {
    const CANDIDATES: [Self; 4] = [Self::Cuda, Self::Qsv, Self::D3d11va, Self::VideoToolbox];

    fn name(self) -> &'static str {
        match self {
            Self::Cuda => "cuda",
            Self::Qsv => "qsv",
            Self::D3d11va => "d3d11va",
            Self::VideoToolbox => "videotoolbox",
            Self::None => "software",
        }
    }

    fn args(self) -> &'static [&'static str] {
        match self {
            Self::Cuda => &["-hwaccel", "cuda"],
            Self::Qsv => &["-hwaccel", "qsv"],
            Self::D3d11va => &["-hwaccel", "d3d11va"],
            Self::VideoToolbox => &["-hwaccel", "videotoolbox"],
            Self::None => &[],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoPreviewState {
    Ready,
    Playing,
    Paused,
    Ended,
    Failed(String),
}

#[derive(Debug)]
struct PlaybackStatus {
    state: VideoPreviewState,
    position_ms: u64,
    next_frame: u64,
}

struct PreviewShared {
    pixels: Pixels,
    status: Mutex<PlaybackStatus>,
    waker: Waker,
    dirty: AtomicBool,
    muted: AtomicBool,
    duration_ms: u64,
    fps: f64,
    total_frames: u64,
    width: u32,
    height: u32,
    stream_index: u64,
    decode_backend: DecodeBackend,
    audio: Option<Player>,
}

#[derive(Clone, Copy, Debug)]
struct SeekRequest {
    generation: u64,
    target_ms: u64,
}

#[derive(Debug, Default)]
struct SeekQueueState {
    pending: Option<SeekRequest>,
    generation: u64,
    stopping: bool,
}

#[derive(Debug, Default)]
struct SeekQueue {
    state: Mutex<SeekQueueState>,
    ready: Condvar,
}

impl SeekQueue {
    fn request(&self, target_ms: u64) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.generation = state.generation.wrapping_add(1);
        state.pending = Some(SeekRequest {
            generation: state.generation,
            target_ms,
        });
        self.ready.notify_one();
    }

    fn cancel(&self) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.generation = state.generation.wrapping_add(1);
        state.pending = None;
    }

    fn take(&self) -> Option<SeekRequest> {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        loop {
            if state.stopping {
                return None;
            }
            if let Some(request) = state.pending.take() {
                return Some(request);
            }
            state = self
                .ready
                .wait(state)
                .unwrap_or_else(|error| error.into_inner());
        }
    }

    fn is_current(&self, generation: u64) -> bool {
        let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        !state.stopping && state.generation == generation
    }

    fn stop(&self) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.stopping = true;
        state.pending = None;
        self.ready.notify_all();
    }
}

struct PlaybackSegment {
    stop: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
    join: Option<JoinHandle<()>>,
}

impl PlaybackSegment {
    fn stop(&mut self) {
        let Some(join) = self.join.take() else {
            return;
        };
        self.stop.store(true, Ordering::Release);
        let child = self
            .child
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        if let Some(mut child) = child {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = join.join();
    }
}

impl Drop for PlaybackSegment {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct PreparedVideo {
    path: Option<PathBuf>,
    width: u32,
    height: u32,
    duration_ms: u64,
    fps: f64,
    first_frame: Vec<u8>,
    has_audio: bool,
    stream_index: u64,
    decode_backend: DecodeBackend,
}

impl PreparedVideo {
    pub fn prepare(mut bytes: Vec<u8>, extension: &str) -> Result<Self, String> {
        if bytes.is_empty() {
            return Err("视频文件为空".into());
        }
        let ext = sanitize_extension(extension);
        let dir = std::env::temp_dir().join("sdw-video-preview");
        std::fs::create_dir_all(&dir).map_err(|error| format!("创建视频临时目录失败: {error}"))?;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0);
        let sequence = NEXT_TEMP_FILE.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("{}-{stamp}-{sequence}.{ext}", std::process::id()));
        std::fs::write(&path, &bytes).map_err(|error| format!("写入视频临时文件失败: {error}"))?;
        bytes.clear();

        let probe = match probe_video(&path) {
            Ok(probe) => probe,
            Err(error) => {
                let _ = std::fs::remove_file(&path);
                return Err(error);
            }
        };
        let (width, height) = fit_preview_size(probe.width, probe.height);
        let (first_frame, decode_backend) =
            match decode_first_frame_with_fallback(&path, probe.stream_index, width, height) {
                Ok(result) => result,
                Err(error) => {
                    let _ = std::fs::remove_file(&path);
                    return Err(error);
                }
            };
        Ok(Self {
            path: Some(path),
            width,
            height,
            duration_ms: probe.duration_ms,
            fps: probe.fps,
            first_frame,
            has_audio: probe.has_audio,
            stream_index: probe.stream_index,
            decode_backend,
        })
    }

    pub fn into_preview(mut self, waker: Waker, with_audio: bool) -> VideoPreview {
        let path = self.path.take();
        let pixels = Pixels::from_rgba(
            self.width,
            self.height,
            std::mem::take(&mut self.first_frame),
        );
        let audio = if with_audio && self.has_audio {
            path.as_ref().map(|path| {
                let player = Player::audio(path.clone());
                player.set_muted(false);
                player
            })
        } else {
            None
        };
        let total_frames = ((self.duration_ms as f64 * self.fps) / 1000.0)
            .ceil()
            .max(1.0) as u64;
        let shared = Arc::new(PreviewShared {
            pixels,
            status: Mutex::new(PlaybackStatus {
                state: VideoPreviewState::Ready,
                position_ms: 0,
                next_frame: 0,
            }),
            waker,
            dirty: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            duration_ms: self.duration_ms,
            fps: self.fps,
            total_frames,
            width: self.width,
            height: self.height,
            stream_index: self.stream_index,
            decode_backend: self.decode_backend,
            audio,
        });
        let seek_queue = Arc::new(SeekQueue::default());
        let scrubber = path
            .clone()
            .and_then(|path| VideoScrubber::start(shared.clone(), path, seek_queue.clone()))
            .map(Arc::new);
        VideoPreview {
            shared,
            segment: Mutex::new(None),
            path,
            scrubber,
        }
    }
}

impl Drop for PreparedVideo {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub struct VideoPreview {
    shared: Arc<PreviewShared>,
    segment: Mutex<Option<PlaybackSegment>>,
    path: Option<PathBuf>,
    scrubber: Option<Arc<VideoScrubber>>,
}

struct VideoScrubber {
    queue: Arc<SeekQueue>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl VideoScrubber {
    fn start(shared: Arc<PreviewShared>, path: PathBuf, queue: Arc<SeekQueue>) -> Option<Self> {
        let worker = spawn_seek_worker(shared, queue.clone(), path).ok()?;
        Some(Self {
            queue,
            worker: Mutex::new(Some(worker)),
        })
    }

    fn cancel(&self) {
        self.queue.cancel();
    }

    fn request(&self, target_ms: u64) {
        self.queue.request(target_ms);
    }

    fn stop(&self) {
        self.queue.stop();
        if let Some(worker) = self
            .worker
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
        {
            let _ = worker.join();
        }
    }
}

impl VideoPreview {
    pub fn pixels(&self) -> &Pixels {
        &self.shared.pixels
    }

    pub fn state(&self) -> VideoPreviewState {
        lock(&self.shared.status).state.clone()
    }

    pub fn is_playing(&self) -> bool {
        self.state() == VideoPreviewState::Playing
    }

    pub fn is_failed(&self) -> bool {
        matches!(self.state(), VideoPreviewState::Failed(_))
    }

    pub fn duration_secs(&self) -> f64 {
        self.shared.duration_ms as f64 / 1000.0
    }

    pub fn time_secs(&self) -> f64 {
        let position = lock(&self.shared.status).position_ms;
        (position as f64 / 1000.0).clamp(0.0, self.duration_secs())
    }

    pub fn muted(&self) -> bool {
        self.shared.muted.load(Ordering::Acquire)
    }

    pub fn has_audio(&self) -> bool {
        self.shared.audio.is_some()
    }

    pub fn toggle_muted(&self) {
        let muted = !self.shared.muted.fetch_xor(true, Ordering::AcqRel);
        if let Some(audio) = &self.shared.audio {
            audio.set_muted(muted);
        }
        self.mark_dirty();
    }

    /// 定位到指定时间并显示对应帧；保持暂停，供时间轴点选后预览。
    pub fn seek_ms(&self, target_ms: u64) -> Result<(), String> {
        if let Some(scrubber) = &self.scrubber {
            scrubber.cancel();
        }
        self.stop_segment();
        if let Some(audio) = &self.shared.audio {
            audio.pause();
        }
        let Some(path) = self.path.as_ref() else {
            return Err("视频临时文件不存在".into());
        };
        let target_ms = target_ms.min(self.shared.duration_ms);
        let (pixels, frame, position_ms) = decode_seek_frame(
            path,
            &self.shared,
            target_ms,
            self.shared.decode_backend,
            &|| false,
        )?
        .ok_or_else(|| "视频定位被取消".to_string())?;
        self.shared
            .pixels
            .set(self.shared.width, self.shared.height, pixels);
        {
            let mut status = lock(&self.shared.status);
            status.state = VideoPreviewState::Paused;
            status.position_ms = position_ms;
            status.next_frame = frame;
        }
        self.mark_dirty();
        Ok(())
    }

    /// 拖动播放头时使用：只保留最新目标，由后台线程合并解码，避免阻塞界面。
    pub fn scrub_ms(&self, target_ms: u64) -> Result<(), String> {
        if self.path.is_none() {
            return Err("视频临时文件不存在".into());
        }
        let target_ms = target_ms.min(self.shared.duration_ms);
        self.stop_segment();
        if let Some(audio) = &self.shared.audio {
            audio.pause();
        }
        let Some(scrubber) = &self.scrubber else {
            return self.seek_ms(target_ms);
        };
        let target_frame = frame_for_ms(
            self.shared.duration_ms,
            self.shared.fps,
            self.shared.total_frames,
            target_ms,
        );
        {
            let mut status = lock(&self.shared.status);
            if status.state == VideoPreviewState::Paused && status.next_frame == target_frame {
                drop(status);
                self.mark_dirty();
                return Ok(());
            }
            status.state = VideoPreviewState::Paused;
            status.position_ms = target_ms;
            status.next_frame = target_frame;
            scrubber.request(target_ms);
        }
        self.mark_dirty();
        Ok(())
    }

    pub fn play(&self) -> Result<(), String> {
        if self.is_playing() {
            return Ok(());
        }
        self.stop_segment();
        let (start_frame, restart_clock) = {
            let status = lock(&self.shared.status);
            if let Some(scrubber) = &self.scrubber {
                scrubber.cancel();
            }
            match &status.state {
                VideoPreviewState::Ended => (0, true),
                VideoPreviewState::Failed(_) => (0, true),
                VideoPreviewState::Ready | VideoPreviewState::Paused => {
                    (status.next_frame.min(self.shared.total_frames), false)
                }
                VideoPreviewState::Playing => return Ok(()),
            }
        };
        if start_frame >= self.shared.total_frames {
            {
                let mut status = lock(&self.shared.status);
                status.state = VideoPreviewState::Ended;
                status.position_ms = self.shared.duration_ms;
                status.next_frame = self.shared.total_frames;
            }
            self.mark_dirty();
            return Ok(());
        }
        let Some(path) = self.path.as_ref() else {
            self.fail("视频临时文件不存在");
            return Err("视频临时文件不存在".into());
        };
        {
            let mut status = lock(&self.shared.status);
            status.state = VideoPreviewState::Playing;
            status.next_frame = start_frame;
            if restart_clock {
                status.position_ms = 0;
            }
        }
        let segment = match spawn_segment(self.shared.clone(), path.clone(), start_frame) {
            Ok(segment) => segment,
            Err(error) => {
                self.fail(&error);
                return Err(error);
            }
        };
        *self
            .segment
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(segment);
        if let Some(audio) = &self.shared.audio
            && (restart_clock || start_frame > 0)
        {
            audio.seek(start_frame as f64 / self.shared.fps);
        }
        self.mark_dirty();
        Ok(())
    }

    pub fn pause(&self) {
        self.stop_segment();
        {
            let mut status = lock(&self.shared.status);
            if status.state == VideoPreviewState::Playing {
                status.state = VideoPreviewState::Paused;
            }
        }
        if let Some(audio) = &self.shared.audio {
            audio.pause();
        }
        self.mark_dirty();
    }

    pub fn toggle(&self) {
        if self.is_playing() {
            self.pause();
        } else {
            let _ = self.play();
        }
    }

    pub fn take_dirty(&self) -> bool {
        self.shared.dirty.swap(false, Ordering::AcqRel)
    }

    fn stop_segment(&self) {
        let segment = self
            .segment
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        if let Some(mut segment) = segment {
            segment.stop();
        }
    }

    fn fail(&self, error: &str) {
        lock(&self.shared.status).state = VideoPreviewState::Failed(error.to_owned());
        self.mark_dirty();
    }

    fn mark_dirty(&self) {
        self.shared.dirty.store(true, Ordering::Release);
        (self.shared.waker)();
    }

    #[cfg(test)]
    pub fn stub(pixels: Pixels) -> Self {
        let (width, height) = pixels.size();
        Self {
            shared: Arc::new(PreviewShared {
                pixels,
                status: Mutex::new(PlaybackStatus {
                    state: VideoPreviewState::Ready,
                    position_ms: 0,
                    next_frame: 0,
                }),
                waker: Arc::new(|| {}),
                dirty: AtomicBool::new(false),
                muted: AtomicBool::new(false),
                duration_ms: 1_000,
                fps: DEFAULT_FPS,
                total_frames: 24,
                width,
                height,
                stream_index: 0,
                decode_backend: DecodeBackend::None,
                audio: None,
            }),
            segment: Mutex::new(None),
            path: None,
            scrubber: None,
        }
    }
}

impl Drop for VideoPreview {
    fn drop(&mut self) {
        self.stop_segment();
        if let Some(audio) = &self.shared.audio {
            audio.pause();
        }
        if let Some(scrubber) = &self.scrubber {
            scrubber.stop();
        }
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn decode_seek_frame(
    path: &Path,
    shared: &PreviewShared,
    target_ms: u64,
    preferred: DecodeBackend,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<(Vec<u8>, u64, u64)>, String> {
    let frame = frame_for_ms(
        shared.duration_ms,
        shared.fps,
        shared.total_frames,
        target_ms,
    );
    let pixels = match decode_frame_at(path, shared, frame, preferred, cancelled) {
        Ok(Some(pixels)) => pixels,
        Ok(None) => return Ok(None),
        Err(first_error) if preferred != DecodeBackend::None => {
            if cancelled() {
                return Ok(None);
            }
            decode_frame_at(path, shared, frame, DecodeBackend::None, cancelled)?
                .ok_or(first_error)?
        }
        Err(first_error) => return Err(first_error),
    };
    let position_ms = ((frame as f64 * 1000.0) / shared.fps)
        .round()
        .min(shared.duration_ms as f64) as u64;
    Ok(Some((pixels, frame, position_ms)))
}

fn spawn_seek_worker(
    shared: Arc<PreviewShared>,
    queue: Arc<SeekQueue>,
    path: PathBuf,
) -> Result<JoinHandle<()>, String> {
    std::thread::Builder::new()
        .name("sdw-video-scrub".into())
        .spawn(move || {
            while let Some(request) = queue.take() {
                if !queue.is_current(request.generation) {
                    continue;
                }
                let cancelled = || !queue.is_current(request.generation);
                let decoded = decode_seek_frame(
                    &path,
                    &shared,
                    request.target_ms,
                    DecodeBackend::None,
                    &cancelled,
                );
                match decoded {
                    Ok(Some((pixels, frame, position_ms))) => {
                        let mut status = lock(&shared.status);
                        if queue.is_current(request.generation) {
                            shared.pixels.set(shared.width, shared.height, pixels);
                            status.state = VideoPreviewState::Paused;
                            status.position_ms = position_ms;
                            status.next_frame = frame;
                            shared.dirty.store(true, Ordering::Release);
                            (shared.waker)();
                        } else {
                            continue;
                        }
                    }
                    Ok(None) => continue,
                    Err(error) => {
                        let mut status = lock(&shared.status);
                        if queue.is_current(request.generation) {
                            status.state = VideoPreviewState::Failed(error);
                            shared.dirty.store(true, Ordering::Release);
                            (shared.waker)();
                        }
                    }
                }
            }
        })
        .map_err(|error| format!("创建视频定位线程失败: {error}"))
}

fn spawn_segment(
    shared: Arc<PreviewShared>,
    path: PathBuf,
    start_frame: u64,
) -> Result<PlaybackSegment, String> {
    let start_secs = start_frame as f64 / shared.fps;
    let filter = format!(
        "fps={:.6},scale={}:{}:flags={SCALE_FLAGS}",
        shared.fps, shared.width, shared.height,
    );
    let mut command = tool_command("ffmpeg");
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    if start_frame > 0 {
        command.arg("-ss").arg(format!("{start_secs:.6}"));
    }
    command.args(shared.decode_backend.args());
    command
        .arg("-re")
        .arg("-i")
        .arg(&path)
        .args(["-map", &format!("0:{}", shared.stream_index)])
        .args(["-an", "-sn", "-dn", "-vf"])
        .arg(filter)
        .args(["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("启动 ffmpeg 播放失败: {error}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "ffmpeg 没有提供视频输出管道".to_owned())?;
    let mut stderr = child.stderr.take();
    let child = Arc::new(Mutex::new(Some(child)));
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let thread_child = child.clone();
    let join = std::thread::Builder::new()
        .name("sdw-video-frame".into())
        .spawn(move || {
            let frame_len = shared.width as usize * shared.height as usize * 4;
            let mut reader = BufReader::new(stdout);
            let mut frame = vec![0u8; frame_len];
            let mut decoded = 0u64;
            let mut failure: Option<String> = None;

            loop {
                if thread_stop.load(Ordering::Acquire) {
                    return;
                }
                match reader.read_exact(&mut frame) {
                    Ok(()) => {
                        if thread_stop.load(Ordering::Acquire) {
                            return;
                        }
                        let frame_index = start_frame + decoded;
                        let position_ms = ((frame_index as f64 * 1000.0) / shared.fps)
                            .round()
                            .min(shared.duration_ms as f64)
                            as u64;
                        shared.pixels.set(
                            shared.width,
                            shared.height,
                            std::mem::replace(&mut frame, vec![0u8; frame_len]),
                        );
                        if decoded == 0
                            && let Some(audio) = &shared.audio
                        {
                            audio.play();
                        }
                        {
                            let mut status = lock(&shared.status);
                            status.position_ms = position_ms;
                            status.next_frame = frame_index.saturating_add(1);
                        }
                        decoded = decoded.saturating_add(1);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => break,
                    Err(error) => {
                        failure = Some(format!("读取视频帧失败: {error}"));
                        break;
                    }
                }
            }

            if thread_stop.load(Ordering::Acquire) {
                return;
            }
            if failure.is_some()
                && let Some(mut child) = thread_child
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .take()
            {
                let _ = child.kill();
                let _ = child.wait();
            }
            let mut stderr_text = String::new();
            if let Some(stderr) = stderr.as_mut() {
                let _ = stderr.read_to_string(&mut stderr_text);
            }
            let exit_status = thread_child
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .take()
                .and_then(|mut child| child.wait().ok());
            if failure.is_none() && exit_status.is_some_and(|status| !status.success()) {
                let detail: String = stderr_text.trim().chars().take(260).collect();
                failure = Some(if detail.is_empty() {
                    "视频解码失败：ffmpeg 异常退出".into()
                } else {
                    format!("视频解码失败：{detail}")
                });
            }

            if let Some(error) = failure {
                lock(&shared.status).state = VideoPreviewState::Failed(error);
            } else {
                {
                    let mut status = lock(&shared.status);
                    status.state = VideoPreviewState::Ended;
                    status.position_ms = shared.duration_ms;
                    status.next_frame = shared.total_frames;
                }
                if let Some(audio) = &shared.audio {
                    audio.pause();
                }
            }
            shared.dirty.store(true, Ordering::Release);
            (shared.waker)();
        })
        .map_err(|error| {
            if let Some(mut child) = child
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .take()
            {
                let _ = child.kill();
                let _ = child.wait();
            }
            format!("创建视频解码线程失败: {error}")
        })?;
    Ok(PlaybackSegment {
        stop,
        child,
        join: Some(join),
    })
}

fn frame_for_ms(duration_ms: u64, fps: f64, total_frames: u64, target_ms: u64) -> u64 {
    if total_frames == 0 || fps <= 0.0 {
        return 0;
    }
    let target_ms = target_ms.min(duration_ms);
    let frame = ((target_ms as f64 * fps) / 1000.0).floor() as u64;
    frame.min(total_frames.saturating_sub(1))
}

fn decode_frame_at(
    path: &Path,
    shared: &PreviewShared,
    frame: u64,
    decode_backend: DecodeBackend,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<Vec<u8>>, String> {
    let start_secs = frame as f64 / shared.fps.max(0.001);
    let filter = format!(
        "scale={}:{}:flags={SCALE_FLAGS}",
        shared.width, shared.height
    );
    let mut command = tool_command("ffmpeg");
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    if frame > 0 {
        command.arg("-ss").arg(format!("{start_secs:.6}"));
    }
    command.args(decode_backend.args());
    command
        .arg("-i")
        .arg(path)
        .args(["-map", &format!("0:{}", shared.stream_index)])
        .args(["-frames:v", "1", "-an", "-sn", "-dn", "-vf"])
        .arg(filter)
        .args(["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let Some(output) = run_cancellable(command, cancelled)? else {
        return Ok(None);
    };
    if !output.success {
        let detail: String = String::from_utf8_lossy(&output.stderr)
            .trim()
            .chars()
            .take(240)
            .collect();
        return Err(if detail.is_empty() {
            "定位视频帧失败：ffmpeg 异常退出".into()
        } else {
            format!("定位视频帧失败：{detail}")
        });
    }
    let expected = shared.width as usize * shared.height as usize * 4;
    if output.stdout.len() < expected {
        return Err(format!(
            "视频帧数据不完整：需要 {expected} 字节，实际 {} 字节",
            output.stdout.len()
        ));
    }
    let mut pixels = output.stdout;
    pixels.truncate(expected);
    Ok(Some(pixels))
}

struct DecodedFrameOutput {
    success: bool,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn run_cancellable(
    mut command: Command,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<DecodedFrameOutput>, String> {
    let mut child = command
        .spawn()
        .map_err(|error| format!("定位视频帧失败: {error}"))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "ffmpeg 没有提供视频输出管道".to_owned())?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| "ffmpeg 没有提供错误输出管道".to_owned())?;

    let result: Result<_, String> = std::thread::scope(|scope| {
        let stdout_reader = scope.spawn(move || {
            let mut bytes = Vec::new();
            stdout
                .read_to_end(&mut bytes)
                .map(|_| bytes)
                .map_err(|error| format!("读取视频帧失败: {error}"))
        });
        let stderr_reader = scope.spawn(move || {
            let mut bytes = Vec::new();
            stderr
                .read_to_end(&mut bytes)
                .map(|_| bytes)
                .map_err(|error| format!("读取视频错误输出失败: {error}"))
        });

        let mut was_cancelled = false;
        let status = loop {
            if cancelled() {
                was_cancelled = true;
                let _ = child.kill();
                break child
                    .wait()
                    .map_err(|error| format!("等待视频定位进程失败: {error}"));
            }
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => std::thread::sleep(Duration::from_millis(4)),
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(format!("等待视频定位进程失败: {error}"));
                }
            }
        };
        let stdout = stdout_reader
            .join()
            .map_err(|_| "视频输出读取线程异常退出".to_string())??;
        let stderr = stderr_reader
            .join()
            .map_err(|_| "视频错误输出读取线程异常退出".to_string())??;
        Ok((was_cancelled, status?, stdout, stderr))
    });
    let (was_cancelled, status, stdout, stderr) = result?;
    if was_cancelled {
        return Ok(None);
    }
    Ok(Some(DecodedFrameOutput {
        success: status.success(),
        stdout,
        stderr,
    }))
}

struct VideoProbe {
    width: u32,
    height: u32,
    duration_ms: u64,
    fps: f64,
    has_audio: bool,
    stream_index: u64,
}

fn probe_video(path: &Path) -> Result<VideoProbe, String> {
    let output = tool_command("ffprobe")
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_streams",
            "-show_format",
        ])
        .arg(path)
        .output()
        .map_err(|error| format!("未找到 ffprobe，无法预览视频: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "读取视频信息失败：{}",
            stderr.trim().chars().take(240).collect::<String>()
        ));
    }
    let value: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| format!("视频信息无效: {error}"))?;
    let streams = value["streams"].as_array().cloned().unwrap_or_default();
    let video = streams
        .iter()
        .find(|stream| {
            stream["codec_type"].as_str() == Some("video")
                && stream["disposition"]["attached_pic"].as_u64() != Some(1)
        })
        .or_else(|| {
            streams
                .iter()
                .find(|stream| stream["codec_type"].as_str() == Some("video"))
        })
        .ok_or_else(|| "视频文件里没有可播放的视频轨".to_owned())?;
    let mut width = video["width"].as_u64().unwrap_or(640).clamp(2, 8192) as u32;
    let mut height = video["height"].as_u64().unwrap_or(360).clamp(2, 8192) as u32;
    if matches!(rotation(video).rem_euclid(360), 90 | 270) {
        std::mem::swap(&mut width, &mut height);
    }
    let fps = parse_rate(&video["avg_frame_rate"])
        .or_else(|| parse_rate(&video["r_frame_rate"]))
        .filter(|fps| fps.is_finite() && *fps >= 1.0 && *fps <= 120.0)
        .unwrap_or(DEFAULT_FPS);
    let duration_secs = value["format"]["duration"]
        .as_str()
        .and_then(|value| value.parse::<f64>().ok())
        .or_else(|| {
            video["duration"]
                .as_str()
                .and_then(|value| value.parse().ok())
        })
        .filter(|duration| duration.is_finite() && *duration > 0.0)
        .ok_or_else(|| "视频缺少有效时长".to_owned())?;
    let has_audio = streams
        .iter()
        .any(|stream| stream["codec_type"].as_str() == Some("audio"));
    Ok(VideoProbe {
        width,
        height,
        duration_ms: (duration_secs * 1000.0).round().max(1.0) as u64,
        fps,
        has_audio,
        stream_index: video["index"].as_u64().unwrap_or(0),
    })
}

fn selected_decode_backend() -> DecodeBackend {
    *SELECTED_DECODE_BACKEND.get_or_init(|| {
        if std::env::var("SDW_VIDEO_HWACCEL").is_ok_and(|value| value.eq_ignore_ascii_case("off")) {
            return DecodeBackend::None;
        }
        let Some(output) = tool_command("ffmpeg")
            .args(["-hide_banner", "-hwaccels"])
            .output()
            .ok()
            .filter(|output| output.status.success())
        else {
            return DecodeBackend::None;
        };
        let available = String::from_utf8_lossy(&output.stdout);
        let sample = std::env::temp_dir().join(format!(
            "sdw-video-hwprobe-{}-{}.h264",
            std::process::id(),
            NEXT_TEMP_FILE.fetch_add(1, Ordering::Relaxed)
        ));
        let generated = tool_command("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostdin",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=320x180:r=24",
                "-frames:v",
                "1",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-f",
                "h264",
            ])
            .arg(&sample)
            .output()
            .is_ok_and(|output| output.status.success());
        if !generated {
            let _ = std::fs::remove_file(&sample);
            return DecodeBackend::None;
        }
        let selected = DecodeBackend::CANDIDATES
            .into_iter()
            .find(|backend| {
                available.lines().any(|line| line.trim() == backend.name())
                    && probe_decode_backend(&sample, *backend)
            })
            .unwrap_or(DecodeBackend::None);
        let _ = std::fs::remove_file(&sample);
        selected
    })
}

fn probe_decode_backend(sample: &Path, backend: DecodeBackend) -> bool {
    tool_command("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin"])
        .args(backend.args())
        .args(["-f", "h264", "-i"])
        .arg(sample)
        .args(["-frames:v", "1", "-f", "null", "-"])
        .output()
        .is_ok_and(|output| output.status.success())
}

fn decode_first_frame_with_fallback(
    path: &Path,
    stream_index: u64,
    width: u32,
    height: u32,
) -> Result<(Vec<u8>, DecodeBackend), String> {
    let preferred = selected_decode_backend();
    match decode_first_frame(path, stream_index, width, height, preferred) {
        Ok(frame) => Ok((frame, preferred)),
        Err(hardware_error) if preferred != DecodeBackend::None => {
            decode_first_frame(path, stream_index, width, height, DecodeBackend::None)
                .map(|frame| (frame, DecodeBackend::None))
                .map_err(|software_error| {
                    format!(
                        "{} 硬件解码失败：{hardware_error}；软件回退也失败：{software_error}",
                        preferred.name()
                    )
                })
        }
        Err(error) => Err(error),
    }
}

fn decode_first_frame(
    path: &Path,
    stream_index: u64,
    width: u32,
    height: u32,
    backend: DecodeBackend,
) -> Result<Vec<u8>, String> {
    let filter = format!("scale={width}:{height}:flags=lanczos");
    let output = tool_command("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin"])
        .args(backend.args())
        .arg("-i")
        .arg(path)
        .args(["-map", &format!("0:{stream_index}")])
        .args(["-frames:v", "1", "-an", "-sn", "-dn", "-vf"])
        .arg(filter)
        .args(["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
        .output()
        .map_err(|error| format!("未找到 ffmpeg，无法预览视频: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "视频首帧解码失败：{}",
            stderr.trim().chars().take(240).collect::<String>()
        ));
    }
    let expected = width as usize * height as usize * 4;
    if output.stdout.len() < expected {
        return Err("视频首帧数据不完整".into());
    }
    Ok(output.stdout[..expected].to_vec())
}

fn parse_rate(value: &Value) -> Option<f64> {
    let text = value.as_str()?;
    let rate = if let Some((numerator, denominator)) = text.split_once('/') {
        let numerator = numerator.parse::<f64>().ok()?;
        let denominator = denominator.parse::<f64>().ok()?;
        if denominator.abs() < f64::EPSILON {
            return None;
        }
        numerator / denominator
    } else {
        text.parse::<f64>().ok()?
    };
    (rate.is_finite() && rate > 0.0).then_some(rate)
}

fn rotation(video: &Value) -> i64 {
    video["side_data_list"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|item| item["rotation"].as_i64())
        .unwrap_or_else(|| {
            video["tags"]["rotate"]
                .as_str()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0)
        })
}

fn fit_preview_size(width: u32, height: u32) -> (u32, u32) {
    let scale = (MAX_PREVIEW_WIDTH as f64 / width.max(1) as f64)
        .min(MAX_PREVIEW_HEIGHT as f64 / height.max(1) as f64)
        .min(1.0);
    let scaled_width = ((width.max(1) as f64 * scale).round() as u32).max(2);
    let scaled_height = ((height.max(1) as f64 * scale).round() as u32).max(2);
    (scaled_width & !1, scaled_height & !1)
}

fn sanitize_extension(extension: &str) -> String {
    let ext = extension
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    if !ext.is_empty() && ext.len() <= 8 && ext.chars().all(|ch| ch.is_ascii_alphanumeric()) {
        ext
    } else {
        "mp4".into()
    }
}

fn tool_command(program: &str) -> Command {
    let executable = if cfg!(windows) {
        format!("{program}.exe")
    } else {
        program.to_owned()
    };
    if let Ok(current) = std::env::current_exe()
        && let Some(dir) = current.parent()
    {
        for candidate in [dir.join("bin").join(&executable), dir.join(&executable)] {
            if candidate.is_file() {
                return hidden_command(candidate);
            }
        }
    }
    hidden_command(program)
}

fn hidden_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let command = Command::new(program);
    #[cfg(windows)]
    let command = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut command = command;
        command.creation_flags(CREATE_NO_WINDOW);
        command
    };
    command
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn parses_rates_and_fits_preview_size() {
        assert_eq!(parse_rate(&Value::String("24/1".into())), Some(24.0));
        assert_eq!(
            parse_rate(&Value::String("30000/1001".into())),
            Some(30000.0 / 1001.0)
        );
        assert_eq!(fit_preview_size(1920, 1080), (960, 540));
        assert_eq!(fit_preview_size(640, 360), (640, 360));
    }

    #[test]
    fn decode_backends_prefer_cuda_with_software_fallback() {
        assert_eq!(DecodeBackend::CANDIDATES[0], DecodeBackend::Cuda);
        assert_eq!(DecodeBackend::Cuda.args(), ["-hwaccel", "cuda"]);
        assert_eq!(DecodeBackend::Qsv.args(), ["-hwaccel", "qsv"]);
        assert!(DecodeBackend::None.args().is_empty());
        assert_eq!(frame_for_ms(3_000, 30.0, 90, 1_500), 45);
        assert_eq!(frame_for_ms(3_000, 30.0, 90, 99_000), 89);
    }

    #[test]
    fn prepares_and_plays_video_frames() {
        if hidden_command("ffmpeg").arg("-version").output().is_err()
            || hidden_command("ffprobe").arg("-version").output().is_err()
        {
            return;
        }
        let root = std::env::temp_dir().join(format!(
            "sdw-video-preview-test-{}-{}",
            std::process::id(),
            NEXT_TEMP_FILE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("clip.mp4");
        let status = hidden_command("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=1.2:size=320x180:rate=24",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(&source)
            .status()
            .unwrap();
        assert!(status.success());
        let bytes = std::fs::read(&source).unwrap();
        let prepared = PreparedVideo::prepare(bytes, "mp4").unwrap();
        let preview = prepared.into_preview(Arc::new(|| {}), false);
        let first = preview.pixels().rgba();
        assert!(!first.is_empty());
        preview.play().unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if preview.state() == VideoPreviewState::Ended {
                break;
            }
            if preview.time_secs() > 0.2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        assert!(preview.is_playing() || preview.state() == VideoPreviewState::Ended);
        assert!(preview.time_secs() > 0.0);
        preview.pause();
        assert_eq!(preview.state(), VideoPreviewState::Paused);
        let paused_at = preview.time_secs();
        preview.play().unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if preview.state() == VideoPreviewState::Ended || preview.time_secs() > paused_at + 0.15
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        assert!(preview.time_secs() > paused_at);
        preview.seek_ms(300).unwrap();
        assert_eq!(preview.state(), VideoPreviewState::Paused);
        assert!(
            (preview.time_secs() - 0.3).abs() < 0.1,
            "seek should land near 0.3s, got {}",
            preview.time_secs()
        );
        let frame_at_300 = preview.pixels().rgba();
        preview.scrub_ms(800).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut frame_at_800 = preview.pixels().rgba();
        while Instant::now() < deadline && frame_at_800 == frame_at_300 {
            std::thread::sleep(Duration::from_millis(20));
            frame_at_800 = preview.pixels().rgba();
        }
        assert!(
            frame_at_300 != frame_at_800,
            "拖动播放头后预览画面像素必须随目标时间变化：state={:?}, time={}",
            preview.state(),
            preview.time_secs()
        );
        preview.seek_ms(800).unwrap();
        assert_eq!(preview.state(), VideoPreviewState::Paused);
        assert!(
            (preview.time_secs() - 0.8).abs() < 0.1,
            "seek should land near 0.8s, got {}",
            preview.time_secs()
        );
        if preview.is_playing() {
            preview.pause();
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn seek_queue_keeps_only_the_latest_frame_request() {
        let queue = SeekQueue::default();
        queue.request(100);
        queue.request(900);
        let request = queue.take().unwrap();
        assert_eq!(request.target_ms, 900);
        assert!(queue.is_current(request.generation));
        queue.cancel();
        assert!(!queue.is_current(request.generation));
        queue.stop();
        assert!(queue.take().is_none());
    }

    #[test]
    fn cancelled_decode_terminates_promptly() {
        if hidden_command("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        let set_cancelled = cancelled.clone();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            set_cancelled.store(true, Ordering::Release);
        });
        let mut command = hidden_command("ffmpeg");
        command.args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-re",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x180:rate=24:duration=10",
            "-f",
            "null",
            "-",
        ]);
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let started = Instant::now();
        let result = run_cancellable(command, &|| cancelled.load(Ordering::Acquire));
        canceller.join().unwrap();
        assert!(result.unwrap().is_none());
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "cancelled decoder took {:?}",
            started.elapsed()
        );
    }
}
