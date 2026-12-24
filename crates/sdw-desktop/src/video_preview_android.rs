//! Android 视频预览：使用 Rune 的 MediaCodec 播放器直接绘制原生视频表面。

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rune::native_surface::{ByteFrame, ColorInfo, Format};
use rune::{Pixels, Player, PlayerState, Waker};

static NEXT_TEMP_FILE: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoPreviewState {
    Ready,
    Playing,
    Paused,
    Ended,
    Failed(String),
}

pub struct PreparedVideo {
    path: Option<PathBuf>,
    duration_ms: u64,
    has_audio: bool,
}

impl PreparedVideo {
    pub fn prepare(bytes: Vec<u8>, extension: &str) -> Result<Self, String> {
        if bytes.is_empty() {
            return Err("视频文件为空".into());
        }
        let ext = sanitize_extension(extension);
        let dir = preview_temp_dir().join("sdw-video-preview");
        std::fs::create_dir_all(&dir).map_err(|error| format!("创建视频临时目录失败: {error}"))?;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0);
        let sequence = NEXT_TEMP_FILE.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("{}-{stamp}-{sequence}.{ext}", std::process::id()));
        std::fs::write(&path, bytes).map_err(|error| format!("写入视频临时文件失败: {error}"))?;
        let info = match rune::probe_media(path.as_path()) {
            Ok(info) => info,
            Err(error) => {
                let _ = std::fs::remove_file(&path);
                return Err(error);
            }
        };
        if info.natural_size.is_none() {
            let _ = std::fs::remove_file(&path);
            return Err("视频没有可显示的画面".into());
        }
        let duration_ms = info
            .duration
            .filter(|duration| duration.is_finite() && *duration > 0.0)
            .map(|duration| (duration * 1000.0).round().max(1.0) as u64)
            .unwrap_or(1);
        Ok(Self {
            path: Some(path),
            duration_ms,
            has_audio: info.has_sound,
        })
    }

    pub fn into_preview(mut self, waker: Waker, with_audio: bool) -> VideoPreview {
        let path = self.path.take();
        let player = path.clone().map(|path| {
            let player = Player::file(path);
            player.set_muted(!(with_audio && self.has_audio));
            player.preload();
            // Give the mounted native surface a frame immediately so Rune can start
            // `SurfaceRenderer` compilation and its first draw while MediaCodec is still
            // decoding. The transparent 1x1 frame is replaced by the first decoded frame.
            let _ = player.surface().push_bytes(
                ByteFrame::new(
                    1,
                    1,
                    Format::Bgra,
                    ColorInfo::default(),
                    [vec![0, 0, 0, 0], Vec::new()],
                ),
                0,
            );
            player
        });
        let dirty = Arc::new(AtomicBool::new(false));
        if let Some(player) = &player {
            let dirty = Arc::clone(&dirty);
            player.set_waker(Arc::new(move || {
                dirty.store(true, Ordering::Release);
                waker();
            }));
        }
        VideoPreview {
            path,
            player,
            pixels: Pixels::from_rgba(1, 1, vec![0, 0, 0, 0]),
            dirty,
            last_ms: AtomicU64::new(0),
            last_state: AtomicU64::new(0),
            duration_ms: self.duration_ms,
            has_audio: self.has_audio,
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
    path: Option<PathBuf>,
    player: Option<Player>,
    pixels: Pixels,
    dirty: Arc<AtomicBool>,
    last_ms: AtomicU64,
    last_state: AtomicU64,
    duration_ms: u64,
    has_audio: bool,
}

impl VideoPreview {
    pub fn pixels(&self) -> &Pixels {
        &self.pixels
    }

    pub fn player(&self) -> Option<&Player> {
        self.player.as_ref()
    }

    pub fn state(&self) -> VideoPreviewState {
        let Some(player) = &self.player else {
            return VideoPreviewState::Failed("视频临时文件不存在".into());
        };
        match player.state() {
            PlayerState::Loading | PlayerState::Ready => VideoPreviewState::Ready,
            PlayerState::Playing => VideoPreviewState::Playing,
            PlayerState::Ended => VideoPreviewState::Ended,
            PlayerState::Failed(error) => VideoPreviewState::Failed(error),
            _ => VideoPreviewState::Ready,
        }
    }

    pub fn is_playing(&self) -> bool {
        self.player.as_ref().is_some_and(Player::is_playing)
    }

    pub fn is_failed(&self) -> bool {
        matches!(self.state(), VideoPreviewState::Failed(_))
    }

    pub fn duration_secs(&self) -> f64 {
        self.player
            .as_ref()
            .and_then(Player::duration)
            .filter(|duration| duration.is_finite() && *duration >= 0.0)
            .unwrap_or(self.duration_ms as f64 / 1000.0)
    }

    pub fn time_secs(&self) -> f64 {
        self.player
            .as_ref()
            .map(Player::time)
            .unwrap_or(0.0)
            .clamp(0.0, self.duration_secs())
    }

    pub fn muted(&self) -> bool {
        self.player.as_ref().is_none_or(Player::muted)
    }

    pub fn has_audio(&self) -> bool {
        self.has_audio
    }

    pub fn toggle_muted(&self) {
        if let Some(player) = &self.player {
            player.set_muted(!player.muted());
            self.mark_dirty();
        }
    }

    pub fn seek_ms(&self, target_ms: u64) -> Result<(), String> {
        let player = self
            .player
            .as_ref()
            .ok_or_else(|| "视频临时文件不存在".to_string())?;
        let target = target_ms.min(self.duration_ms) as f64 / 1000.0;
        player.pause();
        player.seek(target);
        self.mark_dirty();
        Ok(())
    }

    pub fn scrub_ms(&self, target_ms: u64) -> Result<(), String> {
        let player = self
            .player
            .as_ref()
            .ok_or_else(|| "视频临时文件不存在".to_string())?;
        let target = target_ms.min(self.duration_ms) as f64 / 1000.0;
        player.pause();
        // Timeline scrubbing must show the frame under the playhead. `seek_fast` lands on the
        // previous keyframe, which resets short clips to 0s when they only have one keyframe.
        player.seek(target);
        self.mark_dirty();
        Ok(())
    }

    pub fn play(&self) -> Result<(), String> {
        if let VideoPreviewState::Failed(error) = self.state() {
            return Err(error);
        }
        let player = self
            .player
            .as_ref()
            .ok_or_else(|| "视频临时文件不存在".to_string())?;
        if matches!(player.state(), PlayerState::Ended)
            || player.time() >= (self.duration_secs() - 0.01).max(0.0)
        {
            player.seek(0.0);
        }
        player.play();
        self.mark_dirty();
        Ok(())
    }

    pub fn pause(&self) {
        if let Some(player) = &self.player {
            player.pause();
            self.mark_dirty();
        }
    }

    pub fn toggle(&self) {
        if self.is_playing() {
            self.pause();
        } else {
            let _ = self.play();
        }
    }

    pub fn take_dirty(&self) -> bool {
        let state = state_code(&self.state());
        let position_ms = (self.time_secs() * 1000.0).round() as u64;
        let woke = self.dirty.swap(false, Ordering::AcqRel);
        let state_changed = self.last_state.swap(state, Ordering::AcqRel) != state;
        let position_changed = self.last_ms.swap(position_ms, Ordering::AcqRel) != position_ms;
        woke || state_changed || position_changed
    }

    fn mark_dirty(&self) {
        self.dirty.store(true, Ordering::Release);
    }
}

impl Drop for VideoPreview {
    fn drop(&mut self) {
        if let Some(player) = &self.player {
            player.pause();
        }
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn state_code(state: &VideoPreviewState) -> u64 {
    match state {
        VideoPreviewState::Ready => 1,
        VideoPreviewState::Playing => 2,
        VideoPreviewState::Paused => 3,
        VideoPreviewState::Ended => 4,
        VideoPreviewState::Failed(_) => 5,
    }
}

fn preview_temp_dir() -> PathBuf {
    rune::android::cache_dir().unwrap_or_else(std::env::temp_dir)
}

fn sanitize_extension(extension: &str) -> String {
    let ext: String = extension
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .take(12)
        .collect();
    if ext.is_empty() { "mp4".into() } else { ext }
}
