//! 风格参考包（参考帧/样片）的安装状态与文件定位。
//!
//! 只读：下载由 `sdw-adapters` 执行；这里不放网络/SQL。

use std::path::{Component, Path, PathBuf};

use crate::styles::{StyleAssetPack, StyleAssetsConfig, StyleCard};

pub const INSTALL_MARKER: &str = ".installed";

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

/// 某张风格卡的首张参考帧（只读；没装参考包就返回 `None`）。
pub fn frame_path(config: &StyleAssetsConfig, home: &Path, style: &StyleCard) -> Option<PathBuf> {
    let rel = safe_rel(Path::new(style.ref_dir.trim()))?;
    for pack in &config.packs {
        let style_dir = pack_dir(home, pack).join(&rel);
        if !style_dir.is_dir() {
            continue;
        }
        let preferred = style_dir.join("frame-01.jpg");
        if preferred.is_file() {
            return Some(preferred);
        }
        let mut entries: Vec<PathBuf> = std::fs::read_dir(&style_dir)
            .ok()?
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_file() && is_image(path))
            .collect();
        entries.sort();
        if let Some(first) = entries.into_iter().next() {
            return Some(first);
        }
    }
    None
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
    fn frame_lookup_needs_installed_pack_and_rejects_escape() {
        let catalog = catalog();
        let home = std::env::temp_dir().join(format!("sdw-style-{}", uuid::Uuid::new_v4()));
        let pack = catalog.pack("drawai-style-frames").unwrap();
        let style = catalog.get("flat-vector").unwrap();
        assert!(frame_path(catalog.assets(), &home, style).is_none());

        let dir = pack_dir(&home, pack).join(&style.ref_dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("frame-01.jpg"), b"jpg").unwrap();
        assert_eq!(
            frame_path(catalog.assets(), &home, style),
            Some(dir.join("frame-01.jpg"))
        );
        assert_eq!(image_count(&home, pack), 1);

        let mut evil = style.clone();
        evil.ref_dir = "../etc".into();
        assert!(frame_path(catalog.assets(), &home, &evil).is_none());
        std::fs::remove_dir_all(home).ok();
    }
}
