//! 视频预览后端。
//!
//! 桌面端使用 ffmpeg 解码到 `Pixels`；Android 端使用 Rune 自带的 MediaCodec
//! `Player` 直接输出原生视频表面，避免依赖 Android 上不存在的外部命令。

#[cfg(target_os = "android")]
#[path = "video_preview_android.rs"]
mod android;
#[cfg(not(target_os = "android"))]
#[path = "video_preview_desktop.rs"]
mod desktop;

#[cfg(target_os = "android")]
pub use android::{PreparedVideo, VideoPreview, VideoPreviewState};
#[cfg(not(target_os = "android"))]
pub use desktop::{PreparedVideo, VideoPreview, VideoPreviewState};
