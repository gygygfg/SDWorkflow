//! Adobe 工程文件在应用层的公共类型。
//!
//! 二进制/压缩格式的解析放在 `sdw-adapters::adobe`，这里只描述应用层
//! 需要的文档结构，避免应用层依赖具体文件格式。

/// 支持的 Adobe 工程文件格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdobeFormat {
    /// Photoshop 文档（.psd）
    Psd,
    /// Animate 工程（.fla / .xfl）
    Fla,
    /// Premiere Pro 工程（.prproj，只读导入）
    Prproj,
}

impl AdobeFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Psd => "psd",
            Self::Fla => "fla",
            Self::Prproj => "prproj",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Psd => "Photoshop",
            Self::Fla => "Animate",
            Self::Prproj => "Premiere Pro",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Psd => "psd",
            Self::Fla => "fla",
            Self::Prproj => "prproj",
        }
    }
}

/// PSD 里的一个像素图层。
///
/// `rgba` 是图层自身矩形内的非预乘 RGBA8，长度 = width * height * 4。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsdLayer {
    pub name: String,
    pub visible: bool,
    pub opacity: u8,
    /// PSD 混合模式键（`norm` / `mul ` / `scrn` …），未识别时退回 `norm`。
    pub blend: String,
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl PsdLayer {
    pub fn byte_len(&self) -> usize {
        self.rgba.len()
    }
}

/// 解析后的 PSD 文档（只保留可栅格化的像素图层）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsdDocument {
    pub width: u32,
    pub height: u32,
    /// 自底向上排列，和 Photoshop 图层面板顺序一致。
    pub layers: Vec<PsdLayer>,
    pub warnings: Vec<String>,
}

/// XFL（.fla 解包后的 DOMDocument）里的位图资源。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XflBitmap {
    /// 库内名称，例如 `LIBRARY/media/bitmap1.png`。
    pub name: String,
    pub bytes: Vec<u8>,
    pub mime: String,
}

/// XFL 时间轴上的一个位图实例（按图层放在某一帧）。
#[derive(Debug, Clone, PartialEq)]
pub struct XflClip {
    pub layer: usize,
    pub start_frame: u32,
    pub duration_frames: u32,
    pub name: String,
    /// 指向 `XflDocument::bitmaps`；没有位图（矢量/元件）时为 None。
    pub bitmap: Option<usize>,
    pub x: f64,
    pub y: f64,
}

/// 解析后的 Animate 文档。
#[derive(Debug, Clone, PartialEq)]
pub struct XflDocument {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    /// 自底向上排列的图层名。
    pub layers: Vec<String>,
    pub bitmaps: Vec<XflBitmap>,
    pub clips: Vec<XflClip>,
    pub warnings: Vec<String>,
}

impl XflDocument {
    pub fn frame_count(&self) -> u32 {
        let frames = self
            .clips
            .iter()
            .map(|clip| clip.start_frame.saturating_add(clip.duration_frames))
            .max()
            .unwrap_or(1);
        frames.max(1)
    }
}

/// Premiere 工程里的一个时间轴片段。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrClip {
    pub name: String,
    pub start_ms: u64,
    pub duration_ms: u64,
    /// 源素材入点（用于导出 EDL/XML 时还原）。
    pub source_in_ms: u64,
    pub media_path: Option<String>,
}

/// Premiere 序列里的一条轨道。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrTrack {
    pub kind: sdw_domain::timeline::TrackKind,
    pub index: usize,
    pub clips: Vec<PrClip>,
}

/// Premiere 工程里的一个序列。
#[derive(Debug, Clone, PartialEq)]
pub struct PrSequence {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub tracks: Vec<PrTrack>,
    pub duration_ms: u64,
}

/// 解析后的 Premiere 工程（只提取序列与媒体引用）。
#[derive(Debug, Clone, PartialEq)]
pub struct PrProject {
    pub sequences: Vec<PrSequence>,
    /// 工程引用到、但本机不一定存在的媒体路径。
    pub media_paths: Vec<String>,
    pub warnings: Vec<String>,
}

impl PrProject {
    pub fn clip_count(&self) -> usize {
        self.sequences
            .iter()
            .flat_map(|sequence| sequence.tracks.iter())
            .map(|track| track.clips.len())
            .sum()
    }
}

/// 打开一个 Adobe 工程后返回的全部信息。
pub struct AdobeOpenResult {
    /// 原文件对应的素材行。
    pub asset: sdw_domain::asset::Asset,
    pub format: AdobeFormat,
    pub psd: Option<PsdDocument>,
    pub xfl: Option<XflDocument>,
    pub pr: Option<PrProject>,
    /// XFL 内嵌位图导入成的素材，索引与 `xfl.bitmaps` 对齐。
    pub bitmap_assets: Vec<sdw_domain::asset::Asset>,
    pub warnings: Vec<String>,
}

/// 导出给 Premiere 的交换包。
pub struct PremiereBundle {
    pub xml: String,
    pub edl: String,
    /// (包内相对路径, 文件名, 字节)
    pub media: Vec<(String, String, Vec<u8>)>,
    pub warnings: Vec<String>,
}
