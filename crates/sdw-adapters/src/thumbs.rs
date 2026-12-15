//! 本地缩略图缓存：按素材哈希 + 宽度缓存 JPEG。
//!
//! 缩略图只用于界面列表；原始文件仍走 `/assets/:id/file`。

use std::path::{Path, PathBuf};

use image::GenericImageView;
use sdw_app::ports::{ThumbError, Thumbnail, Thumbnailer};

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

        let image = image::load_from_memory(bytes)
            .map_err(|e| ThumbError::Unsupported(format!("无法解析图片: {e}")))?;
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
}
