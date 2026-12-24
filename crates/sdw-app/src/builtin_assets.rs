//! 随包内置真实图片定位。
//!
//! 风格参考帧与内置角色缩略图来自真实模型生成；这里只解析受信任的
//! `config/library/<kind>/<id>.<ext>` 文件，不接受路径分隔符或 `..`。

use std::path::{Path, PathBuf};

const IMAGE_EXTENSIONS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];

/// 新增风格优先复用语义最接近的随包真实参考帧，避免卡片出现空白占位。
/// 这些文件本身都是模型生成的真实栅格图；用户仍可在风格卡里绑定工程缩略图
/// 或由模型重新生成专属参考帧。
const STYLE_FRAME_ALIASES: &[(&str, &str)] = &[
    ("film-35mm", "film-grain"),
    ("film-japanese-healing", "warm-memory"),
    ("film-commercial-product", "aurora-glass"),
    ("film-documentary", "warm-memory"),
    ("film-photoreal-cg", "ink-cinema"),
    ("film-hk-90s", "neon-cyber"),
    ("film-warm-fade", "warm-memory"),
    ("film-monochrome", "ink-cinema"),
    ("film-tilt-shift", "isometric"),
    ("film-found-footage", "rain-night"),
    ("film-vlog-fisheye", "rain-night"),
    ("film-action-cam", "rain-night"),
    ("chinese-blue-green", "ink-wash"),
    ("chinese-dunhuang", "ink-cinema"),
    ("chinese-xianxia", "ink-cinema"),
    ("chinese-gongbi", "ink-wash"),
    ("chinese-period-court", "ink-cinema"),
    ("chinese-guochao-3d", "sticker-explainer"),
    ("chinese-shadow-puppet", "collage"),
    ("chinese-ukiyoe", "ink-wash"),
    ("chinese-gold-manuscript", "ink-cinema"),
    ("anime-ghibli", "cel-boil"),
    ("anime-shinkai", "warm-memory"),
    ("anime-cel", "cel-boil"),
    ("anime-thick-paint", "cel-boil"),
    ("anime-shoujo-shonen", "cel-boil"),
    ("anime-showa", "film-grain"),
    ("anime-dark-beauty", "neon-cyber"),
    ("anime-pixar-disney", "sticker-explainer"),
    ("anime-3d-to-2d", "cel-boil"),
    ("anime-western", "sticker-explainer"),
    ("anime-chibi", "sticker-explainer"),
    ("anime-comic-panel", "pixel-art"),
    ("anime-motion-comic", "cel-boil"),
    ("scifi-vaporwave-y2k", "synthwave"),
    ("scifi-steampunk", "hud-fui"),
    ("scifi-wasteland", "film-grain"),
    ("scifi-solarpunk", "aurora-glass"),
    ("scifi-hard-industrial", "hud-fui"),
    ("scifi-tech-noir", "rain-night"),
    ("scifi-win95-terminal", "hud-fui"),
    ("painting-watercolor", "ink-wash"),
    ("painting-colored-pencil", "line-art"),
    ("painting-oil-impasto", "collage"),
    ("painting-pastel", "warm-memory"),
    ("painting-whiteboard", "line-art"),
    ("painting-night-lightpaint", "neon-cyber"),
    ("painting-tarot-zine", "collage"),
    ("painting-psychedelic", "synthwave"),
    ("painting-glass-deco", "bauhaus"),
    ("painting-ebru-type", "liquid"),
    ("craft-clay", "sticker-explainer"),
    ("craft-designer-toy", "isometric"),
    ("craft-felt-origami", "collage"),
    ("craft-lowpoly-voxel", "isometric"),
    ("craft-miniature-tokusatsu", "pixel-art"),
    ("retro-newspaper", "collage"),
    ("retro-printmaking", "line-art"),
    ("retro-halftone", "pixel-art"),
    ("retro-vhs", "film-grain"),
    ("retro-crt-vector", "hud-fui"),
    ("retro-lightleak", "film-grain"),
    ("graphic-wabi-sabi", "ink-wash"),
    ("graphic-memphis", "bauhaus"),
    ("graphic-brutalist", "flat-vector"),
    ("graphic-swiss", "bauhaus"),
    ("graphic-infographic", "flat-vector"),
    ("graphic-transit", "flat-vector"),
    ("graphic-blueprint", "line-art"),
    ("graphic-meme", "sticker-explainer"),
    ("experimental-mixed-media", "collage"),
    ("experimental-dreamcore", "aurora-glass"),
    ("experimental-glitch", "neon-cyber"),
    ("experimental-cctv-dv", "rain-night"),
    ("experimental-soft-focus", "warm-memory"),
    ("experimental-game-cg", "hud-fui"),
];

pub fn style_frame_path(style_id: &str) -> Option<PathBuf> {
    image_path("style-frames", style_id).or_else(|| {
        STYLE_FRAME_ALIASES
            .iter()
            .find_map(|(alias, source)| (*alias == style_id).then_some(*source))
            .and_then(|source| image_path("style-frames", source))
    })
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
        assert!(style_frame_path("flat-vector").is_some());
        assert!(style_frame_path("film-35mm").is_some());
        assert!(style_frame_path("experimental-game-cg").is_some());
        assert!(character_thumbnail_path("01900000-0000-7000-8000-000000000201").is_some());
        assert!(style_frame_path("../escape").is_none());
        assert!(character_thumbnail_path("unknown-card").is_none());
    }
}
