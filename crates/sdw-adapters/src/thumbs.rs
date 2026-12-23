//! 本地缩略图缓存：按素材哈希 + 宽度缓存 JPEG。
//!
//! 缩略图只用于界面列表；原始文件仍走 `/assets/:id/file`。

use std::path::{Path, PathBuf};

use image::GenericImageView;
use sdw_app::ports::{ThumbError, Thumbnail, Thumbnailer};

use crate::hidden_command;

pub struct ThumbnailCache {
    root: PathBuf,
}

impl ThumbnailCache {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn cache_path(&self, hash: &str, width: u32) -> PathBuf {
        self.root.join("thumbs").join(format!("{hash}-{width}.jpg"))
    }

    fn video_frame(&self, bytes: &[u8], width: u32) -> Result<Vec<u8>, ThumbError> {
        let temp_dir = self.root.join("thumbs").join(".tmp");
        std::fs::create_dir_all(&temp_dir)
            .map_err(|e| ThumbError::Io(format!("{}: {e}", temp_dir.display())))?;
        let input = temp_dir.join(format!(
            "{}-{}.video",
            std::process::id(),
            uuid::Uuid::now_v7()
        ));
        std::fs::write(&input, bytes)
            .map_err(|e| ThumbError::Io(format!("{}: {e}", input.display())))?;
        let filter = format!("scale={width}:-2");
        let output = hidden_command("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-i"])
            .arg(&input)
            .args([
                "-frames:v",
                "1",
                "-vf",
                &filter,
                "-f",
                "image2pipe",
                "-vcodec",
                "mjpeg",
                "pipe:1",
            ])
            .output();
        let _ = std::fs::remove_file(&input);
        match output {
            Ok(output) if output.status.success() && !output.stdout.is_empty() => Ok(output.stdout),
            Ok(output) => {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let detail: String = stderr.trim().chars().take(240).collect();
                Err(ThumbError::Unsupported(if detail.is_empty() {
                    "无法解析图片或视频".into()
                } else {
                    format!("无法生成视频缩略图：{detail}")
                }))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(
                ThumbError::Unsupported("未找到 ffmpeg，无法生成视频缩略图".into()),
            ),
            Err(error) => Err(ThumbError::Io(format!("ffmpeg 启动失败: {error}"))),
        }
    }
}

impl Thumbnailer for ThumbnailCache {
    fn thumb(&self, hash: &str, bytes: &[u8], width: u32) -> Result<Thumbnail, ThumbError> {
        if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(ThumbError::Io("素材哈希不合法".into()));
        }
        let width = width.clamp(16, 1024);
        let path = self.cache_path(hash, width);
        if let Ok(cached) = std::fs::read(&path) {
            return Ok(Thumbnail {
                bytes: cached,
                mime: "image/jpeg",
            });
        }

        let out = match image::load_from_memory(bytes) {
            Ok(image) => {
                let (w, h) = image.dimensions();
                if w == 0 || h == 0 {
                    return Err(ThumbError::Unsupported("图片尺寸为 0".into()));
                }
                let resized = if w > width {
                    image.thumbnail(width, u32::MAX).to_rgb8()
                } else {
                    image.to_rgb8()
                };
                let mut out = Vec::new();
                let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80);
                encoder
                    .encode_image(&resized)
                    .map_err(|e| ThumbError::Io(format!("缩略图编码失败: {e}")))?;
                out
            }
            Err(_) => self.video_frame(bytes, width)?,
        };

        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| ThumbError::Io(format!("{}: {e}", parent.display())))?;
        }
        std::fs::write(&path, &out)
            .map_err(|e| ThumbError::Io(format!("{}: {e}", path.display())))?;

        Ok(Thumbnail {
            bytes: out,
            mime: "image/jpeg",
        })
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn temp_root() -> PathBuf {
        std::env::temp_dir().join(format!("sdw-thumb-test-{}", uuid::Uuid::new_v4()))
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([255, 0, 0, 255]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn creates_resized_jpeg_and_caches_it() {
        let root = temp_root();
        let cache = ThumbnailCache::new(&root);
        let hash = "a".repeat(64);
        let bytes = png(32, 16);

        let thumb = cache.thumb(&hash, &bytes, 16).unwrap();
        assert_eq!(thumb.mime, "image/jpeg");
        let decoded = image::load_from_memory(&thumb.bytes).unwrap();
        assert_eq!(decoded.dimensions(), (16, 8));
        assert!(cache.cache_path(&hash, 16).exists());

        let second = cache.thumb(&hash, &bytes, 16).unwrap();
        assert_eq!(second.bytes, thumb.bytes);

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_non_image_and_bad_hash() {
        let root = temp_root();
        let cache = ThumbnailCache::new(&root);
        assert!(matches!(
            cache
                .thumb(&"a".repeat(64), b"not an image", 64)
                .unwrap_err(),
            ThumbError::Unsupported(_)
        ));
        assert!(cache.thumb("short", b"x", 64).is_err());
    }

    #[test]
    fn creates_video_thumbnail_frame_and_caches_it() {
        if hidden_command("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let root = temp_root();
        let cache = ThumbnailCache::new(&root);
        let dir = root.join("clips");
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("clip.mp4");
        let status = hidden_command("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=1:size=320x180:rate=10",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(&clip)
            .status()
            .unwrap();
        assert!(status.success(), "ffmpeg 应能生成测试视频");

        let bytes = std::fs::read(&clip).unwrap();
        let hash = "b".repeat(64);
        let thumb = cache.thumb(&hash, &bytes, 160).unwrap();
        assert_eq!(thumb.mime, "image/jpeg");
        let decoded = image::load_from_memory(&thumb.bytes).unwrap();
        assert_eq!(decoded.width(), 160);
        assert!(decoded.height() > 0);
        assert!(cache.cache_path(&hash, 160).exists());

        let second = cache.thumb(&hash, &bytes, 160).unwrap();
        assert_eq!(second.bytes, thumb.bytes);
        std::fs::remove_dir_all(root).unwrap();
    }
}
