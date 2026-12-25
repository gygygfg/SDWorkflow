//! Adobe 工程（PS / PR / AN）打开、编辑与保存的应用服务。
//!
//! - Photoshop：原生读写 PSD，图层可以进「P 图」编辑后存回 `.psd`；
//! - Animate：原生读写 `.fla`（XFL zip），时间轴 ↔ 图层/位图帧；
//! - Premiere：原生 `.prproj` 只读导入成时间轴，保存输出 Premiere 可导入的
//!   FCP7 XML + EDL（原生 prproj 没有公开规范，不伪造）。

mod premiere;
mod types;

pub use premiere::{PremiereClipSpec, PremiereMediaSpec, PremiereSequenceSpec, PremiereTrackSpec};
pub use types::*;

pub(crate) fn xml_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use sdw_domain::asset::{Asset, AssetKind};
use sdw_domain::branch::Branch;
use sdw_domain::ids::{AssetId, BranchId, ProjectId};
use sdw_domain::timeline::{TimelineClip, TimelineDoc, TimelineTrack, TrackKind};

use crate::asset::AssetService;
use crate::branch::{BranchService, NewBranch};
use crate::error::AppError;
use crate::ports::{AdobeCodec, FrameExtractor, ProjectRepo, TimelineRecord};
use crate::timeline::TimelineService;

/// 单次导出允许打包的媒体总量（Premiere 交换包 / FLA 位图）。
pub const MAX_EXPORT_BYTES: u64 = 512 * 1024 * 1024;
/// PSD 图层数上限。
pub const MAX_PSD_LAYERS: usize = 120;
/// FLA 内嵌位图上限。
pub const MAX_FLA_BITMAPS: usize = 200;

/// 按扩展名/文件头识别 Adobe 工程格式。
pub fn detect_format(filename: &str, bytes: &[u8]) -> Option<AdobeFormat> {
    let extension = filename
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "psd" => return Some(AdobeFormat::Psd),
        "fla" | "xfl" => return Some(AdobeFormat::Fla),
        "prproj" => return Some(AdobeFormat::Prproj),
        _ => {}
    }
    if bytes.starts_with(b"8BPS") {
        return Some(AdobeFormat::Psd);
    }
    if bytes.starts_with(&[0x1F, 0x8B]) {
        return Some(AdobeFormat::Prproj);
    }
    if bytes.starts_with(b"PK\x03\x04") {
        return Some(AdobeFormat::Fla);
    }
    None
}

pub struct AdobeExportOutcome {
    pub asset: Asset,
    pub warnings: Vec<String>,
}

pub struct ImportedTimeline {
    pub branch: Branch,
    pub record: TimelineRecord,
    pub warnings: Vec<String>,
}

type ParsedDocuments = (
    Option<PsdDocument>,
    Option<XflDocument>,
    Option<PrProject>,
    Vec<String>,
);

pub struct AdobeService {
    codec: Arc<dyn AdobeCodec>,
    assets: Arc<AssetService>,
    branches: Arc<BranchService>,
    timelines: Arc<TimelineService>,
    projects: Arc<dyn ProjectRepo>,
    frames: Arc<dyn FrameExtractor>,
    /// 最近一次解析的 PSD：P 图会连续请求每个图层，避免重复解析几十次。
    psd_cache: Mutex<Option<(String, Arc<PsdDocument>)>>,
}

impl AdobeService {
    pub fn new(
        codec: Arc<dyn AdobeCodec>,
        assets: Arc<AssetService>,
        branches: Arc<BranchService>,
        timelines: Arc<TimelineService>,
        projects: Arc<dyn ProjectRepo>,
        frames: Arc<dyn FrameExtractor>,
    ) -> Self {
        Self {
            codec,
            assets,
            branches,
            timelines,
            projects,
            frames,
            psd_cache: Mutex::new(None),
        }
    }

    /// 打开（导入）一个 Adobe 工程文件。
    pub fn open(
        &self,
        project_id: ProjectId,
        filename: &str,
        bytes: &[u8],
    ) -> Result<AdobeOpenResult, AppError> {
        if bytes.is_empty() {
            return Err(invalid("工程文件内容为空"));
        }
        let format = detect_format(filename, bytes)
            .ok_or_else(|| invalid("不是可识别的 Adobe 工程文件（支持 .psd / .fla / .prproj）"))?;
        self.ensure_project(project_id)?;

        let mut bitmap_assets = Vec::new();
        let (psd, xfl, pr, warnings) = self.parse(project_id, format, bytes, &mut bitmap_assets)?;
        let asset = self.assets.import(project_id, filename, bytes)?.asset;
        Ok(AdobeOpenResult {
            asset,
            format,
            psd,
            xfl,
            pr,
            bitmap_assets,
            warnings,
        })
    }

    /// 重新读取已经入库的工程文件（不重复上传字节）。
    pub fn reopen(&self, asset_id: AssetId) -> Result<AdobeOpenResult, AppError> {
        let asset = self.assets.get(asset_id)?;
        let file = self.assets.file(asset_id)?;
        let format = detect_format(&asset.rel_path, &file.bytes)
            .ok_or_else(|| invalid("这个素材不是可识别的 Adobe 工程文件"))?;
        let mut bitmap_assets = Vec::new();
        let (psd, xfl, pr, warnings) =
            self.parse(asset.project_id, format, &file.bytes, &mut bitmap_assets)?;
        Ok(AdobeOpenResult {
            asset,
            format,
            psd,
            xfl,
            pr,
            bitmap_assets,
            warnings,
        })
    }

    fn parse(
        &self,
        project_id: ProjectId,
        format: AdobeFormat,
        bytes: &[u8],
        bitmap_assets: &mut Vec<Asset>,
    ) -> Result<ParsedDocuments, AppError> {
        match format {
            AdobeFormat::Psd => {
                let doc = self
                    .codec
                    .read_psd(bytes)
                    .map_err(|error| invalid(format!("打开 PSD 失败：{error}")))?;
                let warnings = doc.warnings.clone();
                Ok((Some(doc), None, None, warnings))
            }
            AdobeFormat::Fla => {
                let doc = self
                    .codec
                    .read_xfl(bytes)
                    .map_err(|error| invalid(format!("打开 FLA 失败：{error}")))?;
                let warnings = doc.warnings.clone();
                for bitmap in &doc.bitmaps {
                    let name = bitmap
                        .name
                        .rsplit('/')
                        .next()
                        .filter(|name| !name.is_empty())
                        .unwrap_or("bitmap.png");
                    let imported = self.assets.import(project_id, name, &bitmap.bytes)?.asset;
                    bitmap_assets.push(imported);
                }
                Ok((None, Some(doc), None, warnings))
            }
            AdobeFormat::Prproj => {
                let project = self
                    .codec
                    .read_prproj(bytes)
                    .map_err(|error| invalid(format!("打开 Premiere 工程失败：{error}")))?;
                let warnings = project.warnings.clone();
                Ok((None, None, Some(project), warnings))
            }
        }
    }

    fn ensure_project(&self, project_id: ProjectId) -> Result<(), AppError> {
        self.projects
            .get(&project_id)?
            .map(|_| ())
            .ok_or_else(|| AppError::not_found(format!("工程 {project_id} 不存在")))
    }

    /// 读取 PSD 文档（带一次解析缓存）。
    pub fn psd_document(&self, asset_id: AssetId) -> Result<Arc<PsdDocument>, AppError> {
        let asset = self.assets.get(asset_id)?;
        {
            let cache = self.psd_cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((hash, doc)) = cache.as_ref() {
                if *hash == asset.hash {
                    return Ok(doc.clone());
                }
            }
        }
        let file = self.assets.file(asset_id)?;
        let doc = self
            .codec
            .read_psd(&file.bytes)
            .map_err(|error| invalid(format!("读取 PSD 失败：{error}")))?;
        let doc = Arc::new(doc);
        {
            let mut cache = self.psd_cache.lock().unwrap_or_else(|e| e.into_inner());
            *cache = Some((asset.hash.clone(), doc.clone()));
        }
        Ok(doc)
    }

    /// 保存 PSD（例如 P 图里的图层/文字/调色）。
    pub fn save_psd(
        &self,
        project_id: ProjectId,
        filename: &str,
        doc: PsdDocument,
    ) -> Result<Asset, AppError> {
        self.ensure_project(project_id)?;
        if doc.layers.is_empty() {
            return Err(invalid("PSD 至少需要一个图层"));
        }
        if doc.layers.len() > MAX_PSD_LAYERS {
            return Err(invalid(format!("图层不能超过 {MAX_PSD_LAYERS} 个")));
        }
        for (index, layer) in doc.layers.iter().enumerate() {
            let expected = layer.width as usize * layer.height as usize * 4;
            if layer.width == 0 || layer.height == 0 {
                return Err(invalid(format!("第 {} 层尺寸为 0", index + 1)));
            }
            if layer.rgba.len() != expected {
                return Err(invalid(format!("第 {} 层像素数据不完整", index + 1)));
            }
        }
        let bytes = self
            .codec
            .write_psd(&doc)
            .map_err(|error| invalid(format!("生成 PSD 失败：{error}")))?;
        let filename = if filename.to_ascii_lowercase().ends_with(".psd") {
            filename.to_string()
        } else {
            format!("{filename}.psd")
        };
        Ok(self.assets.import(project_id, &filename, &bytes)?.asset)
    }

    /// 把当前分支时间轴保存成 Animate `.fla`（位图逐帧）。
    pub fn export_fla(
        &self,
        project_id: ProjectId,
        branch_id: BranchId,
        filename: Option<&str>,
    ) -> Result<AdobeExportOutcome, AppError> {
        let record = self.timelines.get_branch(project_id, branch_id)?;
        let branch = self
            .branches
            .list(project_id)?
            .into_iter()
            .find(|branch| branch.id == branch_id)
            .ok_or_else(|| AppError::not_found("分支不存在"))?;

        let doc = self.timeline_to_xfl(&record.doc)?;
        let bytes = self
            .codec
            .write_xfl(&doc)
            .map_err(|error| invalid(format!("生成 FLA 失败：{error}")))?;
        let filename = match filename.map(str::trim).filter(|name| !name.is_empty()) {
            Some(name) => {
                if name.to_ascii_lowercase().ends_with(".fla") {
                    name.to_string()
                } else {
                    format!("{name}.fla")
                }
            }
            None => format!("{}.fla", sanitize_file_name(&branch.name)),
        };
        let asset = self.assets.import(project_id, &filename, &bytes)?.asset;
        let warnings = doc.warnings.clone();
        Ok(AdobeExportOutcome { asset, warnings })
    }

    fn timeline_to_xfl(&self, doc: &TimelineDoc) -> Result<XflDocument, AppError> {
        let fps = doc.fps.max(1) as f64;
        let mut layers = Vec::new();
        let mut bitmaps = Vec::new();
        let mut clips = Vec::new();
        let mut warnings = Vec::new();
        let mut total_bytes = 0u64;

        for (track_index, track) in doc.tracks.iter().enumerate() {
            let layer_name = match track.kind {
                TrackKind::Video => format!("V{}", track_index + 1),
                TrackKind::Audio => format!("A{}", track_index + 1),
                TrackKind::Text => format!("T{}", track_index + 1),
            };
            layers.push(layer_name);
            if track.kind == TrackKind::Audio {
                if !track.clips.is_empty() {
                    warnings.push("音频轨没有导出到 FLA（Animate 声音需单独导入）".into());
                }
                continue;
            }
            for clip in &track.clips {
                if track.kind == TrackKind::Text {
                    warnings.push(format!("字幕「{}」没有导出到 FLA", clip.label));
                    continue;
                }
                let Some(asset_id) = clip.asset_id else {
                    warnings.push(format!("片段「{}」没有关联素材，已跳过", clip.label));
                    continue;
                };
                let asset = self.assets.get(asset_id)?;
                let file = self.assets.file(asset_id)?;
                let (bytes, extension) = match asset.kind {
                    AssetKind::Image => (file.bytes, extension_of(&asset.rel_path, "png")),
                    AssetKind::Video => {
                        let frame = self
                            .frames
                            .extract(&file.bytes, &extension_of(&asset.rel_path, "mp4"), 0.0)
                            .map_err(|error| invalid(format!("抽取视频首帧失败：{error}")))?;
                        (frame.bytes, "jpg".to_string())
                    }
                    _ => {
                        warnings.push(format!("片段「{}」不是图片/视频，已跳过", clip.label));
                        continue;
                    }
                };
                total_bytes += bytes.len() as u64;
                if total_bytes > MAX_EXPORT_BYTES {
                    return Err(invalid("FLA 位图总量超过 512 MB，请先精简分支"));
                }
                if bitmaps.len() >= MAX_FLA_BITMAPS {
                    return Err(invalid(format!(
                        "FLA 位图超过 {MAX_FLA_BITMAPS} 个，请先精简分支"
                    )));
                }
                let name = clip.label.trim();
                let name = if name.is_empty() {
                    format!("clip-{}", bitmaps.len() + 1)
                } else {
                    sanitize_file_name(name)
                };
                let file_name = if name
                    .to_ascii_lowercase()
                    .ends_with(&format!(".{extension}"))
                {
                    name
                } else {
                    format!("{name}.{extension}")
                };
                let index = bitmaps.len();
                bitmaps.push(XflBitmap {
                    name: file_name,
                    mime: if extension == "jpg" {
                        "image/jpeg".into()
                    } else {
                        "image/png".into()
                    },
                    bytes,
                });
                let start_frame = ((clip.start_ms as f64 / 1000.0) * fps).round() as u32;
                let duration_frames =
                    (((clip.duration_ms as f64 / 1000.0) * fps).round() as u32).max(1);
                clips.push(XflClip {
                    layer: track_index,
                    start_frame,
                    duration_frames,
                    name: clip.label.clone(),
                    bitmap: Some(index),
                    x: 0.0,
                    y: 0.0,
                });
            }
        }
        if clips.is_empty() {
            return Err(invalid(
                "当前分支没有可导出的图片/视频片段；请先在剪辑里放素材",
            ));
        }
        Ok(XflDocument {
            width: doc.width,
            height: doc.height,
            fps,
            layers,
            bitmaps,
            clips,
            warnings,
        })
    }

    /// 生成 Premiere 可导入的 FCP7 XML + EDL 交换包。
    pub fn export_premiere(
        &self,
        project_id: ProjectId,
        branch_id: BranchId,
    ) -> Result<PremiereBundle, AppError> {
        let record = self.timelines.get_branch(project_id, branch_id)?;
        let doc = record.doc;
        let branch = self
            .branches
            .list(project_id)?
            .into_iter()
            .find(|branch| branch.id == branch_id)
            .ok_or_else(|| AppError::not_found("分支不存在"))?;

        let mut warnings = Vec::new();
        let mut media: Vec<PremiereMediaSpec> = Vec::new();
        let mut media_files: Vec<(String, String, Vec<u8>)> = Vec::new();
        let mut media_index: HashMap<AssetId, usize> = HashMap::new();
        let mut used_names: HashMap<String, usize> = HashMap::new();
        let mut total_bytes = 0u64;
        let mut tracks = Vec::new();

        for track in &doc.tracks {
            if track.kind == TrackKind::Text {
                if !track.clips.is_empty() {
                    warnings.push(format!(
                        "字幕轨（{} 条）没有写进 Premiere XML/EDL",
                        track.clips.len()
                    ));
                }
                continue;
            }
            let mut clips = Vec::new();
            for clip in &track.clips {
                let Some(asset_id) = clip.asset_id else {
                    warnings.push(format!("片段「{}」没有关联素材，已跳过", clip.label));
                    continue;
                };
                let index = match media_index.get(&asset_id) {
                    Some(index) => *index,
                    None => {
                        let asset = self.assets.get(asset_id)?;
                        let file = self.assets.file(asset_id)?;
                        total_bytes += file.bytes.len() as u64;
                        if total_bytes > MAX_EXPORT_BYTES {
                            return Err(invalid("交换包媒体超过 512 MB；请先精简分支或分批导出"));
                        }
                        let display = self.display_name(&asset);
                        let base = sanitize_file_name(&display);
                        let extension = extension_of(&asset.rel_path, "bin");
                        let base = if base
                            .to_ascii_lowercase()
                            .ends_with(&format!(".{extension}"))
                        {
                            base
                        } else {
                            format!("{base}.{extension}")
                        };
                        let count = used_names.entry(base.clone()).or_insert(0);
                        *count += 1;
                        let file_name = if *count == 1 {
                            base
                        } else {
                            let (stem, ext) = base
                                .rsplit_once('.')
                                .map(|(stem, ext)| (stem.to_string(), ext.to_string()))
                                .unwrap_or((base.clone(), "bin".into()));
                            format!("{stem}-{count}.{ext}")
                        };
                        let path = format!("media/{file_name}");
                        media.push(PremiereMediaSpec {
                            file_name: file_name.clone(),
                            path: path.clone(),
                            width: doc.width,
                            height: doc.height,
                        });
                        media_files.push((path, file_name, file.bytes));
                        media_index.insert(asset_id, media.len() - 1);
                        media.len() - 1
                    }
                };
                clips.push(PremiereClipSpec {
                    name: clip.label.clone(),
                    media: index,
                    start_ms: clip.start_ms,
                    duration_ms: clip.duration_ms,
                    source_in_ms: 0,
                });
            }
            if clips.is_empty() {
                continue;
            }
            tracks.push(PremiereTrackSpec {
                kind: track.kind,
                clips,
            });
        }

        if tracks.is_empty() {
            return Err(invalid("当前分支没有可导出的视频/音频片段"));
        }
        let spec = PremiereSequenceSpec {
            name: &branch.name,
            width: doc.width,
            height: doc.height,
            fps: doc.fps,
            media: &media,
            tracks: &tracks,
        };
        let xml = premiere::build_fcp_xml(&spec);
        let edl = premiere::build_edl(&spec);
        Ok(PremiereBundle {
            xml,
            edl,
            media: media_files,
            warnings,
        })
    }

    /// 把打开的 PR/FLA 工程导入成一个新分支（可继续在剪辑里编辑）。
    pub fn import_timeline(
        &self,
        project_id: ProjectId,
        asset_id: AssetId,
        sequence_index: usize,
        branch_name: Option<String>,
    ) -> Result<ImportedTimeline, AppError> {
        let reopened = self.reopen(asset_id)?;
        if reopened.asset.project_id != project_id {
            return Err(AppError::not_found("素材不属于这个工程"));
        }
        let mut warnings = reopened.warnings.clone();
        let asset_names = if reopened.format == AdobeFormat::Prproj {
            self.asset_name_map(project_id)?
        } else {
            HashMap::new()
        };
        let pr_media_paths = reopened
            .pr
            .as_ref()
            .map(|project| project.media_paths.len())
            .unwrap_or(0);
        let doc = match reopened.format {
            AdobeFormat::Prproj => {
                let project = reopened
                    .pr
                    .ok_or_else(|| AppError::internal("PR 工程解析结果为空"))?;
                let sequence = project
                    .sequences
                    .get(sequence_index)
                    .ok_or_else(|| invalid("工程里没有这个序列"))?;
                pr_sequence_to_timeline(sequence, &asset_names)?
            }
            AdobeFormat::Fla => {
                let xfl = reopened
                    .xfl
                    .ok_or_else(|| AppError::internal("FLA 解析结果为空"))?;
                xfl_to_timeline(&xfl, &reopened.bitmap_assets, &mut warnings)?
            }
            AdobeFormat::Psd => {
                return Err(invalid("PSD 不是时间轴工程；请在 P 图里打开，或另存为素材"));
            }
        };
        doc.validate()?;

        let base_name = branch_name
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| {
                format!(
                    "{} · {} 导入",
                    truncate_name(&self.display_name(&reopened.asset), 40),
                    reopened.format.display_name()
                )
            });
        let name = self.unique_branch_name(project_id, &base_name)?;
        let branch = self.branches.create(
            project_id,
            NewBranch {
                name,
                parent_branch_id: None,
                color: None,
                copy_timeline: false,
            },
        )?;
        let record = self.timelines.save_branch(project_id, branch.id, doc, 0)?;
        self.branches.set_current(project_id, branch.id)?;
        if pr_media_paths > 0 {
            warnings.push(format!(
                "工程引用了 {pr_media_paths} 个本地媒体文件；先导入这些媒体再执行导入，会自动绑定同名片段"
            ));
        }
        Ok(ImportedTimeline {
            branch,
            record,
            warnings,
        })
    }

    /// 素材库里的「文件名 → 素材 id」表，用于 PR 导入时自动绑定同名媒体。
    fn asset_name_map(&self, project_id: ProjectId) -> Result<HashMap<String, AssetId>, AppError> {
        let mut map = HashMap::new();
        let page = self.assets.list_by_project(project_id, 1000, None)?;
        for asset in page.items {
            let Ok(labels) = self.assets.labels(asset.id) else {
                continue;
            };
            let Some(name) = labels
                .into_iter()
                .find(|label| label.key == "name" && label.removed_at.is_none())
                .map(|label| label.value)
            else {
                continue;
            };
            map.entry(normalize_media_name(&name)).or_insert(asset.id);
        }
        Ok(map)
    }

    fn unique_branch_name(&self, project_id: ProjectId, base: &str) -> Result<String, AppError> {
        let existing: Vec<String> = self
            .branches
            .list(project_id)?
            .into_iter()
            .map(|branch| branch.name)
            .collect();
        if !existing.iter().any(|name| name == base) {
            return Ok(base.to_string());
        }
        for index in 2..=99 {
            let candidate = format!("{base} {index}");
            if !existing.iter().any(|name| name == &candidate) {
                return Ok(candidate);
            }
        }
        Err(AppError::conflict("同名分支过多，请先清理分支"))
    }

    fn display_name(&self, asset: &Asset) -> String {
        self.assets
            .labels(asset.id)
            .ok()
            .and_then(|labels| {
                labels
                    .into_iter()
                    .find(|label| label.key == "name" && label.removed_at.is_none())
                    .map(|label| label.value)
            })
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| format!("asset-{}", &asset.hash[..8.min(asset.hash.len())]))
    }
}

fn invalid(message: impl Into<String>) -> AppError {
    AppError::Domain(sdw_domain::DomainError::validation(message))
}

fn extension_of(rel_path: &str, fallback: &str) -> String {
    rel_path
        .rsplit('.')
        .next()
        .map(|ext| ext.to_ascii_lowercase())
        .filter(|ext| !ext.is_empty() && ext.len() <= 8 && ext != rel_path)
        .unwrap_or_else(|| fallback.to_string())
}

fn sanitize_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').trim();
    if cleaned.is_empty() {
        "untitled".into()
    } else {
        cleaned.chars().take(120).collect()
    }
}

fn truncate_name(name: &str, max: usize) -> String {
    let trimmed = name.trim();
    let mut out: String = trimmed.chars().take(max).collect();
    if trimmed.chars().count() > max {
        out.push('…');
    }
    out
}

fn pr_sequence_to_timeline(
    sequence: &PrSequence,
    asset_names: &HashMap<String, AssetId>,
) -> Result<TimelineDoc, AppError> {
    let fps = sequence.fps.round().clamp(1.0, 120.0) as u32;
    let width = sequence.width.clamp(1, 8192);
    let height = sequence.height.clamp(1, 8192);
    let mut tracks = Vec::new();
    let mut used_ids: HashSet<String> = HashSet::new();
    for track in &sequence.tracks {
        let prefix = match track.kind {
            TrackKind::Video => "v",
            TrackKind::Audio => "a",
            TrackKind::Text => "t",
        };
        let mut id = format!("{prefix}{}", track.index + 1);
        let mut suffix = 2;
        while used_ids.contains(&id) {
            id = format!("{prefix}{}", track.index + 1 + suffix * 1000);
            suffix += 1;
        }
        used_ids.insert(id.clone());
        let mut source: Vec<TimelineClip> = Vec::new();
        for (index, clip) in track.clips.iter().enumerate() {
            let asset_id = clip
                .media_path
                .as_deref()
                .and_then(|path| asset_names.get(&normalize_media_name(path)))
                .or_else(|| asset_names.get(&normalize_media_name(&clip.name)))
                .copied();
            source.push(TimelineClip {
                id: format!("{id}-{}", index + 1),
                asset_id,
                start_ms: clip.start_ms,
                duration_ms: clip.duration_ms.max(1),
                label: clip.name.clone(),
                transition: None,
                text: String::new(),
                transform: None,
                effect: None,
                enabled: true,
                speed: 1.0,
                volume: 1.0,
                fade_in_ms: 0,
                fade_out_ms: 0,
                source_in_ms: 0,
            });
        }
        source.sort_by_key(|clip| clip.start_ms);
        for clips in partition_lanes(source) {
            let mut track_id = id.clone();
            let mut suffix = 2;
            while used_ids.contains(&track_id) {
                track_id = format!("{id}-{suffix}");
                suffix += 1;
            }
            used_ids.insert(track_id.clone());
            tracks.push(TimelineTrack {
                id: track_id,
                kind: track.kind,
                clips,
                muted: false,
                locked: false,
                hidden: false,
            });
        }
    }
    if tracks.is_empty() {
        return Err(invalid("这个序列没有可导入的片段"));
    }
    Ok(TimelineDoc {
        fps,
        width,
        height,
        tracks,
    })
}

fn normalize_media_name(name: &str) -> String {
    let base = name.replace('\\', "/");
    let base = base.rsplit('/').next().unwrap_or(&base).to_lowercase();
    match base.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem.to_string(),
        _ => base,
    }
}

fn xfl_to_timeline(
    xfl: &XflDocument,
    bitmap_assets: &[Asset],
    warnings: &mut Vec<String>,
) -> Result<TimelineDoc, AppError> {
    let fps = xfl.fps.round().clamp(1.0, 120.0) as u32;
    let width = xfl.width.clamp(1, 8192);
    let height = xfl.height.clamp(1, 8192);
    let mut tracks = Vec::new();
    let mut track_index = 0usize;
    for (layer_index, layer_name) in xfl.layers.iter().enumerate() {
        let mut source: Vec<TimelineClip> = Vec::new();
        for clip in xfl.clips.iter().filter(|clip| clip.layer == layer_index) {
            let asset_id = clip
                .bitmap
                .and_then(|bitmap| bitmap_assets.get(bitmap))
                .map(|asset| asset.id);
            if asset_id.is_none() {
                warnings.push(format!(
                    "图层「{layer_name}」的帧 {} 只有矢量内容，已跳过",
                    clip.start_frame
                ));
                continue;
            }
            let start_ms = ((clip.start_frame as f64 / fps as f64) * 1000.0).round() as u64;
            let duration_ms =
                (((clip.duration_frames.max(1) as f64) / fps as f64) * 1000.0).round() as u64;
            source.push(TimelineClip {
                id: format!("x{track_index}-{}", source.len() + 1),
                asset_id,
                start_ms,
                duration_ms: duration_ms.max(1),
                label: clip.name.clone(),
                transition: None,
                text: String::new(),
                transform: None,
                effect: None,
                enabled: true,
                speed: 1.0,
                volume: 1.0,
                fade_in_ms: 0,
                fade_out_ms: 0,
                source_in_ms: 0,
            });
        }
        source.sort_by_key(|clip| clip.start_ms);
        for clips in partition_lanes(source) {
            if tracks.len() >= sdw_domain::timeline::MAX_TRACKS {
                warnings.push("FLA 图层太多，超出的位图帧没有导入".into());
                break;
            }
            tracks.push(TimelineTrack {
                id: format!("b{track_index}"),
                kind: TrackKind::Video,
                clips,
                muted: false,
                locked: false,
                hidden: false,
            });
            track_index += 1;
        }
    }
    if tracks.is_empty() {
        return Err(invalid("FLA 里没有可导入的位图帧"));
    }
    Ok(TimelineDoc {
        fps,
        width,
        height,
        tracks,
    })
}

/// 同一轨道里重叠的片段拆到并行轨道，保持原始时间点（转场/多元素帧）。
fn partition_lanes(clips: Vec<TimelineClip>) -> Vec<Vec<TimelineClip>> {
    let mut lanes: Vec<Vec<TimelineClip>> = Vec::new();
    for clip in clips {
        let start = clip.start_ms;
        let lane = lanes.iter_mut().find(|lane| {
            lane.last()
                .map(|previous| previous.end_ms() <= start)
                .unwrap_or(true)
        });
        match lane {
            Some(lane) => lane.push(clip),
            None => lanes.push(vec![clip]),
        }
    }
    lanes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_by_extension_and_magic() {
        assert_eq!(detect_format("a.psd", b"not psd"), Some(AdobeFormat::Psd));
        assert_eq!(
            detect_format("noext", b"8BPS\x00\x01"),
            Some(AdobeFormat::Psd)
        );
        assert_eq!(
            detect_format("p.prproj", &[0x1F, 0x8B, 0, 0]),
            Some(AdobeFormat::Prproj)
        );
        assert_eq!(detect_format("x.bin", b"hello"), None);
    }

    #[test]
    fn sanitizes_file_names() {
        assert_eq!(sanitize_file_name("a/b:c?.png"), "a_b_c_.png");
        assert_eq!(sanitize_file_name("   "), "untitled");
    }

    #[test]
    fn overlapping_bits_in_one_layer_become_parallel_tracks() {
        let asset = Asset::new(
            AssetId::new(),
            ProjectId::new(),
            None,
            AssetKind::Image,
            "0".repeat(64),
            "hash.png",
            10,
        )
        .unwrap();
        let xfl = XflDocument {
            width: 640,
            height: 360,
            fps: 24.0,
            layers: vec!["Layer 1".into()],
            bitmaps: Vec::new(),
            clips: vec![
                XflClip {
                    layer: 0,
                    start_frame: 0,
                    duration_frames: 12,
                    name: "a".into(),
                    bitmap: Some(0),
                    x: 0.0,
                    y: 0.0,
                },
                XflClip {
                    layer: 0,
                    start_frame: 0,
                    duration_frames: 12,
                    name: "b".into(),
                    bitmap: Some(0),
                    x: 0.0,
                    y: 0.0,
                },
            ],
            warnings: Vec::new(),
        };
        let mut warnings = Vec::new();
        let doc = xfl_to_timeline(&xfl, std::slice::from_ref(&asset), &mut warnings).unwrap();
        assert_eq!(doc.tracks.len(), 2);
        assert_eq!(doc.tracks[0].clips.len(), 1);
        assert_eq!(doc.tracks[1].clips.len(), 1);
        doc.validate().unwrap();
    }

    #[test]
    fn pr_sequence_without_assets_builds_tracks() {
        let sequence = PrSequence {
            name: "seq".into(),
            width: 1280,
            height: 720,
            fps: 25.0,
            tracks: vec![PrTrack {
                kind: TrackKind::Video,
                index: 0,
                clips: vec![PrClip {
                    name: "shot".into(),
                    start_ms: 0,
                    duration_ms: 1000,
                    source_in_ms: 0,
                    media_path: None,
                }],
            }],
            duration_ms: 1000,
        };
        let names = HashMap::new();
        let doc = pr_sequence_to_timeline(&sequence, &names).unwrap();
        assert_eq!(doc.fps, 25);
        assert_eq!(doc.tracks[0].clips.len(), 1);
        assert!(doc.tracks[0].clips[0].asset_id.is_none());
    }
}
