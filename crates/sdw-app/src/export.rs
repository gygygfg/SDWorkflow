use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use sha2::{Digest, Sha256};
use uuid::Uuid;

use sdw_domain::asset::{Asset, AssetKind};
use sdw_domain::branch::Branch;
use sdw_domain::events::EventTopic;
use sdw_domain::ids::{AssetId, BranchId, ProjectId};

use crate::asset::AssetService;
use crate::error::AppError;
use crate::jianying::{self, JianYingSource, MAX_JIANYING_MEDIA_BYTES};
use crate::ports::{
    AssetRepo, BlobStore, BranchRepo, ComposeAudioClip, ComposeClip, ComposeEffect, ComposeOverlay,
    ComposeSpec, ComposeSubtitle, ComposeTransition, ExportRecord, ExportRepo, FrameSequenceSpec,
    ProjectRepo, SharedEventSink, TimelineRepo, VideoComposer,
};

/// 白模运镜序列最多 240 帧（10 秒 @24fps），避免一次合成占满内存/磁盘。
pub const MAX_SEQUENCE_FRAMES: usize = 240;
/// 序列原始帧总大小上限：合成时要把帧复制到临时目录。
pub const MAX_SEQUENCE_BYTES: u64 = 512 * 1024 * 1024;
/// 导出目录超过 5 GB 时提醒用户清理历史导出。
pub const EXPORT_DIR_WARN_BYTES: u64 = 5 * 1024 * 1024 * 1024;

pub struct ExportService {
    exports: Arc<dyn ExportRepo>,
    projects: Arc<dyn ProjectRepo>,
    assets: Arc<dyn AssetRepo>,
    timelines: Arc<dyn TimelineRepo>,
    branches: Arc<dyn BranchRepo>,
    composer: Arc<dyn VideoComposer>,
    asset_service: Arc<AssetService>,
    blobs: Arc<dyn BlobStore>,
    events: SharedEventSink,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportFile {
    pub record: ExportRecord,
    pub bytes: Vec<u8>,
}

/// 批次导出：一次请求导出多个工程，单项失败不影响其它项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchExportItem {
    pub project_id: ProjectId,
    pub export: Option<ExportRecord>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchExportOutcome {
    pub items: Vec<BatchExportItem>,
    pub ok_count: usize,
    pub failed_count: usize,
}

/// 一键导出到剪映：记录落库后可像普通导出一样下载/校验，同时返回映射提示。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JianYingExportOutcome {
    pub record: ExportRecord,
    pub draft_name: String,
    pub draft_dir: Option<String>,
    pub duration_ms: u64,
    pub clip_count: usize,
    pub warnings: Vec<String>,
}

/// 一次最多导出多少个工程。
pub const MAX_BATCH_EXPORTS: usize = 20;

/// 导出前检查的问题（blocker 会阻止导出，warning 只提示）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportIssue {
    pub code: String,
    pub message: String,
    pub asset_id: Option<AssetId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportUnreviewed {
    pub asset_id: AssetId,
    pub review_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportTimelineSummary {
    pub fps: u32,
    pub width: u32,
    pub height: u32,
    /// 主轨按顺序拼接后的时长；叠加/音频超出部分会被截断。
    pub duration_ms: u64,
    pub video_clips: usize,
    pub overlay_clips: usize,
    pub audio_clips: usize,
    pub subtitles: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportCheck {
    pub project_id: ProjectId,
    pub ok: bool,
    pub blockers: Vec<ExportIssue>,
    pub warnings: Vec<ExportIssue>,
    pub unreviewed: Vec<ExportUnreviewed>,
    pub timeline: Option<ExportTimelineSummary>,
    pub ffmpeg: bool,
    pub subtitle_font: bool,
    pub export_dir: Option<String>,
    pub export_total_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClipRole {
    Video,
    Audio,
}

fn issue(code: &str, message: impl Into<String>) -> ExportIssue {
    ExportIssue {
        code: code.into(),
        message: message.into(),
        asset_id: None,
    }
}

/// 白模运镜序列合成的结果：视频已作为普通素材入库。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SequenceVideoOutcome {
    pub asset: Asset,
    pub fps: u32,
    pub frames: usize,
    pub duration_ms: u64,
    pub deduplicated: bool,
}

impl ExportService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        exports: Arc<dyn ExportRepo>,
        projects: Arc<dyn ProjectRepo>,
        assets: Arc<dyn AssetRepo>,
        timelines: Arc<dyn TimelineRepo>,
        branches: Arc<dyn BranchRepo>,
        composer: Arc<dyn VideoComposer>,
        asset_service: Arc<AssetService>,
        blobs: Arc<dyn BlobStore>,
        events: SharedEventSink,
    ) -> Self {
        Self {
            exports,
            projects,
            assets,
            timelines,
            branches,
            composer,
            asset_service,
            blobs,
            events,
        }
    }

    /// 解析导出所用分支：显式分支必须属于该工程，否则用当前分支。
    fn resolve_branch(
        &self,
        project_id: ProjectId,
        branch_id: Option<BranchId>,
    ) -> Result<Branch, AppError> {
        if let Some(branch_id) = branch_id {
            return self
                .branches
                .get(&project_id, &branch_id)?
                .ok_or_else(|| AppError::not_found(format!("分支 {branch_id} 不存在")));
        }
        if let Some(branch) = self.branches.current(&project_id)? {
            return Ok(branch);
        }
        let existing = self.branches.list(&project_id)?;
        if let Some(first) = existing.first() {
            self.branches
                .set_current(&project_id, &first.id, sdw_domain::time::now_ms())?;
            return self
                .branches
                .current(&project_id)?
                .ok_or_else(|| AppError::internal("切换当前分支失败"));
        }
        let main = Branch::main(project_id)?;
        self.branches.insert(&main)?;
        Ok(main)
    }

    /// 导出前检查：只读，不产生任何导出记录。不传分支时用当前分支。
    pub fn check(
        &self,
        project_id: ProjectId,
        branch_id: Option<BranchId>,
    ) -> Result<ExportCheck, AppError> {
        self.projects
            .get(&project_id)?
            .ok_or_else(|| AppError::not_found(format!("工程 {project_id} 不存在")))?;
        let branch = self.resolve_branch(project_id, branch_id)?;
        let mut blockers = Vec::new();
        let mut warnings = Vec::new();
        let mut unreviewed = Vec::new();
        let ffmpeg = self.composer.is_available();
        let subtitle_font = self.composer.subtitle_font_available();
        let export_dir = self.export_directory();
        let export_total_bytes = export_dir
            .as_deref()
            .map(Path::new)
            .map(directory_size)
            .unwrap_or(0);
        if export_total_bytes > EXPORT_DIR_WARN_BYTES {
            warnings.push(issue(
                "export_dir_large",
                format!(
                    "导出目录已占用 {:.1} GB（超过 5 GB），请清理旧导出",
                    export_total_bytes as f64 / 1024.0 / 1024.0 / 1024.0
                ),
            ));
        }
        if !ffmpeg {
            blockers.push(issue("ffmpeg_missing", "没有可执行的 ffmpeg：不能导出 MP4"));
        }
        let Some(timeline) = self.timelines.get(&project_id, &branch.id)? else {
            blockers.push(issue("no_timeline", "时间轴还没有保存"));
            return Ok(ExportCheck {
                project_id,
                ok: false,
                blockers,
                warnings,
                unreviewed,
                timeline: None,
                ffmpeg,
                subtitle_font,
                export_dir,
                export_total_bytes,
            });
        };
        if let Err(error) = timeline.doc.validate() {
            blockers.push(issue("timeline_invalid", error.to_string()));
        }
        let doc = &timeline.doc;
        if doc.width % 2 != 0 || doc.height % 2 != 0 {
            blockers.push(issue("canvas_not_even", "画布宽高必须是偶数（H.264 要求）"));
        }

        let mut seen: std::collections::HashSet<AssetId> = std::collections::HashSet::new();
        let mut video_tracks = doc
            .tracks
            .iter()
            .filter(|track| track.kind == sdw_domain::timeline::TrackKind::Video);
        let base = video_tracks.next();
        let mut duration_ms = 0u64;
        let mut video_clips = 0usize;
        let mut overlay_clips = 0usize;
        if let Some(track) = base {
            let visible = !track.hidden;
            for clip in &track.clips {
                if !visible || !clip.enabled {
                    continue;
                }
                video_clips += 1;
                duration_ms = duration_ms.max(clip.end_ms());
                self.check_clip(
                    project_id,
                    &clip.asset_id,
                    ClipRole::Video,
                    &mut blockers,
                    &mut unreviewed,
                    &mut seen,
                    "video",
                );
            }
        }
        if video_clips == 0 {
            blockers.push(issue("no_video_clips", "主轨没有视频片段"));
        }

        let mut still_ms = 0u64;
        for track in video_tracks {
            if track.hidden {
                continue;
            }
            for clip in &track.clips {
                if !clip.enabled {
                    continue;
                }
                overlay_clips += 1;
                self.check_clip(
                    project_id,
                    &clip.asset_id,
                    ClipRole::Video,
                    &mut blockers,
                    &mut unreviewed,
                    &mut seen,
                    "overlay",
                );
            }
        }

        let mut audio_clips = 0usize;
        for track in doc
            .tracks
            .iter()
            .filter(|track| track.kind == sdw_domain::timeline::TrackKind::Audio)
        {
            if track.muted {
                continue;
            }
            for clip in &track.clips {
                if !clip.enabled {
                    continue;
                }
                audio_clips += 1;
                self.check_clip(
                    project_id,
                    &clip.asset_id,
                    ClipRole::Audio,
                    &mut blockers,
                    &mut unreviewed,
                    &mut seen,
                    "audio",
                );
            }
        }

        let mut subtitles = 0usize;
        for track in doc
            .tracks
            .iter()
            .filter(|track| track.kind == sdw_domain::timeline::TrackKind::Text)
        {
            if track.hidden {
                continue;
            }
            subtitles += track
                .clips
                .iter()
                .filter(|clip| clip.enabled && !clip.text.trim().is_empty())
                .count();
        }
        if subtitles > 0 && !subtitle_font {
            blockers.push(issue(
                "subtitle_font_missing",
                "有字幕但找不到字体：设置 SDW_SUBTITLE_FONT 指向 .ttf/.ttc",
            ));
        }

        // 主轨静帧时长（图片片段）单独提示：合法但不是真视频。
        if let Some(track) = doc
            .tracks
            .iter()
            .find(|track| track.kind == sdw_domain::timeline::TrackKind::Video)
        {
            if track.hidden {
                // 主轨隐藏时导出不会包含其中的静帧。
            } else {
                for clip in &track.clips {
                    if !clip.enabled {
                        continue;
                    }
                    let Some(asset_id) = clip.asset_id else {
                        continue;
                    };
                    if let Some(asset) = self.assets.get(&asset_id)? {
                        if asset.kind == AssetKind::Image {
                            still_ms = still_ms.saturating_add(clip.duration_ms);
                        }
                    }
                }
            }
        }
        if still_ms > 0 {
            warnings.push(issue(
                "stills_on_video_track",
                format!(
                    "主轨有静帧图片，共 {:.1}s（导出允许，但不是真视频）",
                    still_ms as f64 / 1000.0
                ),
            ));
        }
        if !unreviewed.is_empty() {
            warnings.push(issue(
                "unreviewed_assets",
                format!("{} 个时间轴素材还未审阅通过", unreviewed.len()),
            ));
        }

        let timeline = ExportTimelineSummary {
            fps: doc.fps,
            width: doc.width,
            height: doc.height,
            duration_ms,
            video_clips,
            overlay_clips,
            audio_clips,
            subtitles,
        };
        Ok(ExportCheck {
            project_id,
            ok: blockers.is_empty(),
            blockers,
            warnings,
            unreviewed,
            timeline: Some(timeline),
            ffmpeg,
            subtitle_font,
            export_dir,
            export_total_bytes,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn check_clip(
        &self,
        project_id: ProjectId,
        asset_id: &Option<AssetId>,
        role: ClipRole,
        blockers: &mut Vec<ExportIssue>,
        unreviewed: &mut Vec<ExportUnreviewed>,
        seen: &mut std::collections::HashSet<AssetId>,
        place: &str,
    ) {
        let Some(asset_id) = asset_id else {
            blockers.push(ExportIssue {
                code: "clip_without_asset".into(),
                message: format!("{place} 片段没有素材"),
                asset_id: None,
            });
            return;
        };
        let Some(asset) = self.assets.get(asset_id).ok().flatten() else {
            blockers.push(ExportIssue {
                code: "asset_not_found".into(),
                message: format!("{place} 片段引用的素材 {asset_id} 不存在"),
                asset_id: Some(*asset_id),
            });
            return;
        };
        if asset.project_id != project_id {
            blockers.push(ExportIssue {
                code: "asset_other_project".into(),
                message: format!("{place} 片段引用的素材属于其它工程"),
                asset_id: Some(*asset_id),
            });
        }
        let kind_ok = match role {
            ClipRole::Video => matches!(asset.kind, AssetKind::Image | AssetKind::Video),
            ClipRole::Audio => asset.kind == AssetKind::Audio,
        };
        if !kind_ok {
            blockers.push(ExportIssue {
                code: "asset_kind_unsupported".into(),
                message: format!("{place} 片段的素材类型不支持导出"),
                asset_id: Some(*asset_id),
            });
        }
        let trashed = self
            .assets
            .labels(asset_id)
            .map(|labels| {
                labels
                    .iter()
                    .any(|label| label.is_active() && label.key == "trash")
            })
            .unwrap_or(false);
        if trashed {
            blockers.push(ExportIssue {
                code: "asset_trashed".into(),
                message: format!("{place} 片段的素材在回收站里"),
                asset_id: Some(*asset_id),
            });
        }
        if asset.media_state == sdw_domain::asset::MediaState::Missing {
            blockers.push(ExportIssue {
                code: "asset_missing".into(),
                message: format!("{place} 片段的素材文件缺失"),
                asset_id: Some(*asset_id),
            });
        }
        if !self.blobs.exists(&asset.rel_path) {
            blockers.push(ExportIssue {
                code: "asset_file_missing".into(),
                message: format!("{place} 片段的素材文件不存在: {}", asset.rel_path),
                asset_id: Some(*asset_id),
            });
        }
        if seen.insert(*asset_id) && asset.review_state != sdw_domain::asset::ReviewState::Approved
        {
            unreviewed.push(ExportUnreviewed {
                asset_id: *asset_id,
                review_state: asset.review_state.as_str().to_string(),
            });
        }
    }

    pub fn create(
        &self,
        project_id: ProjectId,
        branch_id: Option<BranchId>,
    ) -> Result<ExportRecord, AppError> {
        self.projects
            .get(&project_id)?
            .ok_or_else(|| AppError::not_found(format!("工程 {project_id} 不存在")))?;
        let branch = self.resolve_branch(project_id, branch_id)?;
        let timeline = self
            .timelines
            .get(&project_id, &branch.id)?
            .ok_or_else(|| {
                AppError::Domain(sdw_domain::DomainError::validation(
                    "时间轴还没有保存，不能导出",
                ))
            })?;
        let mut video_tracks = timeline
            .doc
            .tracks
            .iter()
            .filter(|track| track.kind == sdw_domain::timeline::TrackKind::Video);
        let video_track = video_tracks.next().ok_or_else(|| {
            AppError::Domain(sdw_domain::DomainError::validation("时间轴没有视频轨道"))
        })?;

        let mut clips = Vec::new();
        for clip in &video_track.clips {
            if video_track.hidden || !clip.enabled {
                continue;
            }
            let asset_id = clip.asset_id.ok_or_else(|| {
                AppError::Domain(sdw_domain::DomainError::validation(format!(
                    "片段 {} 没有素材",
                    clip.id
                )))
            })?;
            let asset = self
                .assets
                .get(&asset_id)?
                .ok_or_else(|| AppError::not_found(format!("素材 {asset_id} 不存在")))?;
            if !matches!(asset.kind, AssetKind::Image | AssetKind::Video) {
                return Err(AppError::Domain(sdw_domain::DomainError::validation(
                    format!("片段 {} 的素材类型不支持导出", clip.id),
                )));
            }
            clips.push(ComposeClip {
                rel_path: asset.rel_path,
                kind: asset.kind,
                start_ms: clip.start_ms,
                duration_ms: clip.duration_ms,
                transition: clip.transition.as_ref().and_then(|transition| {
                    let kind = match transition.kind {
                        sdw_domain::timeline::TransitionKind::Cut => return None,
                        sdw_domain::timeline::TransitionKind::Fade => ComposeTransition::Fade,
                        sdw_domain::timeline::TransitionKind::Dissolve => {
                            ComposeTransition::Dissolve
                        }
                    };
                    (transition.duration_ms > 0).then_some((kind, transition.duration_ms))
                }),
                effect: clip.effect.as_ref().map(|effect| ComposeEffect {
                    kind: effect.kind,
                    duration_ms: effect.duration_ms,
                    params: effect.params.clone(),
                }),
                source_in_ms: clip.source_in_ms,
                speed: clip.speed,
                volume: clip.volume,
                fade_in_ms: clip.fade_in_ms,
                fade_out_ms: clip.fade_out_ms,
            });
        }
        if clips.is_empty() {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "时间轴没有可导出的片段",
            )));
        }
        clips.sort_by_key(|clip| clip.start_ms);

        // 第二条及以后的视频轨都是叠加轨（画中画）；按轨道顺序从下往上叠。
        let mut overlays = Vec::new();
        for track in video_tracks {
            if track.hidden {
                continue;
            }
            for clip in &track.clips {
                if !clip.enabled {
                    continue;
                }
                let Some(asset_id) = clip.asset_id else {
                    return Err(AppError::Domain(sdw_domain::DomainError::validation(
                        format!("叠加片段 {} 没有素材", clip.id),
                    )));
                };
                let asset = self
                    .assets
                    .get(&asset_id)?
                    .ok_or_else(|| AppError::not_found(format!("素材 {asset_id} 不存在")))?;
                if !matches!(asset.kind, AssetKind::Image | AssetKind::Video) {
                    return Err(AppError::Domain(sdw_domain::DomainError::validation(
                        format!("叠加片段 {} 的素材类型不支持导出", clip.id),
                    )));
                }
                let transform = clip.transform.clone().unwrap_or_default();
                overlays.push(ComposeOverlay {
                    rel_path: asset.rel_path,
                    kind: asset.kind,
                    start_ms: clip.start_ms,
                    duration_ms: clip.duration_ms,
                    effect: clip.effect.as_ref().map(|effect| ComposeEffect {
                        kind: effect.kind,
                        duration_ms: effect.duration_ms,
                        params: effect.params.clone(),
                    }),
                    source_in_ms: clip.source_in_ms,
                    speed: clip.speed,
                    fade_in_ms: clip.fade_in_ms,
                    fade_out_ms: clip.fade_out_ms,
                    x: transform.x,
                    y: transform.y,
                    scale: transform.scale,
                    opacity: transform.opacity,
                });
            }
        }

        // 音频轨道：只接受音频素材，按时间轴起点混音。
        let mut audio = Vec::new();
        for track in timeline
            .doc
            .tracks
            .iter()
            .filter(|track| track.kind == sdw_domain::timeline::TrackKind::Audio)
        {
            if track.muted {
                continue;
            }
            for clip in &track.clips {
                if !clip.enabled {
                    continue;
                }
                let asset_id = clip.asset_id.ok_or_else(|| {
                    AppError::Domain(sdw_domain::DomainError::validation(format!(
                        "音频片段 {} 没有素材",
                        clip.id
                    )))
                })?;
                let asset = self
                    .assets
                    .get(&asset_id)?
                    .ok_or_else(|| AppError::not_found(format!("素材 {asset_id} 不存在")))?;
                if asset.kind != AssetKind::Audio {
                    return Err(AppError::Domain(sdw_domain::DomainError::validation(
                        format!("音频片段 {} 的素材不是音频", clip.id),
                    )));
                }
                audio.push(ComposeAudioClip {
                    rel_path: asset.rel_path,
                    start_ms: clip.start_ms,
                    duration_ms: clip.duration_ms,
                    source_in_ms: clip.source_in_ms,
                    speed: clip.speed,
                    volume: clip.volume,
                    fade_in_ms: clip.fade_in_ms,
                    fade_out_ms: clip.fade_out_ms,
                });
            }
        }

        // 字幕：文本轨道上的片段，按起点排序。
        let mut subtitles: Vec<ComposeSubtitle> = timeline
            .doc
            .tracks
            .iter()
            .filter(|track| track.kind == sdw_domain::timeline::TrackKind::Text)
            .filter(|track| !track.hidden)
            .flat_map(|track| track.clips.iter())
            .filter(|clip| clip.enabled && !clip.text.trim().is_empty())
            .map(|clip| ComposeSubtitle {
                start_ms: clip.start_ms,
                end_ms: clip.end_ms(),
                text: clip.text.clone(),
            })
            .collect();
        subtitles.sort_by_key(|subtitle| subtitle.start_ms);

        let id = Uuid::now_v7().to_string();
        let spec = ComposeSpec {
            id: id.clone(),
            project_id,
            width: timeline.doc.width,
            height: timeline.doc.height,
            fps: timeline.doc.fps,
            clips,
            overlays,
            audio,
            subtitles,
        };
        let (rel_path, size_bytes, sha256) =
            self.composer.compose(&spec).map_err(AppError::internal)?;
        let record = ExportRecord {
            id,
            project_id,
            branch_id: Some(branch.id),
            rel_path,
            size_bytes,
            sha256,
            created_at: sdw_domain::time::now_ms(),
        };
        self.exports.insert(&record)?;
        self.events
            .publish(EventTopic::Exports, Some(project_id.to_string()));
        Ok(record)
    }

    /// 生成剪映草稿包（ZIP）并写入导出记录；不依赖 ffmpeg。
    pub fn create_jianying(
        &self,
        project_id: ProjectId,
        branch_id: Option<BranchId>,
    ) -> Result<JianYingExportOutcome, AppError> {
        let project = self
            .projects
            .get(&project_id)?
            .ok_or_else(|| AppError::not_found(format!("工程 {project_id} 不存在")))?;
        let branch = self.resolve_branch(project_id, branch_id)?;
        let timeline = self
            .timelines
            .get(&project_id, &branch.id)?
            .ok_or_else(|| {
                AppError::Domain(sdw_domain::DomainError::validation(
                    "时间轴还没有保存，不能导出到剪映",
                ))
            })?;
        timeline.doc.validate()?;

        let report = self.check(project_id, Some(branch.id))?;
        for blocker in &report.blockers {
            if matches!(
                blocker.code.as_str(),
                "ffmpeg_missing" | "subtitle_font_missing"
            ) {
                continue;
            }
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                blocker.message.clone(),
            )));
        }

        let mut needed_ms: HashMap<AssetId, u64> = HashMap::new();
        for track in &timeline.doc.tracks {
            if track.hidden || track.kind == sdw_domain::timeline::TrackKind::Text {
                continue;
            }
            for clip in &track.clips {
                if !clip.enabled {
                    continue;
                }
                let Some(asset_id) = clip.asset_id else {
                    continue;
                };
                let need = clip
                    .source_in_ms
                    .saturating_add((clip.duration_ms as f64 * clip.speed).round().max(0.0) as u64);
                let entry = needed_ms.entry(asset_id).or_insert(0);
                *entry = (*entry).max(need);
            }
        }

        let id = Uuid::now_v7().to_string();
        let short_id = id.get(..8).unwrap_or(&id);
        let draft_name = jianying::sanitize_draft_name(&project.name, short_id);
        let export_dir = self.composer.export_root().map(|root| {
            root.join("exports")
                .join("jianying")
                .join(project_id.to_string())
                .join(&id)
                .join(&draft_name)
        });
        let draft_dir_str = export_dir
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned());

        let mut used_names: HashMap<String, usize> = HashMap::new();
        let mut sources: HashMap<AssetId, JianYingSource> = HashMap::new();
        let mut total_bytes = 0u64;
        for track in &timeline.doc.tracks {
            if track.hidden || track.kind == sdw_domain::timeline::TrackKind::Text {
                continue;
            }
            for clip in &track.clips {
                if !clip.enabled {
                    continue;
                }
                let Some(asset_id) = clip.asset_id else {
                    continue;
                };
                if sources.contains_key(&asset_id) {
                    continue;
                }
                let asset = self
                    .assets
                    .get(&asset_id)?
                    .ok_or_else(|| AppError::not_found(format!("素材 {asset_id} 不存在")))?;
                if asset.project_id != project_id {
                    return Err(AppError::Domain(sdw_domain::DomainError::validation(
                        format!("片段 {} 引用的素材属于其它工程", clip.id),
                    )));
                }
                let expected = match track.kind {
                    sdw_domain::timeline::TrackKind::Video => {
                        matches!(asset.kind, AssetKind::Image | AssetKind::Video)
                    }
                    sdw_domain::timeline::TrackKind::Audio => asset.kind == AssetKind::Audio,
                    sdw_domain::timeline::TrackKind::Text => true,
                };
                if !expected {
                    return Err(AppError::Domain(sdw_domain::DomainError::validation(
                        format!("片段 {} 的素材类型与轨道不匹配", clip.id),
                    )));
                }
                let trashed = self
                    .assets
                    .labels(&asset_id)
                    .map(|labels| {
                        labels
                            .iter()
                            .any(|label| label.is_active() && label.key == "trash")
                    })
                    .unwrap_or(false);
                if trashed {
                    return Err(AppError::Domain(sdw_domain::DomainError::validation(
                        format!("片段 {} 的素材在回收站里", clip.id),
                    )));
                }
                if asset.media_state == sdw_domain::asset::MediaState::Missing
                    || !self.blobs.exists(&asset.rel_path)
                {
                    return Err(AppError::Domain(sdw_domain::DomainError::validation(
                        format!("片段 {} 的素材文件缺失", clip.id),
                    )));
                }
                let bytes = self.blobs.read(&asset.rel_path).map_err(|error| {
                    AppError::Domain(sdw_domain::DomainError::validation(format!(
                        "读取素材失败: {error}"
                    )))
                })?;
                total_bytes = total_bytes.saturating_add(bytes.len() as u64);
                if total_bytes > MAX_JIANYING_MEDIA_BYTES {
                    return Err(AppError::Domain(sdw_domain::DomainError::validation(
                        "剪映草稿包媒体超过 512 MB；请先精简分支或分批导出",
                    )));
                }
                let extension = media_extension(&asset.rel_path);
                let stem = clip_media_stem(&clip.label, &asset.rel_path, &extension);
                let count = used_names.entry(format!("{stem}.{extension}")).or_insert(0);
                *count += 1;
                let file_name = if *count == 1 {
                    format!("{stem}.{extension}")
                } else {
                    format!("{stem}-{count}.{extension}")
                };
                let media_path = match &export_dir {
                    Some(dir) => dir
                        .join("media")
                        .join(&file_name)
                        .to_string_lossy()
                        .into_owned(),
                    None => format!("media/{file_name}"),
                };
                let duration_ms = needed_ms.get(&asset_id).copied().unwrap_or(1).max(1);
                sources.insert(
                    asset_id,
                    JianYingSource {
                        kind: asset.kind,
                        file_name,
                        media_path,
                        duration_ms,
                        bytes,
                    },
                );
            }
        }

        let bundle = jianying::build_draft(
            &draft_name,
            &timeline.doc,
            sources,
            draft_dir_str.as_deref(),
        )?;
        let mut warnings: Vec<String> = report
            .warnings
            .iter()
            .map(|item| item.message.clone())
            .collect();
        warnings.extend(bundle.warnings.iter().cloned());
        if export_dir.is_some() {
            let base_rel = format!("exports/jianying/{project_id}/{id}/{draft_name}");
            for media in &bundle.media {
                self.composer
                    .write_export(
                        &format!("{base_rel}/media/{}", media.file_name),
                        &media.bytes,
                    )
                    .map_err(AppError::internal)?;
            }
            let draft_bytes = serde_json::to_vec_pretty(&bundle.draft_content)
                .map_err(|error| AppError::internal(error.to_string()))?;
            for name in ["draft_info.json", "draft_content.json"] {
                self.composer
                    .write_export(&format!("{base_rel}/{name}"), &draft_bytes)
                    .map_err(AppError::internal)?;
            }
            self.composer
                .write_export(
                    &format!("{base_rel}/draft_meta_info.json"),
                    &serde_json::to_vec_pretty(&bundle.draft_meta_info)
                        .map_err(|error| AppError::internal(error.to_string()))?,
                )
                .map_err(AppError::internal)?;
            self.composer
                .write_export(&format!("{base_rel}/README.txt"), bundle.readme.as_bytes())
                .map_err(AppError::internal)?;
        }

        let zip_bytes = jianying::package_zip(&bundle)?;
        let rel_path = format!("exports/jianying/{project_id}/{id}.zip");
        self.composer
            .write_export(&rel_path, &zip_bytes)
            .map_err(AppError::internal)?;
        let record = ExportRecord {
            id,
            project_id,
            branch_id: Some(branch.id),
            rel_path,
            size_bytes: zip_bytes.len() as u64,
            sha256: hex_sha256(&zip_bytes),
            created_at: sdw_domain::time::now_ms(),
        };
        self.exports.insert(&record)?;
        self.events
            .publish(EventTopic::Exports, Some(project_id.to_string()));
        Ok(JianYingExportOutcome {
            record,
            draft_name: bundle.draft_name,
            draft_dir: export_dir.map(|path| path.to_string_lossy().into_owned()),
            duration_ms: bundle.duration_ms,
            clip_count: bundle.clip_count,
            warnings,
        })
    }

    /// 白模运镜：把按顺序导出的帧合成为 MP4，并作为视频素材入库。
    ///
    /// 只接受本工程内的图片素材；帧序即传入顺序，每帧等长 `1000/fps` 毫秒。
    #[allow(clippy::too_many_arguments)]
    pub fn compose_sequence_video(
        &self,
        project_id: ProjectId,
        frame_ids: &[AssetId],
        fps: u32,
        width: u32,
        height: u32,
        channel: &str,
        revision: Option<i64>,
    ) -> Result<SequenceVideoOutcome, AppError> {
        self.projects
            .get(&project_id)?
            .ok_or_else(|| AppError::not_found(format!("工程 {project_id} 不存在")))?;
        if frame_ids.len() < 2 {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "合成视频至少需要 2 帧",
            )));
        }
        if frame_ids.len() > MAX_SEQUENCE_FRAMES {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                format!("一次最多合成 {MAX_SEQUENCE_FRAMES} 帧"),
            )));
        }
        if !(1..=60).contains(&fps) {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "合成帧率必须在 1..=60 之间",
            )));
        }
        if !(64..=3840).contains(&width) || !(64..=3840).contains(&height) {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "视频尺寸必须在 64..=3840 之间",
            )));
        }
        if !width.is_multiple_of(2) || !height.is_multiple_of(2) {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "视频宽高必须是偶数（H.264 要求）",
            )));
        }
        if !matches!(channel, "rgb" | "depth" | "normal") {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "出图通道只能是 rgb / depth / normal",
            )));
        }
        let mut frames = Vec::with_capacity(frame_ids.len());
        let mut unique = std::collections::HashSet::new();
        let mut total_bytes = 0u64;
        for id in frame_ids {
            let asset = self
                .assets
                .get(id)?
                .ok_or_else(|| AppError::not_found(format!("素材 {id} 不存在")))?;
            if asset.project_id != project_id {
                return Err(AppError::Domain(sdw_domain::DomainError::validation(
                    format!("素材 {id} 不属于该工程"),
                )));
            }
            if asset.kind != AssetKind::Image {
                return Err(AppError::Domain(sdw_domain::DomainError::validation(
                    format!("素材 {id} 不是图片，不能作为运镜帧"),
                )));
            }
            if !unique.insert(asset.rel_path.clone()) {
                return Err(AppError::Domain(sdw_domain::DomainError::validation(
                    "运镜帧不能重复",
                )));
            }
            total_bytes = total_bytes.saturating_add(asset.size_bytes);
            if total_bytes > MAX_SEQUENCE_BYTES {
                return Err(AppError::Domain(sdw_domain::DomainError::validation(
                    "运镜帧总大小超过 512MB",
                )));
            }
            frames.push(asset.rel_path);
        }

        let bytes = self
            .composer
            .compose_frames(&FrameSequenceSpec {
                project_id,
                width,
                height,
                fps,
                frames,
            })
            .map_err(AppError::internal)?;
        let outcome = self
            .asset_service
            .import(project_id, "blockout-sequence.mp4", &bytes)?;

        let duration_ms = frame_ids.len() as u64 * 1000 / fps as u64;
        let mut labels = vec![
            ("origin".to_string(), "blockout".to_string()),
            ("blockout_anim".to_string(), "sequence".to_string()),
            ("blockout_channel".to_string(), channel.to_string()),
            ("blockout_fps".to_string(), fps.to_string()),
            ("blockout_frames".to_string(), frame_ids.len().to_string()),
            ("blockout_duration_ms".to_string(), duration_ms.to_string()),
        ];
        if let Some(revision) = revision.filter(|value| *value > 0) {
            labels.push(("blockout_revision".to_string(), revision.to_string()));
        }
        let existing = self.asset_service.labels(outcome.asset.id)?;
        for (key, value) in labels {
            if existing
                .iter()
                .any(|label| label.key == key && label.value == value)
            {
                continue;
            }
            self.asset_service
                .add_label(outcome.asset.id, key, value, "blockout")?;
        }

        Ok(SequenceVideoOutcome {
            asset: outcome.asset,
            fps,
            frames: frame_ids.len(),
            duration_ms,
            deduplicated: outcome.deduplicated,
        })
    }

    /// 批次导出：按传入顺序逐个导出，失败只记在该项，不中断其它工程。
    pub fn create_batch(&self, project_ids: &[ProjectId]) -> Result<BatchExportOutcome, AppError> {
        if project_ids.is_empty() {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "批次导出至少需要一个工程",
            )));
        }
        if project_ids.len() > MAX_BATCH_EXPORTS {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                format!("一次最多导出 {MAX_BATCH_EXPORTS} 个工程"),
            )));
        }
        let mut unique = std::collections::HashSet::new();
        for id in project_ids {
            if !unique.insert(*id) {
                return Err(AppError::Domain(sdw_domain::DomainError::validation(
                    format!("工程 {id} 重复出现"),
                )));
            }
        }
        let mut items = Vec::with_capacity(project_ids.len());
        for project_id in project_ids {
            match self.create(*project_id, None) {
                Ok(record) => items.push(BatchExportItem {
                    project_id: *project_id,
                    export: Some(record),
                    error: None,
                }),
                Err(error) => items.push(BatchExportItem {
                    project_id: *project_id,
                    export: None,
                    error: Some(error.to_string()),
                }),
            }
        }
        let ok_count = items.iter().filter(|item| item.export.is_some()).count();
        let failed_count = items.len() - ok_count;
        Ok(BatchExportOutcome {
            items,
            ok_count,
            failed_count,
        })
    }

    pub fn list(&self, project_id: ProjectId) -> Result<Vec<ExportRecord>, AppError> {
        self.projects
            .get(&project_id)?
            .ok_or_else(|| AppError::not_found(format!("工程 {project_id} 不存在")))?;
        let records = self.exports.list(&project_id)?;
        let Some(root) = self.composer.export_root() else {
            return Ok(records);
        };
        Ok(records
            .into_iter()
            .filter(|record| root.join(&record.rel_path).is_file())
            .collect())
    }

    pub fn get(&self, id: &str) -> Result<ExportRecord, AppError> {
        self.exports
            .get(id)?
            .ok_or_else(|| AppError::not_found(format!("导出记录 {id} 不存在")))
    }

    /// 导出根目录（`$SDW_HOME/exports`）；远程/内存合成器返回 `None`。
    pub fn export_directory(&self) -> Option<String> {
        self.composer.export_root().map(|root| {
            let path = root.join("exports");
            std::path::absolute(&path)
                .unwrap_or(path)
                .to_string_lossy()
                .into_owned()
        })
    }

    /// 某条导出记录的本机绝对路径，供桌面端在文件管理器中定位。
    pub fn file_path_for(&self, record: &ExportRecord) -> Option<String> {
        let root = self.composer.export_root()?;
        let path = root.join(&record.rel_path);
        if !path.is_file() {
            return None;
        }
        Some(
            std::path::absolute(&path)
                .unwrap_or(path)
                .to_string_lossy()
                .into_owned(),
        )
    }

    pub fn file(&self, id: &str) -> Result<ExportFile, AppError> {
        let record = self.get(id)?;
        let bytes = self
            .composer
            .read(&record.rel_path)
            .map_err(AppError::internal)?;
        Ok(ExportFile { record, bytes })
    }
}

fn directory_size(root: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(directory) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                stack.push(entry.path());
            } else if kind.is_file() {
                total = total.saturating_add(entry.metadata().map(|meta| meta.len()).unwrap_or(0));
            }
        }
    }
    total
}

fn media_extension(rel_path: &str) -> String {
    let extension = rel_path
        .rsplit_once('.')
        .map(|(_, ext)| ext)
        .unwrap_or("bin");
    let cleaned: String = extension
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .take(12)
        .collect();
    if cleaned.is_empty() {
        "bin".into()
    } else {
        cleaned.to_ascii_lowercase()
    }
}

fn clip_media_stem(label: &str, rel_path: &str, extension: &str) -> String {
    let suffix = format!(".{extension}");
    let raw = if label.trim().is_empty() {
        rel_path
            .rsplit('/')
            .next()
            .unwrap_or(rel_path)
            .trim_end_matches(&suffix)
    } else {
        label.trim().trim_end_matches(&suffix)
    };
    let mut stem = String::new();
    for ch in raw.chars() {
        if ch.is_alphanumeric() || matches!(ch, '-' | '_') {
            stem.push(ch);
        } else if !stem.ends_with('_') {
            stem.push('_');
        }
        if stem.chars().count() >= 48 {
            break;
        }
    }
    let stem = stem.trim_matches('_');
    if stem.is_empty() {
        "media".into()
    } else {
        stem.to_string()
    }
}

fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}
