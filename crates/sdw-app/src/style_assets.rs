//! 风格参考包（参考帧/样片）的安装状态与文件定位。
//!
//! 只读：下载由 `sdw-adapters` 执行；这里不放网络/SQL。

use std::path::{Component, Path, PathBuf};

use crate::prompt::{merge_negative_terms, visual_text_guard_terms};
use crate::styles::{StyleAssetPack, StyleAssetsConfig, StyleCard};

pub const INSTALL_MARKER: &str = ".installed";
pub const GENERATED_DIR: &str = "generated";
const GENERATED_FRAME_NAMES: [&str; 3] = ["frame-01.jpg", "frame-01.png", "frame-01.webp"];

/// 参考包根目录：`$SDW_STYLE_ASSETS` 或 `$SDW_HOME/style-assets`。
pub fn root(home: &Path) -> PathBuf {
    std::env::var("SDW_STYLE_ASSETS")
        .map(PathBuf::from)
        .unwrap_or_else(|_| home.join("style-assets"))
}

pub fn pack_dir(home: &Path, pack: &StyleAssetPack) -> PathBuf {
    root(home).join(pack.install_dir.trim())
}

pub fn installed(home: &Path, pack: &StyleAssetPack) -> bool {
    pack_dir(home, pack).join(INSTALL_MARKER).is_file()
}

pub fn ready(home: &Path, pack: &StyleAssetPack) -> bool {
    installed(home, pack) || pack_dir(home, pack).is_dir()
}

/// 火山引擎为风格卡生成的真实参考图（优先于下载包里的首帧）。
pub fn generated_frame_path(home: &Path, style_id: &str) -> Option<PathBuf> {
    let dir = generated_style_dir(home, style_id).ok()?;
    GENERATED_FRAME_NAMES
        .into_iter()
        .map(|name| dir.join(name))
        .find(|path| path.is_file())
}

/// 把真实生成的参考图原子写入 `$SDW_HOME/style-assets/generated/<style_id>/`。
pub fn save_generated_frame(
    home: &Path,
    style_id: &str,
    mime: &str,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    if bytes.is_empty() {
        return Err("生成的风格参考图为空".into());
    }
    let ext = match mime.trim().to_ascii_lowercase().as_str() {
        "image/jpeg" | "image/jpg" => "jpg",
        "image/png" => "png",
        "image/webp" => "webp",
        other => return Err(format!("不支持的风格参考图类型: {other}")),
    };
    let dir = generated_style_dir(home, style_id)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let target = dir.join(format!("frame-01.{ext}"));
    let temp = dir.join(format!(".frame-01-{}.part", uuid::Uuid::new_v4()));
    let backup = dir.join(format!(".frame-01-backup-{}.part", uuid::Uuid::new_v4()));
    std::fs::write(&temp, bytes).map_err(|e| format!("{}: {e}", temp.display()))?;
    if target.exists() {
        let _ = std::fs::remove_file(&backup);
        if let Err(error) = std::fs::rename(&target, &backup) {
            let _ = std::fs::remove_file(&temp);
            return Err(format!("{}: {error}", target.display()));
        }
    }
    if let Err(error) = std::fs::rename(&temp, &target) {
        let _ = std::fs::remove_file(&temp);
        if backup.exists() {
            let _ = std::fs::rename(&backup, &target);
        }
        return Err(format!("{}: {error}", target.display()));
    }
    let _ = std::fs::remove_file(&backup);
    for name in GENERATED_FRAME_NAMES {
        let old = dir.join(name);
        if old != target {
            let _ = std::fs::remove_file(old);
        }
    }
    Ok(target)
}

/// 某张风格卡的首张参考帧：用户生成优先，其次参考包，最后回退随包内置图。
pub fn frame_path(config: &StyleAssetsConfig, home: &Path, style: &StyleCard) -> Option<PathBuf> {
    if let Some(path) = generated_frame_path(home, &style.id) {
        return Some(path);
    }
    if let Some(rel) = safe_rel(Path::new(style.ref_dir.trim())) {
        for pack in &config.packs {
            let style_dir = pack_dir(home, pack).join(&rel);
            if !style_dir.is_dir() {
                continue;
            }
            let preferred = style_dir.join("frame-01.jpg");
            if preferred.is_file() {
                return Some(preferred);
            }
            if let Ok(read_dir) = std::fs::read_dir(&style_dir) {
                let mut entries: Vec<PathBuf> = read_dir
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|path| path.is_file() && is_image(path))
                    .collect();
                entries.sort();
                if let Some(first) = entries.into_iter().next() {
                    return Some(first);
                }
            }
        }
    }
    crate::builtin_assets::style_frame_path(&style.id)
}

/// 参考包里的图片数量（状态展示用）。
pub fn image_count(home: &Path, pack: &StyleAssetPack) -> usize {
    let dir = pack_dir(home, pack);
    let mut count = 0;
    let mut stack = vec![dir];
    while let Some(current) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if is_image(&path) {
                count += 1;
            }
        }
    }
    count
}

pub fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "jpg" | "jpeg" | "png" | "webp"
            )
        })
        .unwrap_or(false)
}

pub fn mime_for(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        _ => "image/jpeg",
    }
}

/// 火山引擎 Seedream 的风格参考图尺寸：只有竖屏用途的卡走 9:16，其余统一 16:9。
pub fn frame_size(style: &StyleCard) -> &'static str {
    let has_landscape = style.aspect.iter().any(|value| value.trim() == "16:9");
    let has_portrait = style.aspect.iter().any(|value| value.trim() == "9:16");
    if has_portrait && !has_landscape {
        "1152x2048"
    } else {
        "2048x1152"
    }
}

/// 风格参考帧的正向提示词。
///
/// 实测里把“不要文字/不要相机/不要水彩”这类否定句写进正向描述会触发反效果
/// （模型反而把被否定的对象画出来），所以正向只描述目标画面，禁止项放到 negative
/// 由具体模型的调用方式投递（独立 negative 字段，或没有该字段时由 `frame_prompt` 内联）。
pub fn frame_positive_prompt(style: &StyleCard) -> String {
    let base = if style.image_prompt.trim().is_empty() {
        style.video_prompt.trim()
    } else {
        style.image_prompt.trim()
    };
    let orientation = if frame_size(style) == "1152x2048" {
        "竖向 9:16"
    } else {
        "横向 16:9"
    };
    format!(
        "{base}\n{orientation}完整构图，主体与背景层次清晰，色彩统一，材质明确，画面干净完整，适合作为风格参考图。"
    )
}

/// 风格参考帧的负向词：角色卡/工程卡负面之外，自动补上通用视觉文字守卫。
pub fn frame_negative_prompt(style: &StyleCard) -> String {
    merge_negative_terms(style.negative.trim(), visual_text_guard_terms(true))
}

/// 旧接口/无独立 negative 字段的渠道（如火山方舟 Seedream）使用的完整提示词：
/// 正向描述 + “避免：...”内联负向段。支持独立 negative 字段的渠道应分别发送
/// `frame_positive_prompt` 与 `frame_negative_prompt`，不要把负向词塞进正向。
pub fn frame_prompt(style: &StyleCard) -> String {
    let positive = frame_positive_prompt(style);
    let negative = frame_negative_prompt(style);
    if negative.is_empty() {
        positive
    } else {
        format!("{positive}\n避免：{negative}")
    }
}

fn generated_style_dir(home: &Path, style_id: &str) -> Result<PathBuf, String> {
    let id = style_id.trim();
    if id.is_empty()
        || id == "."
        || id == ".."
        || !id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
    {
        return Err(format!("风格 id 不能用于参考图目录: {style_id}"));
    }
    Ok(root(home).join(GENERATED_DIR).join(id))
}

fn safe_rel(raw: &Path) -> Option<PathBuf> {
    if raw.as_os_str().is_empty() {
        return None;
    }
    let mut out = PathBuf::new();
    for component in raw.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::styles::StyleCatalog;
    use sha2::{Digest, Sha256};

    fn catalog() -> StyleCatalog {
        StyleCatalog::from_yaml(crate::styles::EMBEDDED_STYLES).unwrap()
    }

    #[test]
    fn embedded_styles_have_assets_pack_and_ref_dirs() {
        let catalog = catalog();
        let pack = catalog.pack("drawai-style-frames").unwrap();
        assert!(pack.url.starts_with("https://"));
        assert_eq!(pack.sha256.len(), 64);
        assert!(catalog
            .styles()
            .iter()
            .any(|style| !style.ref_dir.trim().is_empty()));
    }

    #[test]
    fn frame_lookup_prefers_installed_pack_then_bundled_and_rejects_escape() {
        let catalog = catalog();
        let home = std::env::temp_dir().join(format!("sdw-style-{}", uuid::Uuid::new_v4()));
        let pack = catalog.pack("drawai-style-frames").unwrap();
        let style = catalog.get("flat-vector").unwrap();
        assert!(frame_path(catalog.assets(), &home, style)
            .is_some_and(|path| path.ends_with("style-frames/flat-vector.jpg")));

        let dir = pack_dir(&home, pack).join(&style.ref_dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("frame-01.jpg"), b"jpg").unwrap();
        assert_eq!(
            frame_path(catalog.assets(), &home, style),
            Some(dir.join("frame-01.jpg"))
        );
        assert_eq!(image_count(&home, pack), 1);

        let mut evil = style.clone();
        evil.id = "custom-escape".into();
        evil.ref_dir = "../etc".into();
        assert!(frame_path(catalog.assets(), &home, &evil).is_none());
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn generated_frame_takes_precedence_and_prompt_avoids_text() {
        let catalog = catalog();
        let home = std::env::temp_dir().join(format!("sdw-style-{}", uuid::Uuid::new_v4()));
        let style = catalog.get("rain-night").unwrap();
        let path = save_generated_frame(&home, &style.id, "image/jpeg", b"ark-jpg").unwrap();
        assert_eq!(path.file_name().unwrap(), "frame-01.jpg");
        assert_eq!(frame_path(catalog.assets(), &home, style), Some(path));
        assert_eq!(frame_size(style), "1152x2048");
        let positive = frame_positive_prompt(style);
        assert!(positive.contains("竖向 9:16"));
        assert!(!positive.contains("不要生成可读文字"));
        let negative = frame_negative_prompt(style);
        assert!(negative.contains("可读文字"));
        assert!(negative.contains("伪文字"));
        assert!(negative.contains("UI 控件"));
        assert!(negative.contains("分镜边框"));
        let prompt = frame_prompt(style);
        assert!(prompt.contains("竖向 9:16"));
        assert!(prompt.contains("避免："));
        assert!(prompt.contains("可读文字"));
        assert!(save_generated_frame(&home, "../escape", "image/jpeg", b"x").is_err());
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn every_embedded_style_card_has_a_real_reference_frame() {
        let catalog = catalog();
        let home =
            std::env::temp_dir().join(format!("sdw-style-frames-empty-{}", uuid::Uuid::new_v4()));
        let styles = catalog.styles();
        let workers = std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1)
            .clamp(1, 8);
        let chunk_size = styles.len().div_ceil(workers);
        let checked: Vec<(String, Vec<u8>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = styles
                .chunks(chunk_size)
                .map(|chunk| {
                    let assets = catalog.assets();
                    let home = home.clone();
                    scope.spawn(move || {
                        chunk
                            .iter()
                            .map(|style| {
                                let path = frame_path(assets, &home, style).unwrap_or_else(|| {
                                    panic!("风格卡 {} 缺少真实参考帧", style.id)
                                });
                                let bytes = std::fs::read(&path).unwrap_or_else(|error| {
                                    panic!("读取 {} 失败: {error}", path.display())
                                });
                                let image =
                                    image::load_from_memory(&bytes).unwrap_or_else(|error| {
                                        panic!("{} 不是可解码图片: {error}", path.display())
                                    });
                                assert!(
                                    image.width() >= 256 && image.height() >= 256,
                                    "{} 分辨率过小: {}x{}",
                                    path.display(),
                                    image.width(),
                                    image.height()
                                );
                                (style.id.clone(), Sha256::digest(&bytes).to_vec())
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .flat_map(|handle| handle.join().expect("图片校验线程不能崩溃"))
                .collect()
        });
        let mut hashes = std::collections::HashSet::new();
        for (style_id, digest) in checked {
            assert!(
                hashes.insert(digest),
                "风格卡 {style_id} 与另一张卡复用了同一张图片"
            );
        }
    }
}
