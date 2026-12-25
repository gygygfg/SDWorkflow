//! 风格卡目录：配置驱动的只读目录，把「整片视觉语言」变成可注入的提示词文本。
//!
//! 目录里只有文本和色值；参考帧/样片包不迁移到 v2。风格卡不做用户编辑，
//! 编辑自由文本仍走提示词编译的 `style` 字段。

use std::path::Path;

use serde::{Deserialize, Serialize};

use sdw_domain::ids::{AssetId, ProjectId};
use sdw_domain::library::ResourceScope;

pub const EMBEDDED_STYLES: &str = include_str!("../../../config/styles.yaml");
pub const MAX_STYLE_MODEL_ORDER: usize = 16;

const IMAGE_MODEL_FLASH: &str = "ark:doubao-seedream-5-0-flash-260915";
const IMAGE_MODEL_PRO: &str = "ark:doubao-seedream-5-0-pro-260628";
const IMAGE_MODEL_55: &str = "ark:doubao-seedream-5-5-261028";
const IMAGE_MODEL_40: &str = "ark:doubao-seedream-4-0-20260415";
const VIDEO_MODEL_25: &str = "ark:doubao-seedance-2-5-260628";
const VIDEO_MODEL_STD: &str = "ark:doubao-seedance-2-0-260128";
const VIDEO_MODEL_FAST: &str = "ark:doubao-seedance-2-0-fast-260128";
const VIDEO_MODEL_H3: &str = "minimax:MiniMax-H3";
const VIDEO_MODEL_HAILUO_FAST: &str = "minimax:MiniMax-Hailuo-2.3-Fast";

/// 风格家族。用于界面归类、提示词预设与图片模型的自动路由。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StyleFamily {
    #[serde(rename = "film")]
    Film,
    #[serde(rename = "chinese")]
    Chinese,
    #[serde(rename = "anime")]
    Anime,
    #[serde(rename = "sci_fi")]
    SciFi,
    #[serde(rename = "painting")]
    Painting,
    #[serde(rename = "craft_3d")]
    Craft3d,
    #[serde(rename = "retro_print")]
    RetroPrint,
    #[serde(rename = "graphic")]
    Graphic,
    #[serde(rename = "experimental")]
    Experimental,
}

impl StyleFamily {
    pub const ALL: [StyleFamily; 9] = [
        Self::Film,
        Self::Chinese,
        Self::Anime,
        Self::SciFi,
        Self::Painting,
        Self::Craft3d,
        Self::RetroPrint,
        Self::Graphic,
        Self::Experimental,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::Film => "film",
            Self::Chinese => "chinese",
            Self::Anime => "anime",
            Self::SciFi => "sci_fi",
            Self::Painting => "painting",
            Self::Craft3d => "craft_3d",
            Self::RetroPrint => "retro_print",
            Self::Graphic => "graphic",
            Self::Experimental => "experimental",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Film => "写实影像",
            Self::Chinese => "国风传统",
            Self::Anime => "二次元动漫",
            Self::SciFi => "科幻潮流未来",
            Self::Painting => "手绘绘画艺术",
            Self::Craft3d => "立体手工定格",
            Self::RetroPrint => "印刷复古介质",
            Self::Graphic => "极简图形信息",
            Self::Experimental => "混合实验先锋",
        }
    }

    /// 该家族的默认生图模型次序；风格卡可覆盖并重新排序。
    pub fn default_image_models(self) -> Vec<String> {
        let order = match self {
            Self::Film | Self::SciFi => [
                IMAGE_MODEL_PRO,
                IMAGE_MODEL_55,
                IMAGE_MODEL_FLASH,
                IMAGE_MODEL_40,
            ],
            Self::Anime => [
                IMAGE_MODEL_55,
                IMAGE_MODEL_PRO,
                IMAGE_MODEL_40,
                IMAGE_MODEL_FLASH,
            ],
            Self::Chinese
            | Self::Painting
            | Self::Craft3d
            | Self::RetroPrint
            | Self::Experimental => [
                IMAGE_MODEL_55,
                IMAGE_MODEL_PRO,
                IMAGE_MODEL_FLASH,
                IMAGE_MODEL_40,
            ],
            Self::Graphic => [
                IMAGE_MODEL_FLASH,
                IMAGE_MODEL_55,
                IMAGE_MODEL_PRO,
                IMAGE_MODEL_40,
            ],
        };
        order.into_iter().map(str::to_string).collect()
    }

    /// 该家族的默认生视频模型次序；风格卡可覆盖并重新排序。
    pub fn default_video_models(self) -> Vec<String> {
        let order = match self {
            Self::Film | Self::Chinese | Self::SciFi | Self::Painting | Self::Craft3d => [
                VIDEO_MODEL_25,
                VIDEO_MODEL_STD,
                VIDEO_MODEL_H3,
                VIDEO_MODEL_FAST,
                VIDEO_MODEL_HAILUO_FAST,
            ],
            Self::Anime | Self::RetroPrint | Self::Experimental => [
                VIDEO_MODEL_STD,
                VIDEO_MODEL_25,
                VIDEO_MODEL_H3,
                VIDEO_MODEL_FAST,
                VIDEO_MODEL_HAILUO_FAST,
            ],
            Self::Graphic => [
                VIDEO_MODEL_FAST,
                VIDEO_MODEL_HAILUO_FAST,
                VIDEO_MODEL_STD,
                VIDEO_MODEL_H3,
                VIDEO_MODEL_25,
            ],
        };
        order.into_iter().map(str::to_string).collect()
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let normalized = raw.trim().to_ascii_lowercase().replace(['-', ' '], "_");
        match normalized.as_str() {
            "film" | "写实影像" | "写实影像类" => Some(Self::Film),
            "chinese" | "国风" | "国风传统" | "国风传统类" => Some(Self::Chinese),
            "anime" | "动漫" | "二次元" | "二次元动漫" | "二次元动漫类" => {
                Some(Self::Anime)
            }
            "sci_fi" | "scifi" | "科幻" | "科幻潮流未来" | "科幻潮流未来类" => {
                Some(Self::SciFi)
            }
            "painting" | "art" | "手绘" | "绘画" | "手绘绘画艺术" | "手绘绘画艺术类" => {
                Some(Self::Painting)
            }
            "craft_3d" | "craft3d" | "craft" | "手工" | "立体手工定格" | "立体手工定格类" => {
                Some(Self::Craft3d)
            }
            "retro_print"
            | "print"
            | "retro"
            | "印刷"
            | "复古"
            | "印刷复古介质"
            | "印刷复古介质类" => Some(Self::RetroPrint),
            "graphic"
            | "minimal"
            | "极简"
            | "图形"
            | "信息"
            | "极简图形信息"
            | "极简图形信息类" => Some(Self::Graphic),
            "experimental"
            | "mixed"
            | "实验"
            | "混合"
            | "先锋"
            | "混合实验先锋"
            | "混合实验先锋类" => Some(Self::Experimental),
            _ => None,
        }
    }

    /// 读取风格卡的有效家族；`mg` / `drama` 等旧值按关键词归类，不迁移旧库。
    pub fn from_card(card: &StyleCard) -> Self {
        let raw = card.family.trim().to_ascii_lowercase();
        if let Some(family) = Self::parse(&raw) {
            return family;
        }
        if let Some(family) = infer_style_family(card) {
            return family;
        }
        if raw == "drama" {
            Self::Film
        } else {
            Self::Graphic
        }
    }
}

/// 风格标签只做内部检索元数据，由提示词确定性派生，不能由用户/Agent 手工维护。
pub fn derive_style_tags(card: &StyleCard) -> Vec<String> {
    const RULES: &[(&str, &[&str])] = &[
        (
            "style.render:flat",
            &["扁平", "矢量", "纯色块", "flat", "vector"],
        ),
        (
            "style.render:photo",
            &["写实", "照片", "摄影", "photoreal", "realistic"],
        ),
        ("style.render:cinema", &["电影", "cinematic", "film look"]),
        ("style.render:3d", &["3d", "三维", "等轴", "isometric"]),
        (
            "style.render:illustration",
            &["插画", "illustration", "手绘", "水彩"],
        ),
        (
            "style.render:anime",
            &["动漫", "anime", "卡通", "cel-shaded"],
        ),
        ("style.lighting:neon", &["霓虹", "neon", "赛博", "cyber"]),
        (
            "style.lighting:dramatic",
            &["逆光", "硬光", "高对比", "dramatic", "rim light"],
        ),
        (
            "style.lighting:soft",
            &["柔光", "漫射", "soft light", "diffuse"],
        ),
        (
            "style.mood:dark",
            &["暗", "冷峻", "阴郁", "悬疑", "dark", "noir"],
        ),
        ("style.mood:warm", &["暖色", "温馨", "warm", "golden hour"]),
        (
            "style.mood:playful",
            &["弹跳", "活泼", "俏皮", "playful", "bouncy"],
        ),
        (
            "style.mood:elegant",
            &["留白", "极简", "优雅", "elegant", "minimal"],
        ),
        ("style.texture:grain", &["颗粒", "grain", "film grain"]),
        ("style.texture:paper", &["纸面", "纸张", "paper"]),
        ("style.texture:clay", &["陶土", "黏土", "clay"]),
        (
            "style.texture:wet",
            &["湿润", "积水", "雨夜", "wet reflection"],
        ),
        (
            "style.motion:bounce",
            &["弹跳", "回弹", "挤压", "bounce", "squash"],
        ),
        ("style.motion:grow", &["生长", "长出", "grow", "build"]),
        (
            "style.motion:fast",
            &["快切", "快速", "快节奏", "fast cut", "quick cut"],
        ),
        (
            "style.motion:slow",
            &["缓慢", "长镜头", "慢推", "slow", "drift"],
        ),
        (
            "style.palette:pastel",
            &["粉彩", "浅色", "pastel", "soft palette"],
        ),
        (
            "style.palette:bold",
            &["高对比", "高饱和", "鲜明", "bold", "vivid", "high contrast"],
        ),
        (
            "style.palette:cool",
            &["冷蓝", "青色", "蓝紫", "cool", "cyan"],
        ),
        (
            "style.palette:warm",
            &["暖色", "橙红", "琥珀", "warm", "amber"],
        ),
    ];

    let prompt =
        format!("{}\n{}", card.image_prompt.trim(), card.video_prompt.trim()).to_lowercase();
    let negative = card.negative.trim().to_lowercase();
    let mut tags = Vec::new();
    for (tag, needles) in RULES {
        if needles.iter().any(|needle| prompt.contains(needle)) {
            tags.push((*tag).to_string());
        }
    }
    if ["文字", "字幕", "水印", "text", "watermark"]
        .iter()
        .any(|needle| negative.contains(needle) && !prompt.contains(needle))
    {
        tags.push("style.text:avoid".into());
    }
    tags.truncate(16);
    tags
}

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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleFonts {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub mono: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleMotion {
    #[serde(default)]
    pub bpm: u32,
    #[serde(default)]
    pub cut_frames: u32,
    #[serde(default)]
    pub easing: String,
    #[serde(default)]
    pub camera: String,
    #[serde(default)]
    pub transition: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleCard {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub en: String,
    /// 高频爆款；界面用 ★ 标记并排在同家族前面。
    #[serde(default)]
    pub hot: bool,
    /// 9 个视觉家族之一；旧版 `mg` / `drama` 仍可读取并自动映射。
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
    #[serde(default)]
    pub fonts: StyleFonts,
    #[serde(default)]
    pub motion: StyleMotion,
    #[serde(default)]
    pub scope: ResourceScope,
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    /// 参考帧包里的风格目录（如 `01-flat-vector`）；空表示没有参考帧。
    #[serde(default)]
    pub ref_dir: String,
    /// 卡片展示用的当前工程真实图片素材。
    #[serde(default)]
    pub thumbnail_asset_id: Option<AssetId>,
    /// 生图模型次序，格式为 `provider:model`；空表示使用家族默认。
    #[serde(default)]
    pub image_model_order: Vec<String>,
    /// 生视频模型次序，格式为 `provider:model`；空表示使用家族默认。
    #[serde(default)]
    pub video_model_order: Vec<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

fn infer_style_family(card: &StyleCard) -> Option<StyleFamily> {
    let text = format!(
        "{} {} {} {} {} {} {} {}",
        card.id,
        card.name,
        card.en,
        card.tags.join(" "),
        card.summary,
        card.texture,
        card.image_prompt,
        card.video_prompt,
    )
    .to_ascii_lowercase();
    let has_any = |keys: &[&str]| keys.iter().any(|key| text.contains(*key));

    if has_any(&[
        "水墨",
        "国风",
        "工笔",
        "青绿",
        "敦煌",
        "仙侠",
        "古风",
        "国潮",
        "皮影",
        "剪纸",
        "浮世绘",
        "宣纸",
        "新中式",
        "壁画",
        "古建筑",
        "千里江山",
    ]) {
        return Some(StyleFamily::Chinese);
    }
    if has_any(&[
        "动漫",
        "二次元",
        "吉卜力",
        "新海诚",
        "赛璐璐",
        "漫画",
        "像素",
        "q版",
        "漫剧",
        "anime",
        "manga",
        "pixel",
    ]) {
        return Some(StyleFamily::Anime);
    }
    if has_any(&[
        "黏土",
        "粘土",
        "定格",
        "等轴",
        "盲盒",
        "毛毡",
        "纸模",
        "折纸",
        "微缩",
        "特摄",
        "手办",
        "模型",
        "isometric",
        "clay",
        "voxel",
        "3d",
    ]) {
        return Some(StyleFamily::Craft3d);
    }
    if has_any(&[
        "赛博",
        "科幻",
        "蒸汽波",
        "蒸汽朋克",
        "废土",
        "太阳朋克",
        "机甲",
        "星舰",
        "未来",
        "玻璃拟态",
        "win95",
        "荧光终端",
        "hud",
        "synthwave",
        "vaporwave",
        "cyberpunk",
        "sci-fi",
        "scifi",
    ]) {
        return Some(StyleFamily::SciFi);
    }
    if has_any(&[
        "复古印刷",
        "老报纸",
        "印刷",
        "版画",
        "孔版",
        "木刻",
        "铜版",
        "半调",
        "波普圆点",
        "vhs",
        "vcr",
        "crt",
        "胶片漏光",
        "拼贴",
        "剪报",
        "杂志",
        "retro",
        "print",
    ]) {
        return Some(StyleFamily::RetroPrint);
    }
    if has_any(&[
        "实验",
        "超现实",
        "梦核",
        "液态",
        "流动",
        "故障",
        "glitch",
        "混合媒介",
        "先锋",
        "生成艺术",
        "湿拓",
        "光绘",
        "热成像",
        "迷幻",
        "宇宙",
    ]) {
        return Some(StyleFamily::Experimental);
    }
    if has_any(&[
        "水彩",
        "油画",
        "彩铅",
        "粉彩",
        "手绘",
        "厚涂",
        "线稿",
        "一笔画",
        "白板",
        "黑板",
        "餐巾纸",
        "涂鸦",
        "watercolor",
        "oil painting",
        "drawing",
    ]) {
        return Some(StyleFamily::Painting);
    }
    if has_any(&[
        "扁平",
        "矢量",
        "极简",
        "几何",
        "孟菲斯",
        "粗野",
        "瑞士",
        "排版",
        "信息图",
        "数据叙事",
        "地铁线路",
        "象形",
        "蓝图",
        "贴纸",
        "花字",
        "flat",
        "vector",
        "minimal",
        "graphic",
        "infographic",
        "bauhaus",
    ]) {
        return Some(StyleFamily::Graphic);
    }
    if has_any(&[
        "写实",
        "电影",
        "纪实",
        "纪录片",
        "胶片",
        "35mm",
        "港风",
        "黑白",
        "移轴",
        "伪纪录",
        "运动相机",
        "vlog",
        "实拍",
        "雨夜",
        "暖调",
        "冷调",
        "photo",
        "cinematic",
        "film",
    ]) {
        return Some(StyleFamily::Film);
    }
    None
}

pub fn normalize_style_model_order(items: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    items
        .into_iter()
        .map(|item| item.trim().to_string())
        .filter(|item| !item.is_empty() && item.chars().count() <= 200)
        .filter(|item| seen.insert(item.to_ascii_lowercase()))
        .take(MAX_STYLE_MODEL_ORDER)
        .collect()
}

/// 规范化风格卡模型次序；空列表补当前家族默认值。
pub fn fill_style_model_orders(card: &mut StyleCard) {
    let family = StyleFamily::from_card(card);
    card.image_model_order =
        normalize_style_model_order(std::mem::take(&mut card.image_model_order));
    card.video_model_order =
        normalize_style_model_order(std::mem::take(&mut card.video_model_order));
    if card.image_model_order.is_empty() {
        card.image_model_order = family.default_image_models();
    }
    if card.video_model_order.is_empty() {
        card.video_model_order = family.default_video_models();
    }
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
        let now = sdw_domain::time::now_ms();
        for mut card in file.styles {
            card.id = card.id.trim().to_string();
            card.scope = ResourceScope::Global;
            card.project_id = None;
            card.created_at = now;
            card.updated_at = now;
            fill_style_model_orders(&mut card);
            validate_style_card(&card)?;
            card.tags = derive_style_tags(&card);
            if !seen.insert(card.id.clone()) {
                return Err(format!("风格 id 重复: {}", card.id));
            }
            styles.push(card);
        }
        styles.sort_by_key(|card| {
            let family = StyleFamily::from_card(card);
            let rank = StyleFamily::ALL
                .iter()
                .position(|candidate| *candidate == family)
                .unwrap_or(usize::MAX);
            (rank, !card.hot)
        });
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

/// 校验单张风格卡（内置与用户自定义共用）。
pub fn validate_style_card(card: &StyleCard) -> Result<(), String> {
    let id = card.id.trim();
    if id.is_empty() {
        return Err("风格 id 不能为空".into());
    }
    if !id
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
    {
        return Err(format!(
            "风格 {id} 的 id 只能包含字母数字、点、下划线和短横线"
        ));
    }
    if card.name.trim().is_empty() {
        return Err(format!("风格 {id} 缺少 name"));
    }
    if card.name.chars().count() > 80 {
        return Err(format!("风格 {id} 的 name 最多 80 字"));
    }
    if card.image_prompt.trim().is_empty() && card.video_prompt.trim().is_empty() {
        return Err(format!("风格 {id} 没有提示词"));
    }
    if card.image_prompt.chars().count() > 8000 || card.video_prompt.chars().count() > 8000 {
        return Err(format!("风格 {id} 的提示词过长"));
    }
    if card.image_model_order.len() > MAX_STYLE_MODEL_ORDER
        || card.video_model_order.len() > MAX_STYLE_MODEL_ORDER
    {
        return Err(format!(
            "风格 {id} 的模型次序最多 {MAX_STYLE_MODEL_ORDER} 项"
        ));
    }
    if card
        .image_model_order
        .iter()
        .chain(&card.video_model_order)
        .any(|item| item.trim().is_empty() || item.chars().count() > 200)
    {
        return Err(format!("风格 {id} 的模型次序包含空值或过长模型名"));
    }
    for (label, color) in palette_colors(&card.palette) {
        if !color.trim().is_empty() && !is_hex_color(color) {
            return Err(format!("风格 {id} 的 {label} 不是 #rrggbb: {color}"));
        }
    }
    card.scope
        .validate_project(card.project_id)
        .map_err(|error| error.to_string())?;
    if card.scope == ResourceScope::Global && card.thumbnail_asset_id.is_some() {
        return Err("全局风格卡不能绑定工程素材".into());
    }
    Ok(())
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
        assert!(catalog.styles().len() >= 90);
        let flat = catalog.get("flat-vector").unwrap();
        assert_eq!(flat.family, "graphic");
        assert_eq!(StyleFamily::from_card(flat), StyleFamily::Graphic);
        assert!(flat.hot);
        assert_eq!(flat.fonts.title, "Fredoka");
        assert_eq!(flat.motion.bpm, 120);
        assert_eq!(flat.scope, ResourceScope::Global);
        assert!(!flat.image_prompt.trim().is_empty());
        assert_eq!(
            flat.image_model_order.first().map(String::as_str),
            Some(IMAGE_MODEL_FLASH)
        );
        assert!(!flat.video_model_order.is_empty());
        let ink = catalog.get("ink-cinema").unwrap();
        assert_eq!(ink.family, "chinese");
        assert_eq!(StyleFamily::from_card(ink), StyleFamily::Chinese);
        assert!(catalog
            .styles()
            .iter()
            .all(|style| !style.id.trim().is_empty()));
        for family in StyleFamily::ALL {
            assert!(
                catalog
                    .styles()
                    .iter()
                    .any(|style| StyleFamily::from_card(style) == family),
                "内置风格库缺少家族 {}",
                family.code()
            );
            let mut saw_cold = false;
            for style in catalog
                .styles()
                .iter()
                .filter(|style| StyleFamily::from_card(style) == family)
            {
                if !style.hot {
                    saw_cold = true;
                }
                assert!(
                    !saw_cold || !style.hot,
                    "家族 {} 的爆款没有排在普通样式前面",
                    family.code()
                );
            }
        }
    }

    #[test]
    fn legacy_families_and_prompt_keywords_map_to_nine_families() {
        let legacy_drama = StyleCard {
            id: "legacy-drama".into(),
            family: "drama".into(),
            image_prompt: "雨夜霓虹写实电影画面".into(),
            ..StyleCard::default()
        };
        assert_eq!(StyleFamily::from_card(&legacy_drama), StyleFamily::Film);

        let legacy_mg = StyleCard {
            id: "legacy-mg".into(),
            family: "mg".into(),
            image_prompt: "黏土定格动画，手工模型质感".into(),
            ..StyleCard::default()
        };
        assert_eq!(StyleFamily::from_card(&legacy_mg), StyleFamily::Craft3d);

        let unspecified = StyleCard {
            id: "unknown".into(),
            ..StyleCard::default()
        };
        assert_eq!(StyleFamily::from_card(&unspecified), StyleFamily::Graphic);
    }

    #[test]
    fn style_model_orders_are_trimmed_deduped_and_defaulted() {
        let mut card = StyleCard {
            id: "order-test".into(),
            family: "film".into(),
            image_model_order: vec![
                " ark:doubao-seedream-5-0-pro-260628 ".into(),
                "ARK:doubao-seedream-5-0-pro-260628".into(),
                "".into(),
                "minimax:custom-image".into(),
            ],
            ..StyleCard::default()
        };
        fill_style_model_orders(&mut card);
        assert_eq!(
            card.image_model_order,
            vec!["ark:doubao-seedream-5-0-pro-260628", "minimax:custom-image"]
        );
        assert_eq!(
            card.video_model_order.first().map(String::as_str),
            Some(VIDEO_MODEL_25)
        );
    }

    #[test]
    fn tags_are_derived_from_prompts_deterministically() {
        let mut card = StyleCard {
            id: "auto-tag".into(),
            name: "自动标签".into(),
            image_prompt: "冷蓝霓虹，湿润积水的电影感写实画面".into(),
            negative: "不要文字、水印".into(),
            tags: vec!["user-supplied".into()],
            ..StyleCard::default()
        };
        card.tags = derive_style_tags(&card);
        assert_eq!(
            card.tags,
            vec![
                "style.render:photo",
                "style.render:cinema",
                "style.lighting:neon",
                "style.texture:wet",
                "style.palette:cool",
                "style.text:avoid",
            ]
        );
        assert!(!card.tags.iter().any(|tag| tag == "user-supplied"));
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
