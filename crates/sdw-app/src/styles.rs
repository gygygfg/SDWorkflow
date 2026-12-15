//! 风格卡目录：配置驱动的只读目录，把「整片视觉语言」变成可注入的提示词文本。
//!
//! 目录里只有文本和色值；参考帧/样片包不迁移到 v2。风格卡不做用户编辑，
//! 编辑自由文本仍走提示词编译的 `style` 字段。

use std::path::Path;

use serde::{Deserialize, Serialize};

pub const EMBEDDED_STYLES: &str = include_str!("../../../config/styles.yaml");

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StylePalette {
    #[serde(default)]
    pub bg: String,
    #[serde(default)]
    pub ink: String,
    #[serde(default)]
    pub accent: String,
    #[serde(default)]
    pub extra: Vec<String>,
    #[serde(default)]
    pub grade: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleSource {
    #[serde(default)]
    pub repo: String,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleCard {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub en: String,
    /// mg = 整片动效；drama = 影视/短剧
    #[serde(default)]
    pub family: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub use_for: Vec<String>,
    #[serde(default)]
    pub aspect: Vec<String>,
    #[serde(default)]
    pub palette: StylePalette,
    #[serde(default)]
    pub texture: String,
    #[serde(default)]
    pub text_policy: String,
    #[serde(default)]
    pub image_prompt: String,
    #[serde(default)]
    pub video_prompt: String,
    #[serde(default)]
    pub negative: String,
    #[serde(default)]
    pub checks: Vec<String>,
    #[serde(default)]
    pub source: StyleSource,
    /// 参考帧包里的风格目录（如 `01-flat-vector`）；空表示没有参考帧。
    #[serde(default)]
    pub ref_dir: String,
}

/// 参考帧/样片包描述（来自 `styles.yaml` 的 `assets.packs`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleAssetPack {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub mirror: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub install_dir: String,
    #[serde(default)]
    pub includes: Vec<String>,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleAssetsConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub packs: Vec<StyleAssetPack>,
}

#[derive(Debug, Clone, Deserialize)]
struct StylesFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    styles: Vec<StyleCard>,
    #[serde(default)]
    assets: StyleAssetsConfig,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleCatalog {
    styles: Vec<StyleCard>,
    assets: StyleAssetsConfig,
}

impl StyleCatalog {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("读取风格库 {} 失败: {e}", path.display()))?;
        Self::from_yaml(&text)
    }

    pub fn from_yaml(text: &str) -> Result<Self, String> {
        let file: StylesFile =
            serde_yaml::from_str(text).map_err(|e| format!("风格库 YAML 解析失败: {e}"))?;
        if file.version != 0 && file.version != 1 {
            return Err(format!("不支持的风格库 version {}", file.version));
        }
        let mut seen = std::collections::BTreeSet::new();
        let mut styles = Vec::with_capacity(file.styles.len());
        for mut card in file.styles {
            card.id = card.id.trim().to_string();
            if card.id.is_empty() {
                return Err("风格 id 不能为空".into());
            }
            if !seen.insert(card.id.clone()) {
                return Err(format!("风格 id 重复: {}", card.id));
            }
            if card.name.trim().is_empty() {
                return Err(format!("风格 {} 缺少 name", card.id));
            }
            if card.image_prompt.trim().is_empty() && card.video_prompt.trim().is_empty() {
                return Err(format!("风格 {} 没有提示词", card.id));
            }
            for (label, color) in palette_colors(&card.palette) {
                if !color.trim().is_empty() && !is_hex_color(color) {
                    return Err(format!("风格 {} 的 {label} 不是 #rrggbb: {color}", card.id));
                }
            }
            styles.push(card);
        }
        if styles.is_empty() {
            return Err("风格库为空".into());
        }
        let mut pack_ids = std::collections::BTreeSet::new();
        let mut packs = Vec::with_capacity(file.assets.packs.len());
        for mut pack in file.assets.packs {
            pack.id = pack.id.trim().to_string();
            if pack.id.is_empty() {
                return Err("参考包 id 不能为空".into());
            }
            if !pack_ids.insert(pack.id.clone()) {
                return Err(format!("参考包 id 重复: {}", pack.id));
            }
            if !pack.sha256.trim().is_empty()
                && (pack.sha256.len() != 64
                    || !pack.sha256.chars().all(|ch| ch.is_ascii_hexdigit()))
            {
                return Err(format!("参考包 {} 的 sha256 不是 64 位 hex", pack.id));
            }
            if pack.format.is_empty() {
                pack.format = "zip".into();
            }
            if !matches!(pack.format.as_str(), "zip" | "tar.gz" | "tgz" | "tar") {
                return Err(format!("参考包 {} 的格式不支持: {}", pack.id, pack.format));
            }
            if !safe_single_dir(&pack.install_dir) {
                return Err(format!("参考包 {} 的 install_dir 不合法", pack.id));
            }
            packs.push(pack);
        }
        let assets = StyleAssetsConfig {
            enabled: file.assets.enabled,
            packs,
        };
        Ok(Self { styles, assets })
    }

    pub fn styles(&self) -> &[StyleCard] {
        &self.styles
    }

    pub fn get(&self, id: &str) -> Option<&StyleCard> {
        self.styles.iter().find(|style| style.id == id)
    }

    pub fn assets(&self) -> &StyleAssetsConfig {
        &self.assets
    }

    pub fn pack(&self, id: &str) -> Option<&StyleAssetPack> {
        self.assets.packs.iter().find(|pack| pack.id == id)
    }
}

/// `install_dir` 只允许一层目录名（字母数字/`-`/`_`/`.`），不能是 `..`。
fn safe_single_dir(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty()
        && value != "."
        && value != ".."
        && !value.contains('/')
        && !value.contains('\\')
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
}

fn palette_colors(palette: &StylePalette) -> Vec<(&'static str, &str)> {
    let mut out = vec![
        ("palette.bg", palette.bg.as_str()),
        ("palette.ink", palette.ink.as_str()),
        ("palette.accent", palette.accent.as_str()),
    ];
    for color in &palette.extra {
        out.push(("palette.extra", color.as_str()));
    }
    for color in &palette.grade {
        out.push(("palette.grade", color.as_str()));
    }
    out
}

fn is_hex_color(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_catalog_is_valid_and_has_styles() {
        let catalog = StyleCatalog::from_yaml(EMBEDDED_STYLES).unwrap();
        assert!(catalog.styles().len() >= 10);
        let flat = catalog.get("flat-vector").unwrap();
        assert_eq!(flat.family, "mg");
        assert!(!flat.image_prompt.trim().is_empty());
        let ink = catalog.get("ink-cinema").unwrap();
        assert_eq!(ink.family, "drama");
        assert!(catalog
            .styles()
            .iter()
            .all(|style| !style.id.trim().is_empty()));
    }

    #[test]
    fn rejects_duplicates_bad_hex_and_missing_prompts() {
        let dup = r#"
version: 1
styles:
  - id: a
    name: A
    image_prompt: x
  - id: a
    name: B
    image_prompt: y
"#;
        assert!(StyleCatalog::from_yaml(dup).unwrap_err().contains("重复"));

        let bad_hex = r#"
version: 1
styles:
  - id: a
    name: A
    image_prompt: x
    palette: { bg: "red" }
"#;
        assert!(StyleCatalog::from_yaml(bad_hex)
            .unwrap_err()
            .contains("#rrggbb"));

        let no_prompt = r#"
version: 1
styles:
  - id: a
    name: A
"#;
        assert!(StyleCatalog::from_yaml(no_prompt)
            .unwrap_err()
            .contains("没有提示词"));
    }
}
