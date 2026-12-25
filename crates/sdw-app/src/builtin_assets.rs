//! 随包内置真实图片定位。
//!
//! 风格参考帧与内置角色缩略图来自真实模型生成；这里只解析受信任的
//! `config/library/<kind>/<id>.<ext>` 文件，不接受路径分隔符或 `..`。

use std::path::{Path, PathBuf};

const IMAGE_EXTENSIONS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];

pub fn style_frame_path(style_id: &str) -> Option<PathBuf> {
    image_path("style-frames", style_id)
}

pub fn character_thumbnail_path(character_id: &str) -> Option<PathBuf> {
    image_path("character-thumbnails", character_id)
}

fn image_path(kind: &str, id: &str) -> Option<PathBuf> {
    if !safe_id(id) {
        return None;
    }
    let dir = library_root()?.join(kind);
    IMAGE_EXTENSIONS
        .into_iter()
        .map(|ext| dir.join(format!("{id}.{ext}")))
        .find(|path| path.is_file())
}

fn library_root() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("SDW_CONFIG_DEFAULTS") {
        if let Some(config_dir) = PathBuf::from(path).parent() {
            let library = config_dir.join("library");
            if library.is_dir() {
                return Some(library);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let library = dir.join("config").join("library");
            if library.is_dir() {
                return Some(library);
            }
        }
    }
    let library = std::env::current_dir().ok()?.join("config").join("library");
    if library.is_dir() {
        return Some(library);
    }
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("config")
        .join("library");
    source.is_dir().then_some(source)
}

fn safe_id(id: &str) -> bool {
    let id = id.trim();
    !id.is_empty()
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_real_images_resolve_for_builtin_cards() {
        let catalog =
            crate::styles::StyleCatalog::from_yaml(crate::styles::EMBEDDED_STYLES).unwrap();
        for style in catalog.styles() {
            assert!(
                style_frame_path(&style.id).is_some(),
                "风格卡 {} 缺少独立随包参考图",
                style.id
            );
        }
        assert!(style_frame_path("flat-vector").is_some());
        assert!(style_frame_path("film-35mm").is_some());
        assert!(style_frame_path("experimental-game-cg").is_some());
        assert!(character_thumbnail_path("01900000-0000-7000-8000-000000000201").is_some());
        assert!(style_frame_path("../escape").is_none());
        assert!(character_thumbnail_path("unknown-card").is_none());
    }
}
