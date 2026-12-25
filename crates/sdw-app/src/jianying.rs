//! 剪映草稿生成：把时间轴映射成 `draft_info.json` / `draft_content.json`
//! + `draft_meta_info.json` + 媒体包。
//!
//! 这里只生成数据与 ZIP，不直接读写文件系统。媒体文件的最终绝对路径由调用方
//! 通过 `JianYingSource::media_path` 注入，这样同一台机器上的剪映可以直接打开。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Cursor, Write};

use serde_json::{json, Map, Value};
use uuid::Uuid;

use sdw_domain::asset::AssetKind;
use sdw_domain::ids::AssetId;
use sdw_domain::timeline::{TimelineClip, TimelineDoc, TrackKind, TransitionKind};

use crate::error::AppError;

const DRAFT_CONTENT_TEMPLATE: &str = include_str!("../assets/jianying_draft_content.json");
const DRAFT_META_TEMPLATE: &str = include_str!("../assets/jianying_draft_meta_info.json");

/// 单个剪映草稿包最多携带 512 MB 媒体，避免一次性占满内存/磁盘。
pub const MAX_JIANYING_MEDIA_BYTES: u64 = 512 * 1024 * 1024;
const IMAGE_MATERIAL_DURATION_US: u64 = 10_800_000_000;

pub struct JianYingSource {
    pub kind: AssetKind,
    pub file_name: String,
    pub media_path: String,
    pub duration_ms: u64,
    pub bytes: Vec<u8>,
}

pub struct JianYingMediaFile {
    pub file_name: String,
    pub bytes: Vec<u8>,
}

pub struct JianYingBundle {
    pub draft_name: String,
    pub draft_content: Value,
    pub draft_meta_info: Value,
    pub readme: String,
    pub warnings: Vec<String>,
    pub duration_ms: u64,
    pub clip_count: usize,
    pub media: Vec<JianYingMediaFile>,
}

fn next_id() -> String {
    Uuid::new_v4().simple().to_string()
}

fn draft_id() -> String {
    Uuid::new_v4().hyphenated().to_string().to_uppercase()
}

fn draft_material_records(document: &Value, now_us: u64) -> Vec<Value> {
    let mut records = Vec::new();
    for (kind, is_audio) in [("videos", false), ("audios", true)] {
        let Some(materials) = document
            .pointer(&format!("/materials/{kind}"))
            .and_then(Value::as_array)
        else {
            continue;
        };
        for material in materials {
            let Some(path) = material.get("path").and_then(Value::as_str) else {
                continue;
            };
            if path.trim().is_empty() {
                continue;
            }
            let name = material
                .get(if is_audio { "name" } else { "material_name" })
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .or_else(|| {
                    std::path::Path::new(path)
                        .file_name()
                        .and_then(|value| value.to_str())
                })
                .unwrap_or(path);
            let media_type = if is_audio {
                "music"
            } else {
                material
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("video")
            };
            let now_secs = now_us / 1_000_000;
            records.push(json!({
                "create_time": now_secs,
                "duration": material.get("duration").and_then(Value::as_u64).unwrap_or(0),
                "extra_info": name,
                "file_Path": path,
                "height": material.get("height").and_then(Value::as_u64).unwrap_or(0),
                "id": Uuid::new_v4().hyphenated().to_string(),
                "import_time": now_secs,
                "import_time_ms": now_us,
                "item_source": 1,
                "md5": "",
                "metetype": media_type,
                "roughcut_time_range": { "duration": -1, "start": -1 },
                "sub_time_range": { "duration": -1, "start": -1 },
                "type": 0,
                "width": material.get("width").and_then(Value::as_u64).unwrap_or(0),
            }));
        }
    }
    records
}

pub fn sanitize_draft_name(project_name: &str, short_id: &str) -> String {
    let mut out = String::new();
    for ch in project_name.trim().chars() {
        if ch.is_alphanumeric() || matches!(ch, '-' | '_') {
            out.push(ch);
        } else if !out.ends_with('_') {
            out.push('_');
        }
        if out.chars().count() >= 40 {
            break;
        }
    }
    let out = out.trim_matches('_');
    let base = if out.is_empty() { "SDWorkflow" } else { out };
    format!("{base}_{short_id}")
}

pub fn is_safe_part(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 120
        && !value.starts_with('.')
        && !value.contains('/')
        && !value.contains('\\')
        && !value.chars().any(|ch| ch.is_control())
}

fn timerange(start: u64, duration: u64) -> Value {
    json!({
        "start": start,
        "duration": duration,
    })
}

fn default_clip_settings(transform: Option<&sdw_domain::timeline::ClipTransform>) -> Value {
    let x = transform.map(|value| value.x).unwrap_or(0.0);
    let y = transform.map(|value| value.y).unwrap_or(0.0);
    let scale = transform.map(|value| value.scale).unwrap_or(1.0);
    let alpha = transform.map(|value| value.opacity).unwrap_or(1.0);
    json!({
        "alpha": alpha,
        "flip": {
            "horizontal": false,
            "vertical": false,
        },
        "rotation": 0.0,
        "scale": {
            "x": scale,
            "y": scale,
        },
        "transform": {
            "x": x * 2.0,
            "y": y * 2.0,
        },
    })
}

fn keyframe(time_offset: u64, value: f64) -> Value {
    json!({
        "curveType": "Line",
        "graphID": "",
        "left_control": { "x": 0.0, "y": 0.0 },
        "right_control": { "x": 0.0, "y": 0.0 },
        "id": next_id(),
        "time_offset": time_offset,
        "values": [value],
    })
}

fn alpha_keyframes(clip: &TimelineClip, base_alpha: f64) -> Vec<Value> {
    if clip.fade_in_ms == 0 && clip.fade_out_ms == 0 {
        return Vec::new();
    }
    let duration_us = clip.duration_ms.saturating_mul(1000);
    let fade_in_us = clip.fade_in_ms.saturating_mul(1000).min(duration_us);
    let fade_out_us = clip.fade_out_ms.saturating_mul(1000).min(duration_us);
    let mut points = BTreeMap::new();
    if fade_in_us > 0 {
        points.insert(0, 0.0);
        points.insert(fade_in_us, base_alpha);
    }
    if fade_out_us > 0 {
        points.insert(duration_us.saturating_sub(fade_out_us), base_alpha);
        points.insert(duration_us, 0.0);
    }
    let list = points
        .into_iter()
        .map(|(offset, value)| keyframe(offset, value))
        .collect::<Vec<_>>();
    vec![json!({
        "id": next_id(),
        "keyframe_list": list,
        "material_id": "",
        "property_type": "KFTypeAlpha",
    })]
}

fn base_segment(
    material_id: &str,
    target: Value,
    source: Value,
    speed: f64,
    volume: f64,
    extra_refs: Vec<String>,
    render_index: usize,
) -> Map<String, Value> {
    let value = json!({
        "enable_adjust": true,
        "enable_color_correct_adjust": false,
        "enable_color_curves": true,
        "enable_color_match_adjust": false,
        "enable_color_wheels": true,
        "enable_lut": true,
        "enable_smart_color_adjust": false,
        "last_nonzero_volume": 1.0,
        "reverse": false,
        "track_attribute": 0,
        "track_render_index": 0,
        "visible": true,
        "id": next_id(),
        "material_id": material_id,
        "target_timerange": target,
        "source_timerange": source,
        "speed": speed,
        "volume": volume,
        "extra_material_refs": extra_refs,
        "is_tone_modify": false,
        "common_keyframes": [],
        "keyframe_refs": [],
        "render_index": render_index,
    });
    value.as_object().cloned().unwrap_or_default()
}

fn source_range_us(clip: &TimelineClip) -> u64 {
    let source_ms = clip
        .source_in_ms
        .saturating_add((clip.duration_ms as f64 * clip.speed).round().max(0.0) as u64);
    source_ms.saturating_mul(1000)
}

fn text_material(clip: &TimelineClip) -> Value {
    let chars = clip.text.chars().count();
    let content = json!({
        "styles": [{
            "fill": {
                "alpha": 1.0,
                "content": {
                    "render_type": "solid",
                    "solid": {
                        "alpha": 1.0,
                        "color": [1.0, 1.0, 1.0],
                    },
                },
            },
            "range": [0, chars],
            "size": 8.0,
            "bold": false,
            "italic": false,
            "underline": false,
            "strokes": [],
        }],
        "text": clip.text,
    });
    let content = serde_json::to_string(&content).unwrap_or_else(|_| "{}".into());
    json!({
        "id": next_id(),
        "content": content,
        "typesetting": 0,
        "alignment": 1,
        "letter_spacing": 0.0,
        "line_spacing": 0.02,
        "line_feed": 1,
        "line_max_width": 0.82,
        "force_apply_line_max_width": false,
        "check_flag": 7,
        "type": "text",
        "global_alpha": 1.0,
    })
}

fn current_os() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    }
}

fn add_video_material(
    materials: &mut Vec<Value>,
    ids: &mut HashMap<AssetId, String>,
    asset_id: AssetId,
    source: &JianYingSource,
    needed_ms: u64,
    timeline: &TimelineDoc,
) -> String {
    if let Some(id) = ids.get(&asset_id) {
        return id.clone();
    }
    let id = next_id();
    let duration_us = if source.kind == AssetKind::Image {
        IMAGE_MATERIAL_DURATION_US
    } else {
        source
            .duration_ms
            .max(needed_ms)
            .max(1)
            .saturating_mul(1000)
    };
    let local_material_id = id.clone();
    materials.push(json!({
        "audio_fade": null,
        "category_id": "",
        "category_name": "local",
        "check_flag": 63487,
        "crop": {
            "lower_left_x": 0.0,
            "lower_left_y": 1.0,
            "lower_right_x": 1.0,
            "lower_right_y": 1.0,
            "upper_left_x": 0.0,
            "upper_left_y": 0.0,
            "upper_right_x": 1.0,
            "upper_right_y": 0.0,
        },
        "crop_ratio": "free",
        "crop_scale": 1.0,
        "duration": duration_us,
        "height": timeline.height,
        "id": id,
        "local_material_id": local_material_id,
        "material_id": id,
        "material_name": source.file_name,
        "media_path": "",
        "path": source.media_path,
        "type": if source.kind == AssetKind::Image { "photo" } else { "video" },
        "width": timeline.width,
    }));
    ids.insert(asset_id, id.clone());
    id
}

fn add_audio_material(
    materials: &mut Vec<Value>,
    ids: &mut HashMap<AssetId, String>,
    asset_id: AssetId,
    source: &JianYingSource,
    needed_ms: u64,
) -> String {
    if let Some(id) = ids.get(&asset_id) {
        return id.clone();
    }
    let id = next_id();
    let duration_us = source
        .duration_ms
        .max(needed_ms)
        .max(1)
        .saturating_mul(1000);
    materials.push(json!({
        "app_id": 0,
        "category_id": "",
        "category_name": "local",
        "check_flag": 3,
        "copyright_limit_type": "none",
        "duration": duration_us,
        "effect_id": "",
        "formula_id": "",
        "id": id,
        "local_material_id": id,
        "music_id": id,
        "name": source.file_name,
        "path": source.media_path,
        "source_platform": 0,
        "type": "extract_music",
        "wave_points": [],
    }));
    ids.insert(asset_id, id.clone());
    id
}

fn add_speed(materials: &mut Vec<Value>, speed: f64) -> String {
    let id = next_id();
    materials.push(json!({
        "curve_speed": null,
        "id": id,
        "mode": 0,
        "speed": speed,
        "type": "speed",
    }));
    id
}

fn add_audio_fade(materials: &mut Vec<Value>, clip: &TimelineClip) -> Option<String> {
    if clip.fade_in_ms == 0 && clip.fade_out_ms == 0 {
        return None;
    }
    let id = next_id();
    materials.push(json!({
        "id": id,
        "fade_in_duration": clip.fade_in_ms.saturating_mul(1000),
        "fade_out_duration": clip.fade_out_ms.saturating_mul(1000),
        "fade_type": 0,
        "type": "audio_fade",
    }));
    Some(id)
}

fn skipped_hidden(track: &sdw_domain::timeline::TimelineTrack) -> usize {
    track.clips.iter().filter(|clip| clip.enabled).count()
}

pub fn build_draft(
    draft_name: &str,
    timeline: &TimelineDoc,
    sources: HashMap<AssetId, JianYingSource>,
    draft_dir: Option<&str>,
) -> Result<JianYingBundle, AppError> {
    timeline.validate()?;
    if !is_safe_part(draft_name) {
        return Err(AppError::Domain(sdw_domain::DomainError::validation(
            "剪映草稿名称不合法",
        )));
    }
    for source in sources.values() {
        if !is_safe_part(&source.file_name) {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "剪映媒体文件名不合法",
            )));
        }
    }

    let mut material_durations: HashMap<AssetId, u64> = HashMap::new();
    for track in &timeline.tracks {
        if track.hidden {
            continue;
        }
        for clip in &track.clips {
            if !clip.enabled || track.kind == TrackKind::Text {
                continue;
            }
            if let Some(asset_id) = clip.asset_id {
                let need = clip
                    .source_in_ms
                    .saturating_add((clip.duration_ms as f64 * clip.speed).round().max(0.0) as u64);
                let entry = material_durations.entry(asset_id).or_insert(0);
                *entry = (*entry).max(need);
            }
        }
    }

    let mut materials_videos = Vec::new();
    let mut materials_audios = Vec::new();
    let mut materials_texts = Vec::new();
    let mut materials_speeds = Vec::new();
    let mut materials_audio_fades = Vec::new();
    let mut video_material_ids = HashMap::new();
    let mut audio_material_ids = HashMap::new();
    let mut tracks = Vec::new();
    let mut used_assets = HashSet::new();
    let mut duration_us = 0u64;
    let mut clip_count = 0usize;
    let mut skipped_disabled = 0usize;
    let mut skipped_hidden_count = 0usize;
    let mut unsupported_transitions = 0usize;
    let mut ignored_main_transforms = 0usize;

    for track in &timeline.tracks {
        if track.hidden {
            skipped_hidden_count += skipped_hidden(track);
            continue;
        }
        let track_type = match track.kind {
            TrackKind::Video => "video",
            TrackKind::Audio => "audio",
            TrackKind::Text => "text",
        };
        let mut segments = Vec::new();
        let mut first_video_track = true;
        if track.kind == TrackKind::Video {
            first_video_track = !tracks
                .iter()
                .any(|item: &Value| item.get("type").and_then(Value::as_str) == Some("video"));
        }
        let render_index = tracks.len();
        for clip in &track.clips {
            if !clip.enabled {
                skipped_disabled += 1;
                continue;
            }
            let target = timerange(
                clip.start_ms.saturating_mul(1000),
                clip.duration_ms.saturating_mul(1000),
            );
            let end_us = clip.end_ms().saturating_mul(1000);
            duration_us = duration_us.max(end_us);
            clip_count += 1;

            match track.kind {
                TrackKind::Video => {
                    let asset_id = clip.asset_id.ok_or_else(|| {
                        AppError::Domain(sdw_domain::DomainError::validation(format!(
                            "片段 {} 没有素材",
                            clip.id
                        )))
                    })?;
                    let source = sources.get(&asset_id).ok_or_else(|| {
                        AppError::Domain(sdw_domain::DomainError::validation(format!(
                            "片段 {} 的素材不存在",
                            clip.id
                        )))
                    })?;
                    if !matches!(source.kind, AssetKind::Image | AssetKind::Video) {
                        return Err(AppError::Domain(sdw_domain::DomainError::validation(
                            format!("片段 {} 不是图片/视频素材", clip.id),
                        )));
                    }
                    used_assets.insert(asset_id);
                    let material_id = add_video_material(
                        &mut materials_videos,
                        &mut video_material_ids,
                        asset_id,
                        source,
                        material_durations.get(&asset_id).copied().unwrap_or(0),
                        timeline,
                    );
                    let speed_id = add_speed(&mut materials_speeds, clip.speed);
                    let extra_refs = vec![speed_id];
                    if let Some(transition) = &clip.transition {
                        if transition.kind != TransitionKind::Cut && transition.duration_ms > 0 {
                            unsupported_transitions += 1;
                        }
                    }
                    let transform = clip.transform.as_ref();
                    if transform.is_some() && first_video_track {
                        ignored_main_transforms += 1;
                    }
                    let base_alpha = transform.map(|value| value.opacity).unwrap_or(1.0);
                    let mut segment = base_segment(
                        &material_id,
                        target,
                        timerange(
                            clip.source_in_ms.saturating_mul(1000),
                            source_range_us(clip),
                        ),
                        clip.speed,
                        clip.volume,
                        extra_refs,
                        render_index,
                    );
                    segment.insert(
                        "clip".into(),
                        if first_video_track {
                            default_clip_settings(None)
                        } else {
                            default_clip_settings(transform)
                        },
                    );
                    segment.insert("uniform_scale".into(), json!({ "on": true, "value": 1.0 }));
                    segment.insert(
                        "common_keyframes".into(),
                        Value::Array(alpha_keyframes(clip, base_alpha)),
                    );
                    segment.insert(
                        "hdr_settings".into(),
                        json!({ "intensity": 1.0, "mode": 1, "nits": 1000 }),
                    );
                    segments.push(Value::Object(segment));
                }
                TrackKind::Audio => {
                    let asset_id = clip.asset_id.ok_or_else(|| {
                        AppError::Domain(sdw_domain::DomainError::validation(format!(
                            "音频片段 {} 没有素材",
                            clip.id
                        )))
                    })?;
                    let source = sources.get(&asset_id).ok_or_else(|| {
                        AppError::Domain(sdw_domain::DomainError::validation(format!(
                            "音频片段 {} 的素材不存在",
                            clip.id
                        )))
                    })?;
                    if source.kind != AssetKind::Audio {
                        return Err(AppError::Domain(sdw_domain::DomainError::validation(
                            format!("音频片段 {} 不是音频素材", clip.id),
                        )));
                    }
                    used_assets.insert(asset_id);
                    let material_id = add_audio_material(
                        &mut materials_audios,
                        &mut audio_material_ids,
                        asset_id,
                        source,
                        material_durations.get(&asset_id).copied().unwrap_or(0),
                    );
                    let speed_id = add_speed(&mut materials_speeds, clip.speed);
                    let mut extra_refs = vec![speed_id];
                    if let Some(fade_id) = add_audio_fade(&mut materials_audio_fades, clip) {
                        extra_refs.push(fade_id);
                    }
                    let mut segment = base_segment(
                        &material_id,
                        target,
                        timerange(
                            clip.source_in_ms.saturating_mul(1000),
                            source_range_us(clip),
                        ),
                        clip.speed,
                        clip.volume,
                        extra_refs,
                        render_index,
                    );
                    segment.insert("clip".into(), Value::Null);
                    segment.insert("hdr_settings".into(), Value::Null);
                    segments.push(Value::Object(segment));
                }
                TrackKind::Text => {
                    if clip.text.trim().is_empty() {
                        continue;
                    }
                    let material = text_material(clip);
                    let material_id = material
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    materials_texts.push(material);
                    let speed_id = add_speed(&mut materials_speeds, 1.0);
                    let mut segment = base_segment(
                        &material_id,
                        target,
                        Value::Null,
                        1.0,
                        1.0,
                        vec![speed_id],
                        render_index,
                    );
                    segment.insert(
                        "clip".into(),
                        default_clip_settings(clip.transform.as_ref()),
                    );
                    segment.insert("uniform_scale".into(), json!({ "on": true, "value": 1.0 }));
                    segments.push(Value::Object(segment));
                }
            }
        }
        if segments.is_empty() {
            continue;
        }
        tracks.push(json!({
            "attribute": if track.kind == TrackKind::Audio && track.muted { 1 } else { 0 },
            "flag": 0,
            "id": next_id(),
            "is_default_name": false,
            "name": match track.kind {
                TrackKind::Video if first_video_track => "主轨",
                TrackKind::Video => "叠加",
                TrackKind::Audio => "音频",
                TrackKind::Text => "字幕",
            },
            "segments": segments,
            "type": track_type,
        }));
    }

    if clip_count == 0 {
        return Err(AppError::Domain(sdw_domain::DomainError::validation(
            "时间轴没有可导出的片段",
        )));
    }

    let mut warnings = Vec::new();
    if skipped_hidden_count > 0 {
        warnings.push(format!("已跳过 {skipped_hidden_count} 个隐藏轨道片段"));
    }
    if skipped_disabled > 0 {
        warnings.push(format!("已跳过 {skipped_disabled} 个禁用片段"));
    }
    if unsupported_transitions > 0 {
        warnings.push(format!(
            "{unsupported_transitions} 个片段转场已按硬切处理（剪映转场资源需在剪映内选择）"
        ));
    }
    if ignored_main_transforms > 0 {
        warnings.push(format!(
            "{ignored_main_transforms} 个主轨片段变换未写入剪映草稿"
        ));
    }

    let draft_id = draft_id();
    let now_secs = sdw_domain::time::now_ms().max(0) as u64 / 1000;
    let now_us = now_secs.saturating_mul(1_000_000);
    let mut draft_content: Value = serde_json::from_str(DRAFT_CONTENT_TEMPLATE)
        .map_err(|error| AppError::internal(format!("内置剪映草稿模板损坏: {error}")))?;
    let platform_os = current_os();
    if let Some(platform) = draft_content
        .get_mut("last_modified_platform")
        .and_then(Value::as_object_mut)
    {
        platform.insert("os".into(), json!(platform_os));
    }
    if let Some(platform) = draft_content
        .get_mut("platform")
        .and_then(Value::as_object_mut)
    {
        platform.insert("os".into(), json!(platform_os));
    }
    let object = draft_content
        .as_object_mut()
        .ok_or_else(|| AppError::internal("内置剪映草稿模板不是对象"))?;
    object.insert(
        "canvas_config".into(),
        json!({
            "height": timeline.height,
            "ratio": "original",
            "width": timeline.width,
        }),
    );
    object.insert("duration".into(), json!(duration_us));
    object.insert("fps".into(), json!(timeline.fps as f64));
    object.insert("create_time".into(), json!(now_secs));
    object.insert("id".into(), json!(&draft_id));
    object.insert("name".into(), json!(draft_name));
    object.insert("tracks".into(), Value::Array(tracks));
    object.insert("update_time".into(), json!(now_secs));
    if let Some(materials) = object.get_mut("materials").and_then(Value::as_object_mut) {
        materials.insert("videos".into(), Value::Array(materials_videos));
        materials.insert("audios".into(), Value::Array(materials_audios));
        materials.insert("texts".into(), Value::Array(materials_texts));
        materials.insert("speeds".into(), Value::Array(materials_speeds));
        materials.insert("audio_fades".into(), Value::Array(materials_audio_fades));
    }

    let total_material_bytes = sources
        .values()
        .map(|source| source.bytes.len() as u64)
        .sum::<u64>();
    let material_records = draft_material_records(&draft_content, now_us);
    let mut draft_meta_info: Value = serde_json::from_str(DRAFT_META_TEMPLATE)
        .map_err(|error| AppError::internal(format!("内置剪映草稿元信息模板损坏: {error}")))?;
    if let Some(meta) = draft_meta_info.as_object_mut() {
        let draft_dir = draft_dir.unwrap_or("");
        let draft_document = if cfg!(target_os = "windows") {
            "draft_content.json"
        } else {
            "draft_info.json"
        };
        meta.insert("draft_fold_path".into(), json!(draft_dir));
        meta.insert("draft_id".into(), json!(&draft_id));
        meta.insert(
            "draft_json_file".into(),
            json!(if draft_dir.is_empty() {
                String::new()
            } else {
                format!("{draft_dir}/{draft_document}")
            }),
        );
        meta.insert("draft_name".into(), json!(draft_name));
        meta.insert(
            "draft_root_path".into(),
            json!(std::path::Path::new(draft_dir)
                .parent()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default()),
        );
        meta.insert(
            "draft_timeline_materials_size".into(),
            json!(total_material_bytes),
        );
        meta.insert("streaming_edit_draft_ready".into(), json!(true));
        meta.insert("tm_draft_create".into(), json!(now_us));
        meta.insert("tm_draft_modified".into(), json!(now_us));
        meta.insert("tm_duration".into(), json!(duration_us));
        if let Some(groups) = meta
            .get_mut("draft_materials")
            .and_then(Value::as_array_mut)
        {
            if let Some(group) = groups
                .iter_mut()
                .find(|group| group.get("type").and_then(Value::as_u64) == Some(0))
            {
                group["value"] = Value::Array(material_records);
            } else {
                groups.insert(0, json!({ "type": 0, "value": material_records }));
            }
        } else {
            meta.insert(
                "draft_materials".into(),
                json!([{ "type": 0, "value": material_records }]),
            );
        }
    }

    let duration_ms = duration_us / 1000;
    let readme = format!(
        "SDWorkflow → 剪映草稿包\n\n\
1. 解压整个文件夹（不要只拖出草稿 JSON），保持 media/ 与草稿文件在同一目录。\n\
2. 把解压后的草稿文件夹复制到剪映的草稿位置：\n\
   Windows 默认：%LOCALAPPDATA%\\JianyingPro\\User Data\\Projects\\com.lveditor.draft\n\
   macOS 默认：~/Movies/JianyingPro/User Data/Projects/com.lveditor.draft\n\
   也可以在剪映「全局设置 → 草稿位置」查看实际目录。\n\
3. 重启剪映（或退出再进入任意草稿刷新列表），即可在草稿列表看到「{draft_name}」。\n\
4. 草稿内已附带 media/ 素材副本；如果剪映提示媒体丢失，请把媒体重新链接到本文件夹的 media/。\n\
5. 草稿保持画布 {width}×{height}、{fps}fps、{clips} 个片段、{duration:.1}s 主时长。\n\
6. 剪映版本差异可能导致部分字段不识别；转场/主轨变换等无法可靠映射的项已写入 warnings。\n\n\
Warnings:\n{warnings}\n",
        width = timeline.width,
        height = timeline.height,
        fps = timeline.fps,
        clips = clip_count,
        duration = duration_ms as f64 / 1000.0,
        warnings = if warnings.is_empty() {
            "- 无".to_string()
        } else {
            warnings
                .iter()
                .map(|item| format!("- {item}"))
                .collect::<Vec<_>>()
                .join("\n")
        },
    );

    let media = sources
        .into_iter()
        .filter(|(asset_id, _)| used_assets.contains(asset_id))
        .map(|(_, source)| JianYingMediaFile {
            file_name: source.file_name,
            bytes: source.bytes,
        })
        .collect();

    Ok(JianYingBundle {
        draft_name: draft_name.to_string(),
        draft_content,
        draft_meta_info,
        readme,
        warnings,
        duration_ms,
        clip_count,
        media,
    })
}

fn write_zip_file(
    zip: &mut zip::ZipWriter<Cursor<&mut Vec<u8>>>,
    path: &str,
    bytes: &[u8],
    options: zip::write::SimpleFileOptions,
) -> Result<(), AppError> {
    if !path
        .split('/')
        .all(|part| part.is_empty() || is_safe_part(part))
    {
        return Err(AppError::internal(format!("剪映包路径不安全: {path}")));
    }
    zip.start_file(path, options)
        .map_err(|error| AppError::internal(format!("剪映包写入失败: {error}")))?;
    zip.write_all(bytes)
        .map_err(|error| AppError::internal(format!("剪映包写入失败: {error}")))?;
    Ok(())
}

pub fn package_zip(bundle: &JianYingBundle) -> Result<Vec<u8>, AppError> {
    if !is_safe_part(&bundle.draft_name) {
        return Err(AppError::Domain(sdw_domain::DomainError::validation(
            "剪映草稿名称不合法",
        )));
    }
    let mut out = Vec::new();
    {
        let mut zip = zip::ZipWriter::new(Cursor::new(&mut out));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let folder = &bundle.draft_name;
        let content = serde_json::to_vec_pretty(&bundle.draft_content)
            .map_err(|error| AppError::internal(error.to_string()))?;
        for name in ["draft_info.json", "draft_content.json"] {
            write_zip_file(&mut zip, &format!("{folder}/{name}"), &content, options)?;
        }
        let meta = serde_json::to_vec_pretty(&bundle.draft_meta_info)
            .map_err(|error| AppError::internal(error.to_string()))?;
        write_zip_file(
            &mut zip,
            &format!("{folder}/draft_meta_info.json"),
            &meta,
            options,
        )?;
        write_zip_file(
            &mut zip,
            &format!("{folder}/README.txt"),
            bundle.readme.as_bytes(),
            options,
        )?;
        for media in &bundle.media {
            if !is_safe_part(&media.file_name) {
                return Err(AppError::internal(format!(
                    "剪映媒体文件名不安全: {}",
                    media.file_name
                )));
            }
            write_zip_file(
                &mut zip,
                &format!("{folder}/media/{}", media.file_name),
                &media.bytes,
                options,
            )?;
        }
        zip.finish()
            .map_err(|error| AppError::internal(format!("剪映包结束失败: {error}")))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdw_domain::timeline::{ClipTransform, TimelineClip, TimelineTrack};

    fn clip(id: &str, asset: Option<AssetId>, start_ms: u64, duration_ms: u64) -> TimelineClip {
        TimelineClip {
            id: id.into(),
            asset_id: asset,
            start_ms,
            duration_ms,
            label: id.into(),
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
        }
    }

    fn source(kind: AssetKind, name: &str) -> JianYingSource {
        JianYingSource {
            kind,
            file_name: name.into(),
            media_path: format!("/tmp/{name}"),
            duration_ms: 5000,
            bytes: vec![1, 2, 3],
        }
    }

    #[test]
    fn builds_draft_with_video_overlay_audio_text_and_transitions() {
        let video = AssetId::new();
        let overlay = AssetId::new();
        let audio = AssetId::new();
        let mut main = clip("c1", Some(video), 0, 2000);
        main.transition = Some(sdw_domain::timeline::Transition {
            kind: TransitionKind::Dissolve,
            duration_ms: 300,
        });
        main.fade_in_ms = 200;
        let mut over = clip("c2", Some(overlay), 500, 1000);
        over.transform = Some(ClipTransform {
            x: 0.25,
            y: -0.5,
            scale: 0.5,
            opacity: 0.8,
        });
        let mut aud = clip("a1", Some(audio), 0, 1500);
        aud.fade_in_ms = 100;
        let mut text = clip("t1", None, 100, 800);
        text.text = "字幕".into();
        let doc = TimelineDoc {
            fps: 24,
            width: 1280,
            height: 720,
            tracks: vec![
                TimelineTrack {
                    id: "v1".into(),
                    kind: TrackKind::Video,
                    clips: vec![main],
                    muted: false,
                    locked: false,
                    hidden: false,
                },
                TimelineTrack {
                    id: "v2".into(),
                    kind: TrackKind::Video,
                    clips: vec![over],
                    muted: false,
                    locked: false,
                    hidden: false,
                },
                TimelineTrack {
                    id: "a1".into(),
                    kind: TrackKind::Audio,
                    clips: vec![aud],
                    muted: false,
                    locked: false,
                    hidden: false,
                },
                TimelineTrack {
                    id: "t1".into(),
                    kind: TrackKind::Text,
                    clips: vec![text],
                    muted: false,
                    locked: false,
                    hidden: false,
                },
            ],
        };
        let sources = HashMap::from([
            (video, source(AssetKind::Video, "main.mp4")),
            (overlay, source(AssetKind::Image, "overlay.png")),
            (audio, source(AssetKind::Audio, "bgm.mp3")),
        ]);
        let bundle = build_draft("demo_1234", &doc, sources, Some("/tmp/draft")).unwrap();
        assert_eq!(bundle.clip_count, 4);
        assert_eq!(bundle.duration_ms, 2000);
        assert_eq!(bundle.warnings.len(), 1);
        assert_eq!(bundle.draft_content["canvas_config"]["width"], 1280);
        assert_eq!(bundle.draft_content["tracks"].as_array().unwrap().len(), 4);
        let videos = bundle.draft_content["materials"]["videos"]
            .as_array()
            .unwrap();
        assert_eq!(videos.len(), 2);
        assert_eq!(videos[1]["type"], "photo");
        assert!(videos
            .iter()
            .all(|video| !video["local_material_id"].as_str().unwrap_or("").is_empty()));
        assert_eq!(
            bundle.draft_content["id"],
            bundle.draft_meta_info["draft_id"]
        );
        let media_pool = bundle.draft_meta_info["draft_materials"]
            .as_array()
            .unwrap()
            .iter()
            .find(|group| group["type"] == 0)
            .and_then(|group| group["value"].as_array())
            .unwrap();
        assert_eq!(media_pool.len(), 3);
        assert_eq!(media_pool[0]["metetype"], "video");
        assert_eq!(media_pool[1]["metetype"], "photo");
        assert_eq!(media_pool[2]["metetype"], "music");
        let overlay_segment = &bundle.draft_content["tracks"][1]["segments"][0];
        assert_eq!(overlay_segment["clip"]["scale"]["x"], 0.5);
        assert_eq!(overlay_segment["clip"]["transform"]["x"], 0.5);
        let audio_fades = bundle.draft_content["materials"]["audio_fades"]
            .as_array()
            .unwrap();
        assert_eq!(audio_fades.len(), 1);
        let texts = bundle.draft_content["materials"]["texts"]
            .as_array()
            .unwrap();
        assert_eq!(texts.len(), 1);
        assert!(texts[0]["content"].as_str().unwrap().contains("字幕"));

        let zip = package_zip(&bundle).unwrap();
        let mut archive = zip::ZipArchive::new(Cursor::new(zip)).unwrap();
        let names = (0..archive.len())
            .map(|index| archive.by_index(index).unwrap().name().to_string())
            .collect::<Vec<_>>();
        assert!(names.contains(&"demo_1234/draft_content.json".to_string()));
        assert!(names.contains(&"demo_1234/draft_info.json".to_string()));
        assert!(names.contains(&"demo_1234/media/main.mp4".to_string()));
        assert!(names.contains(&"demo_1234/README.txt".to_string()));
    }

    #[test]
    fn rejects_unsafe_names() {
        assert!(!is_safe_part("../x"));
        assert!(!is_safe_part("a/b"));
        assert!(!is_safe_part(""));
        assert!(is_safe_part("SDWorkflow_abc_1234"));
    }
}
