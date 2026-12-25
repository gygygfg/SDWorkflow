//! 原生时间轴编辑：直接操作 `/api/v1` 的 TimelineDoc JSON，保留未知字段。
//!
//! 支持：新增视频/音频轨、把素材或字幕加入轨道、拖动移动、左右修剪、在播放头分割、
//! 删除片段、修改字幕文本与转场；所有修改都由 app 层统一压入撤销栈并保存。

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

pub const DEFAULT_CLIP_MS: i64 = 3000;
pub const MIN_CLIP_MS: i64 = 100;
pub const MAX_CLIP_MS: i64 = 24 * 60 * 60 * 1000;

static SEQ: AtomicU64 = AtomicU64::new(1);

fn new_clip_id() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("clip_{now}_{n}")
}

pub fn normalize(doc: &mut Value) {
    if !doc.is_object() {
        *doc = json!({});
    }
    let obj = doc.as_object_mut().expect("object");
    obj.entry("fps").or_insert(json!(30));
    obj.entry("width").or_insert(json!(1920));
    obj.entry("height").or_insert(json!(1080));
    if !obj.get("tracks").is_some_and(Value::is_array) {
        obj.insert("tracks".into(), json!([]));
    }
    if doc["tracks"].as_array().is_some_and(Vec::is_empty) {
        doc["tracks"] = json!([{ "id": "v1", "kind": "video", "clips": [] }]);
    }
}

pub fn tracks(doc: &Value) -> &[Value] {
    doc.get("tracks")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

pub fn duration_ms(doc: &Value) -> i64 {
    tracks(doc)
        .iter()
        .flat_map(|t| {
            t.get("clips")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        })
        .map(|c| clip_start(c) + clip_duration(c))
        .max()
        .unwrap_or(0)
}

pub fn clip_count(doc: &Value) -> usize {
    tracks(doc)
        .iter()
        .map(|t| {
            t.get("clips")
                .and_then(Value::as_array)
                .map(Vec::len)
                .unwrap_or(0)
        })
        .sum()
}

pub fn clip_start(clip: &Value) -> i64 {
    clip.get("start_ms")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0)
}

pub fn clip_duration(clip: &Value) -> i64 {
    clip.get("duration_ms")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0)
}

fn clamp_clip_timing(clip: &mut Value) {
    let duration = clip_duration(clip).max(1);
    for key in ["fade_in_ms", "fade_out_ms"] {
        if clip.get(key).and_then(Value::as_i64).unwrap_or(0) > duration {
            clip[key] = json!(duration);
        }
    }
    for field in ["transition", "effect"] {
        if let Some(item) = clip.get_mut(field).and_then(Value::as_object_mut)
            && item.get("duration_ms").and_then(Value::as_i64).unwrap_or(0) > duration
        {
            item.insert("duration_ms".into(), json!(duration));
        }
    }
}

pub fn clip_enabled(clip: &Value) -> bool {
    clip.get("enabled").and_then(Value::as_bool).unwrap_or(true)
}

pub fn clip_number(clip: &Value, key: &str, default: f64) -> f64 {
    clip.get(key).and_then(Value::as_f64).unwrap_or(default)
}

pub fn track_flag(track: &Value, key: &str) -> bool {
    track.get(key).and_then(Value::as_bool).unwrap_or(false)
}

pub fn clip_locked(doc: &Value, clip_id: &str) -> bool {
    find_clip(doc, clip_id)
        .and_then(|(ti, _)| tracks(doc).get(ti))
        .is_some_and(|track| track_flag(track, "locked"))
}

pub fn clip_label(clip: &Value) -> String {
    let text = clip.get("text").and_then(Value::as_str).unwrap_or("");
    let label = clip.get("label").and_then(Value::as_str).unwrap_or("");
    if !text.is_empty() {
        text.to_string()
    } else if !label.is_empty() {
        label.to_string()
    } else {
        "片段".to_string()
    }
}

/// 时间轴上某个时刻实际可见的视觉片段；叠加轨优先级高于主轨。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineVisual {
    pub clip_id: String,
    pub asset_id: String,
    pub source_ms: i64,
}

fn visual_from_clip(clip: &Value, at_ms: i64) -> Option<TimelineVisual> {
    let clip_id = clip.get("id").and_then(Value::as_str)?.to_string();
    let asset_id = clip
        .get("asset_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())?
        .to_string();
    let start = clip_start(clip);
    let source_in = clip
        .get("source_in_ms")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    let delta = (at_ms.max(start) - start) as f64;
    let speed = clip_number(clip, "speed", 1.0).max(0.01);
    let source_ms = source_in + (delta * speed).round().max(0.0) as i64;
    Some(TimelineVisual {
        clip_id,
        asset_id,
        source_ms,
    })
}

/// 按播放头查找当前画面：隐藏/停用轨道与片段不参与，后面的叠加轨覆盖前面的轨道。
pub fn visual_clip_at(doc: &Value, at_ms: i64) -> Option<TimelineVisual> {
    for track in tracks(doc).iter().rev() {
        if track_flag(track, "hidden") || track_kind(track) != "video" {
            continue;
        }
        for clip in track
            .get("clips")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if !clip_enabled(clip) || clip_duration(clip) <= 0 {
                continue;
            }
            let start = clip_start(clip);
            let end = start + clip_duration(clip);
            if at_ms >= start && at_ms < end {
                return visual_from_clip(clip, at_ms);
            }
        }
    }
    None
}

/// 用户明确点选某个片段时，预览该片段对应的画面（即使所在轨当前被隐藏）。
pub fn visual_clip_for_id(doc: &Value, clip_id: &str, at_ms: i64) -> Option<TimelineVisual> {
    let (track_index, _) = find_clip(doc, clip_id)?;
    let track = tracks(doc).get(track_index)?;
    if track_kind(track) != "video" {
        return None;
    }
    let clip = clip_value(doc, clip_id)?;
    visual_from_clip(&clip, at_ms)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VisualEffect {
    pub opacity: f32,
    pub scale: f32,
    pub translate_x: f32,
}

impl Default for VisualEffect {
    fn default() -> Self {
        Self {
            opacity: 1.0,
            scale: 1.0,
            translate_x: 0.0,
        }
    }
}

/// 根据时间指针计算程序特效的当前帧参数，供原生预览和 Web 预览保持一致。
pub fn clip_effect_at(doc: &Value, clip_id: &str, at_ms: i64) -> VisualEffect {
    let Some(clip) = clip_value(doc, clip_id) else {
        return VisualEffect::default();
    };
    let Some(effect) = clip.get("effect") else {
        return VisualEffect::default();
    };
    let Some(kind) = effect.get("kind").and_then(Value::as_str) else {
        return VisualEffect::default();
    };
    let clip_duration = clip_duration(&clip).max(1);
    let duration = effect
        .get("duration_ms")
        .and_then(Value::as_i64)
        .unwrap_or(400)
        .clamp(1, clip_duration);
    let params = effect.get("params");
    let local = (at_ms - clip_start(&clip)).clamp(0, clip_duration);
    let progress = (local as f64 / duration as f64).clamp(0.0, 1.0);
    let remaining = (clip_duration - local).clamp(0, clip_duration);
    let mut out = VisualEffect::default();
    match kind {
        "fade" => {
            let mut opacity: f64 = 1.0;
            if effect_direction_enabled(params.and_then(|value| value.get("in"))) {
                opacity = opacity.min(local as f64 / duration as f64);
            }
            if effect_direction_enabled(params.and_then(|value| value.get("out"))) {
                opacity = opacity.min(remaining as f64 / duration as f64);
            }
            out.opacity = opacity.clamp(0.0, 1.0) as f32;
        }
        "whip_pan" => {
            let direction = params
                .and_then(|value| value.get("direction"))
                .and_then(Value::as_str)
                .unwrap_or("left_to_right");
            out.translate_x = if direction == "right_to_left" {
                (96.0 * (1.0 - progress)) as f32
            } else {
                (-96.0 * (1.0 - progress)) as f32
            };
        }
        "freeze_zoom" => {
            let hold = effect_param_f64(
                params.and_then(|value| value.get("hold_ms")),
                350.0,
                0.0,
                duration as f64,
            );
            let active = (duration as f64 - hold).max(1.0);
            let active_progress = ((local as f64 - hold).max(0.0) / active).clamp(0.0, 1.0);
            let zoom = effect_param_f64(params.and_then(|value| value.get("zoom")), 1.12, 1.0, 4.0);
            out.scale =
                (1.0 + (zoom - 1.0) * (std::f64::consts::PI * active_progress).sin()) as f32;
        }
        "title_pop" => {
            let from = effect_param_f64(
                params.and_then(|value| value.get("from_scale")),
                0.92,
                0.1,
                3.0,
            );
            let to = effect_param_f64(
                params.and_then(|value| value.get("to_scale")),
                1.0,
                0.1,
                3.0,
            );
            let bounce =
                effect_param_f64(params.and_then(|value| value.get("bounce")), 0.04, 0.0, 1.0);
            let eased = 1.0 - (1.0 - progress).powi(3);
            out.scale = (from
                + (to - from) * eased
                + bounce * (std::f64::consts::PI * progress).sin()) as f32;
        }
        _ => {}
    }
    out
}

fn effect_direction_enabled(value: Option<&Value>) -> bool {
    match value {
        None => true,
        Some(Value::Bool(enabled)) => *enabled,
        Some(Value::String(value)) => !matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "none" | "cut" | "off"
        ),
        Some(_) => true,
    }
}

fn effect_param_f64(value: Option<&Value>, fallback: f64, min: f64, max: f64) -> f64 {
    value
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .unwrap_or(fallback)
        .clamp(min, max)
}

pub fn find_clip(doc: &Value, clip_id: &str) -> Option<(usize, usize)> {
    for (ti, track) in tracks(doc).iter().enumerate() {
        if let Some(clips) = track.get("clips").and_then(Value::as_array) {
            for (ci, clip) in clips.iter().enumerate() {
                if clip.get("id").and_then(Value::as_str) == Some(clip_id) {
                    return Some((ti, ci));
                }
            }
        }
    }
    None
}

fn find_clip_mut<'a>(doc: &'a mut Value, clip_id: &str) -> Option<&'a mut Value> {
    doc.get_mut("tracks")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(|t| t.get_mut("clips").and_then(Value::as_array_mut))
        .flatten()
        .find(|c| c.get("id").and_then(Value::as_str) == Some(clip_id))
}

pub fn clip_value(doc: &Value, clip_id: &str) -> Option<Value> {
    let (ti, ci) = find_clip(doc, clip_id)?;
    tracks(doc).get(ti)?.get("clips")?.get(ci).cloned()
}

pub fn track_kind_of_clip(doc: &Value, clip_id: &str) -> Option<String> {
    let (ti, _) = find_clip(doc, clip_id)?;
    tracks(doc)
        .get(ti)?
        .get("kind")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

pub fn track_index_of_clip(doc: &Value, clip_id: &str) -> Option<usize> {
    find_clip(doc, clip_id).map(|(ti, _)| ti)
}

pub fn set_track_flag(doc: &mut Value, track_id: &str, key: &str, value: bool) -> bool {
    if !matches!(key, "muted" | "locked" | "hidden") {
        return false;
    }
    let Some(track) = doc
        .get_mut("tracks")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .find(|track| track.get("id").and_then(Value::as_str) == Some(track_id))
    else {
        return false;
    };
    if track_flag(track, key) == value {
        return false;
    }
    track[key] = json!(value);
    true
}

fn update_clip(doc: &mut Value, clip_id: &str, f: impl FnOnce(&mut Value) -> bool) -> bool {
    if clip_locked(doc, clip_id) {
        return false;
    }
    let Some(clip) = find_clip_mut(doc, clip_id) else {
        return false;
    };
    f(clip)
}

pub fn set_clip_enabled(doc: &mut Value, clip_id: &str, enabled: bool) -> bool {
    update_clip(doc, clip_id, |clip| {
        if clip_enabled(clip) == enabled {
            return false;
        }
        clip["enabled"] = json!(enabled);
        true
    })
}

pub fn set_clip_speed(doc: &mut Value, clip_id: &str, speed: f64) -> bool {
    let speed = speed.clamp(0.1, 8.0);
    update_clip(doc, clip_id, |clip| {
        if (clip_number(clip, "speed", 1.0) - speed).abs() < 1e-3 {
            return false;
        }
        clip["speed"] = json!((speed * 100.0).round() / 100.0);
        true
    })
}

pub fn set_clip_volume(doc: &mut Value, clip_id: &str, volume: f64) -> bool {
    let volume = volume.clamp(0.0, 2.0);
    update_clip(doc, clip_id, |clip| {
        if (clip_number(clip, "volume", 1.0) - volume).abs() < 1e-3 {
            return false;
        }
        clip["volume"] = json!((volume * 100.0).round() / 100.0);
        true
    })
}

pub fn set_clip_fade_in(doc: &mut Value, clip_id: &str, fade_ms: i64) -> bool {
    update_clip(doc, clip_id, |clip| {
        let value = fade_ms.clamp(0, clip_duration(clip));
        if clip.get("fade_in_ms").and_then(Value::as_i64).unwrap_or(0) == value {
            return false;
        }
        clip["fade_in_ms"] = json!(value);
        true
    })
}

pub fn set_clip_fade_out(doc: &mut Value, clip_id: &str, fade_ms: i64) -> bool {
    update_clip(doc, clip_id, |clip| {
        let value = fade_ms.clamp(0, clip_duration(clip));
        if clip.get("fade_out_ms").and_then(Value::as_i64).unwrap_or(0) == value {
            return false;
        }
        clip["fade_out_ms"] = json!(value);
        true
    })
}

pub fn add_track(doc: &mut Value, kind: &str) -> String {
    normalize(doc);
    let list = doc["tracks"].as_array().cloned().unwrap_or_default();
    let count = list
        .iter()
        .filter(|t| t.get("kind").and_then(Value::as_str) == Some(kind))
        .count();
    let prefix = match kind {
        "audio" => "a",
        "text" => "t",
        _ => "v",
    };
    let mut n = count + 1;
    let id = loop {
        let candidate = format!("{prefix}{n}");
        if !list
            .iter()
            .any(|t| t.get("id").and_then(Value::as_str) == Some(candidate.as_str()))
        {
            break candidate;
        }
        n += 1;
    };
    if let Some(arr) = doc.get_mut("tracks").and_then(Value::as_array_mut) {
        arr.push(json!({ "id": id, "kind": kind, "clips": [] }));
    }
    id
}

fn ensure_track(doc: &mut Value, kind: &str) -> usize {
    normalize(doc);
    let existing = tracks(doc)
        .iter()
        .position(|t| t.get("kind").and_then(Value::as_str) == Some(kind));
    if let Some(idx) = existing {
        return idx;
    }
    let id = add_track(doc, kind);
    tracks(doc)
        .iter()
        .position(|t| t.get("id").and_then(Value::as_str) == Some(id.as_str()))
        .unwrap_or(0)
}

fn overlaps(track: &Value, start: i64, duration: i64, ignore: Option<&str>) -> bool {
    let end = start + duration;
    track
        .get("clips")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|c| {
            if ignore == c.get("id").and_then(Value::as_str) {
                return false;
            }
            let cs = clip_start(c);
            let ce = cs + clip_duration(c);
            start < ce && end > cs
        })
}

fn track_end(track: &Value) -> i64 {
    track
        .get("clips")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|c| clip_start(c) + clip_duration(c))
        .max()
        .unwrap_or(0)
}

pub fn add_asset_clip(
    doc: &mut Value,
    asset_id: &str,
    asset_kind: &str,
    label: &str,
    at_ms: i64,
) -> Result<String, String> {
    if !matches!(asset_kind, "image" | "video" | "audio") {
        return Err("只有图片/视频/音频素材可以加入时间轴".into());
    }
    let track_kind = if asset_kind == "audio" {
        "audio"
    } else {
        "video"
    };
    let ti = ensure_track(doc, track_kind);
    let track = &doc["tracks"][ti];
    let mut start = at_ms.max(0);
    if overlaps(track, start, DEFAULT_CLIP_MS, None) {
        start = track_end(track);
    }
    let id = new_clip_id();
    let clip = json!({
        "id": id,
        "asset_id": asset_id,
        "start_ms": start,
        "duration_ms": DEFAULT_CLIP_MS,
        "label": label,
        "enabled": true,
        "speed": 1.0,
        "volume": 1.0,
        "fade_in_ms": 0,
        "fade_out_ms": 0,
        "source_in_ms": 0,
    });
    doc["tracks"][ti]["clips"]
        .as_array_mut()
        .ok_or_else(|| "轨道 clips 不是数组".to_string())?
        .push(clip);
    Ok(id)
}

pub fn add_text_clip(doc: &mut Value, text: &str, at_ms: i64) -> Result<String, String> {
    let value = text.trim();
    if value.is_empty() {
        return Err("字幕文本不能为空".into());
    }
    if value.chars().count() > 500 {
        return Err("字幕不能超过 500 字".into());
    }
    let ti = ensure_track(doc, "text");
    let track = &doc["tracks"][ti];
    let mut start = at_ms.max(0);
    if overlaps(track, start, DEFAULT_CLIP_MS, None) {
        start = track_end(track);
    }
    let id = new_clip_id();
    let clip = json!({
        "id": id,
        "asset_id": null,
        "start_ms": start,
        "duration_ms": DEFAULT_CLIP_MS,
        "label": value,
        "text": value,
        "enabled": true,
        "speed": 1.0,
        "volume": 1.0,
        "fade_in_ms": 0,
        "fade_out_ms": 0,
        "source_in_ms": 0,
    });
    doc["tracks"][ti]["clips"]
        .as_array_mut()
        .ok_or_else(|| "轨道 clips 不是数组".to_string())?
        .push(clip);
    Ok(id)
}

pub fn remove_clip(doc: &mut Value, clip_id: &str) -> bool {
    let Some((ti, ci)) = find_clip(doc, clip_id) else {
        return false;
    };
    if track_flag(&tracks(doc)[ti], "locked") {
        return false;
    }
    if let Some(clips) = doc["tracks"][ti]["clips"].as_array_mut() {
        clips.remove(ci);
        return true;
    }
    false
}

fn neighbor_bounds(track: &Value, clip_id: &str) -> (Option<i64>, Option<i64>) {
    let Some(clips) = track.get("clips").and_then(Value::as_array) else {
        return (None, None);
    };
    let Some(current) = clips
        .iter()
        .find(|c| c.get("id").and_then(Value::as_str) == Some(clip_id))
    else {
        return (None, None);
    };
    let start = clip_start(current);
    let end = start + clip_duration(current);
    let mut prev_end: Option<i64> = None;
    let mut next_start: Option<i64> = None;
    for c in clips {
        if c.get("id").and_then(Value::as_str) == Some(clip_id) {
            continue;
        }
        let s = clip_start(c);
        let e = s + clip_duration(c);
        if e <= start {
            prev_end = Some(prev_end.map_or(e, |v: i64| v.max(e)));
        }
        if s >= end {
            next_start = Some(next_start.map_or(s, |v: i64| v.min(s)));
        }
    }
    (prev_end, next_start)
}

fn nearest_gap_start(track: &Value, ignore: Option<&str>, duration: i64, desired: i64) -> i64 {
    let duration = duration.max(MIN_CLIP_MS);
    let limit = MAX_CLIP_MS.max(duration);
    let desired = desired.clamp(0, limit - duration);
    let mut occupied: Vec<(i64, i64)> = track
        .get("clips")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|clip| ignore != clip.get("id").and_then(Value::as_str))
        .map(|clip| {
            let start = clip_start(clip).clamp(0, limit);
            let end = (start + clip_duration(clip).max(MIN_CLIP_MS)).clamp(start, limit);
            (start, end)
        })
        .collect();
    occupied.sort_by_key(|(start, end)| (*start, *end));

    let mut gaps = Vec::new();
    let mut cursor = 0;
    for (start, end) in occupied {
        if start > cursor {
            gaps.push((cursor, start));
        }
        cursor = cursor.max(end);
    }
    if cursor < limit {
        gaps.push((cursor, limit));
    }

    gaps.into_iter()
        .filter(|(start, end)| end.saturating_sub(*start) >= duration)
        .map(|(start, end)| {
            let latest = end - duration;
            desired.clamp(start, latest)
        })
        .min_by_key(|candidate| candidate.abs_diff(desired))
        .unwrap_or(0)
}

/// 轨道内最靠近目标时间的可用空位；不要求落在原片段前后邻接区间内。
fn nearest_gap_start_for_clip(
    track: &Value,
    clip_id: &str,
    duration: i64,
    desired_start: i64,
) -> i64 {
    nearest_gap_start(track, Some(clip_id), duration, desired_start)
}

/// 拖动移动片段：按目标时间寻找最近空位，允许越过已有片段落到后方。
pub fn move_clip(doc: &mut Value, clip_id: &str, desired_start: i64) -> bool {
    let Some((ti, ci)) = find_clip(doc, clip_id) else {
        return false;
    };
    let track = &doc["tracks"][ti];
    if track_flag(track, "locked") {
        return false;
    }
    let clip = &track["clips"][ci];
    let duration = clip_duration(clip);
    let current = clip_start(clip);
    let target = nearest_gap_start_for_clip(track, clip_id, duration, desired_start);
    if target == current {
        return false;
    }
    if let Some(c) = find_clip_mut(doc, clip_id) {
        c["start_ms"] = json!(target);
        true
    } else {
        false
    }
}

pub fn trim_left(doc: &mut Value, clip_id: &str, desired_start: i64) -> bool {
    let Some((ti, ci)) = find_clip(doc, clip_id) else {
        return false;
    };
    let track = &doc["tracks"][ti];
    if track_flag(track, "locked") {
        return false;
    }
    let clip = &track["clips"][ci];
    let start = clip_start(clip);
    let end = start + clip_duration(clip);
    let speed = clip_number(clip, "speed", 1.0);
    let source_in = clip
        .get("source_in_ms")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let (prev, _) = neighbor_bounds(track, clip_id);
    let min_start = prev.unwrap_or(0);
    let max_start = end - MIN_CLIP_MS;
    let target = desired_start.max(min_start).min(max_start).max(0);
    if target == start {
        return false;
    }
    if let Some(c) = find_clip_mut(doc, clip_id) {
        let new_duration = end - target;
        c["start_ms"] = json!(target);
        c["duration_ms"] = json!(new_duration);
        let new_in = (source_in as f64 + (target - start) as f64 * speed).round() as i64;
        c["source_in_ms"] = json!(new_in.max(0));
        clamp_clip_timing(c);
        true
    } else {
        false
    }
}

pub fn trim_right(doc: &mut Value, clip_id: &str, desired_duration: i64) -> bool {
    let Some((ti, ci)) = find_clip(doc, clip_id) else {
        return false;
    };
    let track = &doc["tracks"][ti];
    if track_flag(track, "locked") {
        return false;
    }
    let clip = &track["clips"][ci];
    let start = clip_start(clip);
    let duration = clip_duration(clip);
    let (_, next) = neighbor_bounds(track, clip_id);
    let max_duration = next
        .map(|n| n - start)
        .unwrap_or(MAX_CLIP_MS)
        .max(MIN_CLIP_MS);
    let target = desired_duration.max(MIN_CLIP_MS).min(max_duration);
    if target == duration {
        return false;
    }
    if let Some(c) = find_clip_mut(doc, clip_id) {
        c["duration_ms"] = json!(target);
        clamp_clip_timing(c);
        true
    } else {
        false
    }
}

/// 在 `at_ms` 处把片段一分为二；播放头必须离两端至少 100ms。返回新右侧片段 id。
pub fn split_clip(doc: &mut Value, clip_id: &str, at_ms: i64) -> Option<String> {
    let (ti, ci) = find_clip(doc, clip_id)?;
    if track_flag(tracks(doc).get(ti)?, "locked") {
        return None;
    }
    let clip = doc["tracks"][ti]["clips"][ci].clone();
    let start = clip_start(&clip);
    let end = start + clip_duration(&clip);
    let speed = clip_number(&clip, "speed", 1.0);
    let source_in = clip
        .get("source_in_ms")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if at_ms <= start + MIN_CLIP_MS || at_ms >= end - MIN_CLIP_MS {
        return None;
    }
    let right_id = new_clip_id();
    let mut left = clip.clone();
    let left_duration = at_ms - start;
    let right_duration = end - at_ms;
    left["duration_ms"] = json!(left_duration);
    clamp_clip_timing(&mut left);
    let mut right = clip;
    right["id"] = json!(right_id);
    right["start_ms"] = json!(at_ms);
    right["duration_ms"] = json!(right_duration);
    let right_in = (source_in as f64 + left_duration as f64 * speed).round() as i64;
    right["source_in_ms"] = json!(right_in.max(0));
    right["fade_in_ms"] = json!(0);
    clamp_clip_timing(&mut right);
    if let Some(obj) = right.as_object_mut() {
        obj.remove("transition");
        obj.remove("effect");
    }
    if let Some(clips) = doc["tracks"][ti]["clips"].as_array_mut() {
        clips[ci] = left;
        clips.insert(ci + 1, right);
    }
    Some(right_id)
}

pub fn set_text(doc: &mut Value, clip_id: &str, text: &str) -> bool {
    if text.chars().count() > 500 {
        return false;
    }
    if clip_locked(doc, clip_id) {
        return false;
    }
    let Some(c) = find_clip_mut(doc, clip_id) else {
        return false;
    };
    c["text"] = json!(text);
    if c.get("label").is_none()
        || c.get("kind").is_none()
        || c.get("asset_id").is_none_or(Value::is_null)
    {
        c["label"] = json!(text);
    }
    true
}

pub fn set_transition(doc: &mut Value, clip_id: &str, kind: &str) -> bool {
    if clip_locked(doc, clip_id) {
        return false;
    }
    let Some(c) = find_clip_mut(doc, clip_id) else {
        return false;
    };
    let duration = clip_duration(c);
    match kind {
        "cut" => {
            if let Some(obj) = c.as_object_mut() {
                obj.remove("transition");
            }
        }
        "fade" | "dissolve" => {
            c["transition"] = json!({
                "kind": kind,
                "duration_ms": 300.min(duration),
            });
        }
        _ => return false,
    }
    true
}

pub fn cycle_transition(doc: &mut Value, clip_id: &str) -> Option<String> {
    let current = clip_value(doc, clip_id)?
        .get("transition")
        .and_then(|t| t.get("kind"))
        .and_then(Value::as_str)
        .unwrap_or("cut")
        .to_string();
    let next = match current.as_str() {
        "cut" => "fade",
        "fade" => "dissolve",
        _ => "cut",
    };
    set_transition(doc, clip_id, next).then(|| next.to_string())
}

pub fn set_effect(doc: &mut Value, clip_id: &str, kind: &str) -> bool {
    set_effect_with_template(doc, clip_id, kind, None, &json!({}))
}

pub fn set_effect_with_template(
    doc: &mut Value,
    clip_id: &str,
    kind: &str,
    template_id: Option<&str>,
    params: &Value,
) -> bool {
    if clip_locked(doc, clip_id) {
        return false;
    }
    let Some(clip) = find_clip_mut(doc, clip_id) else {
        return false;
    };
    let duration = clip_duration(clip);
    match kind {
        "none" => {
            if let Some(object) = clip.as_object_mut() {
                object.remove("effect");
            }
        }
        "fade" | "whip_pan" | "freeze_zoom" | "title_pop" => {
            let effect_ms = params
                .get("duration_ms")
                .and_then(Value::as_u64)
                .unwrap_or(match kind {
                    "whip_pan" => 220,
                    "freeze_zoom" => 900,
                    "title_pop" => 260,
                    _ => 400,
                })
                .clamp(1, duration.max(1) as u64);
            let mut effect = json!({
                "kind": kind,
                "duration_ms": effect_ms,
            });
            if let Some(template_id) = template_id.map(str::trim).filter(|id| !id.is_empty()) {
                effect["template_id"] = json!(template_id);
            }
            if params.as_object().is_some_and(|object| !object.is_empty()) {
                effect["params"] = params.clone();
            }
            clip["effect"] = effect;
        }
        _ => return false,
    }
    true
}

pub fn cycle_effect(doc: &mut Value, clip_id: &str) -> Option<String> {
    let current = clip_value(doc, clip_id)?
        .get("effect")
        .and_then(|effect| effect.get("kind"))
        .and_then(Value::as_str)
        .unwrap_or("none")
        .to_string();
    let next = match current.as_str() {
        "none" => "fade",
        "fade" => "whip_pan",
        "whip_pan" => "freeze_zoom",
        "freeze_zoom" => "title_pop",
        _ => "none",
    };
    set_effect(doc, clip_id, next).then(|| next.to_string())
}

/// 复制片段到剪贴板（带轨道类型，粘贴时只放进同类轨道）。
pub fn copy_clip(doc: &Value, clip_id: &str) -> Option<(String, Value)> {
    let kind = track_kind_of_clip(doc, clip_id)?;
    let clip = clip_value(doc, clip_id)?;
    Some((kind, clip))
}

fn track_kind(track: &Value) -> &str {
    track.get("kind").and_then(Value::as_str).unwrap_or("video")
}

pub fn paste_clip(
    doc: &mut Value,
    kind: &str,
    clip: &Value,
    at_ms: i64,
    track_id: Option<&str>,
) -> Result<String, String> {
    normalize(doc);
    let ti = if let Some(track_id) = track_id {
        let idx = tracks(doc)
            .iter()
            .position(|track| track.get("id").and_then(Value::as_str) == Some(track_id))
            .ok_or_else(|| "目标轨道不存在".to_string())?;
        if track_kind(&tracks(doc)[idx]) != kind {
            return Err("片段类型与目标轨道不匹配".into());
        }
        if track_flag(&tracks(doc)[idx], "locked") {
            return Err("目标轨道已锁定".into());
        }
        idx
    } else {
        match tracks(doc)
            .iter()
            .position(|track| track_kind(track) == kind && !track_flag(track, "locked"))
        {
            Some(idx) => idx,
            None => {
                let id = add_track(doc, kind);
                tracks(doc)
                    .iter()
                    .position(|track| track.get("id").and_then(Value::as_str) == Some(id.as_str()))
                    .unwrap_or(0)
            }
        }
    };
    let duration = clip_duration(clip).max(MIN_CLIP_MS);
    let mut start = at_ms.max(0);
    if overlaps(&tracks(doc)[ti], start, duration, None) {
        start = track_end(&tracks(doc)[ti]);
    }
    let id = new_clip_id();
    let mut pasted = clip.clone();
    pasted["id"] = json!(id);
    pasted["start_ms"] = json!(start);
    pasted["duration_ms"] = json!(duration);
    doc["tracks"][ti]["clips"]
        .as_array_mut()
        .ok_or_else(|| "轨道 clips 不是数组".to_string())?
        .push(pasted);
    Ok(id)
}

pub fn duplicate_clip(doc: &mut Value, clip_id: &str) -> Result<String, String> {
    let (ti, ci) = find_clip(doc, clip_id).ok_or_else(|| "片段不存在".to_string())?;
    if track_flag(&tracks(doc)[ti], "locked") {
        return Err("轨道已锁定".into());
    }
    let original = tracks(doc)[ti]["clips"][ci].clone();
    let duration = clip_duration(&original).max(MIN_CLIP_MS);
    let mut start = clip_start(&original) + duration;
    if overlaps(&tracks(doc)[ti], start, duration, None) {
        start = track_end(&tracks(doc)[ti]);
    }
    let id = new_clip_id();
    let mut copy = original;
    copy["id"] = json!(id);
    copy["start_ms"] = json!(start);
    doc["tracks"][ti]["clips"]
        .as_array_mut()
        .ok_or_else(|| "轨道 clips 不是数组".to_string())?
        .push(copy);
    Ok(id)
}

/// 波纹删除：移除片段并把同轨后续片段左移，补齐空档。
pub fn ripple_delete(doc: &mut Value, clip_id: &str) -> bool {
    let Some((ti, ci)) = find_clip(doc, clip_id) else {
        return false;
    };
    if track_flag(&tracks(doc)[ti], "locked") {
        return false;
    }
    let clip = &tracks(doc)[ti]["clips"][ci];
    let end = clip_start(clip) + clip_duration(clip);
    let duration = clip_duration(clip);
    let Some(clips) = doc["tracks"][ti]["clips"].as_array_mut() else {
        return false;
    };
    clips.remove(ci);
    for clip in clips.iter_mut() {
        let start = clip_start(clip);
        if start >= end {
            clip["start_ms"] = json!((start - duration).max(0));
        }
    }
    true
}

/// 跨轨移动：在目标轨道寻找离释放位置最近的可用空位。
pub fn move_clip_to_track(
    doc: &mut Value,
    clip_id: &str,
    target_track: usize,
    desired_start: i64,
) -> bool {
    let Some((ti, ci)) = find_clip(doc, clip_id) else {
        return false;
    };
    if track_flag(&tracks(doc)[ti], "locked")
        || target_track >= tracks(doc).len()
        || track_flag(&tracks(doc)[target_track], "locked")
        || track_kind(&tracks(doc)[ti]) != track_kind(&tracks(doc)[target_track])
    {
        return false;
    }
    if ti == target_track {
        return move_clip(doc, clip_id, desired_start);
    }
    let mut clip = tracks(doc)[ti]["clips"][ci].clone();
    let duration = clip_duration(&clip);
    let start = nearest_gap_start(&tracks(doc)[target_track], None, duration, desired_start);
    clip["start_ms"] = json!(start);
    if let Some(clips) = doc["tracks"][ti]["clips"].as_array_mut() {
        clips.remove(ci);
    }
    if let Some(clips) = doc["tracks"][target_track]["clips"].as_array_mut() {
        clips.push(clip);
        clips.sort_by_key(clip_start);
    }
    true
}

/// 按垂直拖动距离找最近的同类型未锁定轨道；超出容差返回 `None`，松开时应移除片段。
pub fn nearest_track_for_vertical_delta(
    doc: &Value,
    source_track: usize,
    delta_y: f32,
    row_pitch: f32,
    tolerance: f32,
) -> Option<usize> {
    let source = tracks(doc).get(source_track)?;
    let kind = track_kind(source);
    tracks(doc)
        .iter()
        .enumerate()
        .filter(|(_, track)| track_kind(track) == kind && !track_flag(track, "locked"))
        .map(|(index, _)| {
            let expected = (index as i32 - source_track as i32) as f32 * row_pitch;
            (index, (delta_y - expected).abs())
        })
        .filter(|(_, distance)| *distance <= tolerance)
        .min_by(|left, right| {
            left.1
                .total_cmp(&right.1)
                .then_with(|| left.0.cmp(&right.0))
        })
        .map(|(index, _)| index)
}

/// 吸附候选时间点：0、播放头以及其它片段的首尾。
pub fn snap_candidates(doc: &Value, ignore_clip: Option<&str>, extra: &[i64]) -> Vec<i64> {
    let mut out = vec![0];
    out.extend_from_slice(extra);
    for track in tracks(doc) {
        for clip in track
            .get("clips")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if ignore_clip == clip.get("id").and_then(Value::as_str) {
                continue;
            }
            let start = clip_start(clip);
            out.push(start);
            out.push(start + clip_duration(clip));
        }
    }
    out
}

pub fn snap_time(target: i64, candidates: &[i64], threshold: i64) -> i64 {
    candidates
        .iter()
        .copied()
        .filter(|candidate| (candidate - target).abs() <= threshold)
        .min_by_key(|candidate| (candidate - target).abs())
        .unwrap_or(target)
}

/// 在播放头切分所有未锁定轨道上跨过该时间点的片段。
pub fn split_all(doc: &mut Value, at_ms: i64) -> usize {
    let mut ids: Vec<String> = Vec::new();
    for track in tracks(doc) {
        if track_flag(track, "locked") {
            continue;
        }
        for clip in track
            .get("clips")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let start = clip_start(clip);
            let end = start + clip_duration(clip);
            if at_ms > start + MIN_CLIP_MS
                && at_ms < end - MIN_CLIP_MS
                && let Some(id) = clip.get("id").and_then(Value::as_str)
            {
                ids.push(id.to_string());
            }
        }
    }
    let mut count = 0;
    for id in ids {
        if split_clip(doc, &id, at_ms).is_some() {
            count += 1;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_doc() -> Value {
        json!({
            "fps": 30, "width": 1920, "height": 1080,
            "tracks": [
                { "id": "v1", "kind": "video", "clips": [
                    { "id": "c1", "asset_id": "a1", "start_ms": 0, "duration_ms": 3000, "label": "one" }
                ]},
                { "id": "v2", "kind": "video", "clips": [] }
            ]
        })
    }

    #[test]
    fn add_move_trim_split_remove_keep_valid() {
        let mut doc = sample_doc();
        let c2 = add_asset_clip(&mut doc, "a2", "video", "two", 1000).unwrap();
        let clip2 = clip_value(&doc, &c2).unwrap();
        assert_eq!(clip_start(&clip2), 3000, "overlap pushed to lane end");
        assert!(move_clip(&mut doc, &c2, 4000));
        assert_eq!(clip_start(&clip_value(&doc, &c2).unwrap()), 4000);
        assert!(trim_right(&mut doc, &c2, 2000));
        assert_eq!(clip_duration(&clip_value(&doc, &c2).unwrap()), 2000);
        assert!(trim_left(&mut doc, &c2, 4200));
        let c3 = split_clip(&mut doc, &c2, 5200).unwrap();
        assert_eq!(clip_start(&clip_value(&doc, &c3).unwrap()), 5200);
        assert_eq!(clip_count(&doc), 3);
        assert!(remove_clip(&mut doc, &c3));
        assert_eq!(clip_count(&doc), 2);
        let text_id = add_text_clip(&mut doc, "字幕", 0).unwrap();
        assert_eq!(track_kind_of_clip(&doc, &text_id).as_deref(), Some("text"));
        assert!(set_text(&mut doc, &text_id, "新字幕"));
    }

    #[test]
    fn track_flags_lock_and_clip_properties_work() {
        let mut doc = sample_doc();
        assert!(set_track_flag(&mut doc, "v1", "muted", true));
        assert!(!set_track_flag(&mut doc, "v1", "muted", true));
        assert!(set_track_flag(&mut doc, "v1", "locked", true));
        assert!(!move_clip(&mut doc, "c1", 1000));
        assert!(!remove_clip(&mut doc, "c1"));
        assert!(split_clip(&mut doc, "c1", 1000).is_none());
        assert!(!set_clip_speed(&mut doc, "c1", 2.0));
        assert!(set_track_flag(&mut doc, "v1", "locked", false));
        assert!(set_clip_speed(&mut doc, "c1", 2.0));
        assert_eq!(
            clip_number(&clip_value(&doc, "c1").unwrap(), "speed", 1.0),
            2.0
        );
        assert!(set_clip_volume(&mut doc, "c1", 5.0));
        assert_eq!(
            clip_number(&clip_value(&doc, "c1").unwrap(), "volume", 1.0),
            2.0
        );
        assert!(set_clip_fade_in(&mut doc, "c1", 99_999));
        assert_eq!(clip_value(&doc, "c1").unwrap()["fade_in_ms"], json!(3000));
        assert!(set_clip_fade_out(&mut doc, "c1", 500));
        assert!(set_clip_enabled(&mut doc, "c1", false));
        assert!(!clip_enabled(&clip_value(&doc, "c1").unwrap()));
    }

    #[test]
    fn split_tracks_source_in_and_all_tracks() {
        let mut doc = sample_doc();
        doc["tracks"][1]["clips"] = json!([
            { "id": "c2", "asset_id": "a2", "start_ms": 0, "duration_ms": 3000, "label": "two" }
        ]);
        assert!(set_clip_speed(&mut doc, "c1", 2.0));
        assert!(set_clip_fade_out(&mut doc, "c1", 500));
        let right = split_clip(&mut doc, "c1", 1000).unwrap();
        let right_clip = clip_value(&doc, &right).unwrap();
        assert_eq!(right_clip["source_in_ms"], json!(2000));
        assert_eq!(right_clip["fade_in_ms"], json!(0));
        assert_eq!(clip_value(&doc, "c1").unwrap()["fade_out_ms"], json!(500));
        assert_eq!(split_all(&mut doc, 1200), 2);
        assert_eq!(clip_count(&doc), 5);
    }

    #[test]
    fn copy_paste_duplicate_ripple_and_cross_track_move() {
        let mut doc = sample_doc();
        let c2 = add_asset_clip(&mut doc, "a2", "video", "two", 3000).unwrap();
        let (kind, clip) = copy_clip(&doc, &c2).unwrap();
        assert_eq!(kind, "video");
        let pasted = paste_clip(&mut doc, &kind, &clip, 0, None).unwrap();
        assert_eq!(clip_start(&clip_value(&doc, &pasted).unwrap()), 6000);
        let pasted2 = paste_clip(&mut doc, &kind, &clip, 0, Some("v2")).unwrap();
        assert_eq!(clip_start(&clip_value(&doc, &pasted2).unwrap()), 0);
        let dup = duplicate_clip(&mut doc, &c2).unwrap();
        assert_eq!(clip_start(&clip_value(&doc, &dup).unwrap()), 9000);
        assert!(ripple_delete(&mut doc, "c1"));
        assert_eq!(clip_start(&clip_value(&doc, &c2).unwrap()), 0);
        assert_eq!(clip_start(&clip_value(&doc, &pasted).unwrap()), 3000);
        assert!(move_clip_to_track(&mut doc, &c2, 1, 0));
        let (ti, _) = find_clip(&doc, &c2).unwrap();
        assert_eq!(ti, 1);
        assert_eq!(clip_start(&clip_value(&doc, &c2).unwrap()), 3000);
    }

    #[test]
    fn move_clip_can_cross_neighbors_and_choose_the_nearest_gap() {
        let mut doc = sample_doc();
        let c2 = add_asset_clip(&mut doc, "a2", "video", "two", 3000).unwrap();
        assert_eq!(clip_start(&clip_value(&doc, &c2).unwrap()), 3000);

        assert!(move_clip(&mut doc, "c1", 4000));
        assert_eq!(
            clip_start(&clip_value(&doc, "c1").unwrap()),
            6000,
            "the gap after c2 is closer than the gap before it"
        );

        assert!(move_clip(&mut doc, "c1", 0));
        assert_eq!(
            clip_start(&clip_value(&doc, "c1").unwrap()),
            0,
            "the now-empty leading gap is an exact fit"
        );
    }

    #[test]
    fn nearest_track_uses_vertical_distance_and_ignores_other_track_kinds() {
        let doc = json!({
            "tracks": [
                { "id": "v1", "kind": "video", "clips": [] },
                { "id": "a1", "kind": "audio", "clips": [] },
                { "id": "v2", "kind": "video", "clips": [] }
            ]
        });
        assert_eq!(
            nearest_track_for_vertical_delta(&doc, 0, 40.0, 65.0, 44.0),
            Some(0)
        );
        assert_eq!(
            nearest_track_for_vertical_delta(&doc, 0, 90.0, 65.0, 44.0),
            Some(2)
        );
        assert_eq!(
            nearest_track_for_vertical_delta(&doc, 0, 190.0, 65.0, 44.0),
            None
        );
    }

    #[test]
    fn snap_time_uses_nearest_candidate_within_threshold() {
        let doc = sample_doc();
        let candidates = snap_candidates(&doc, Some("c1"), &[1500]);
        assert_eq!(snap_time(1450, &candidates, 120), 1500);
        assert_eq!(snap_time(0, &candidates, 120), 0);
        assert_eq!(snap_time(700, &candidates, 120), 700);
    }

    #[test]
    fn visual_clip_lookup_respects_time_track_visibility_and_speed() {
        let mut doc = sample_doc();
        doc["tracks"][0]["clips"][0]["source_in_ms"] = json!(500);
        doc["tracks"][0]["clips"][0]["speed"] = json!(2.0);
        doc["tracks"][1]["clips"] = json!([
            { "id": "overlay", "asset_id": "a2", "start_ms": 1000, "duration_ms": 1000, "source_in_ms": 200 }
        ]);
        let main = visual_clip_at(&doc, 1250).unwrap();
        assert_eq!(main.clip_id, "overlay");
        assert_eq!(main.asset_id, "a2");
        assert_eq!(main.source_ms, 450);

        let main_visible = visual_clip_at(&doc, 500).unwrap();
        assert_eq!(main_visible.clip_id, "c1");
        assert_eq!(main_visible.asset_id, "a1");
        assert_eq!(main_visible.source_ms, 1500);
        assert!(visual_clip_at(&doc, 4000).is_none());

        set_track_flag(&mut doc, "v2", "hidden", true);
        assert_eq!(visual_clip_at(&doc, 1250).unwrap().clip_id, "c1");
        assert_eq!(
            visual_clip_for_id(&doc, "overlay", 1250).unwrap().asset_id,
            "a2"
        );
        set_track_flag(&mut doc, "v2", "hidden", false);
        set_clip_enabled(&mut doc, "overlay", false);
        assert_eq!(visual_clip_at(&doc, 1250).unwrap().clip_id, "c1");
    }

    #[test]
    fn programmatic_effect_frames_follow_the_playhead() {
        let mut doc = sample_doc();
        doc["tracks"][0]["clips"][0]["effect"] = json!({
            "kind": "title_pop",
            "duration_ms": 1000
        });
        let start = clip_effect_at(&doc, "c1", 0);
        let middle = clip_effect_at(&doc, "c1", 500);
        let end = clip_effect_at(&doc, "c1", 1000);
        assert!(start.scale < 1.0);
        assert!(middle.scale > 1.0);
        assert!((end.scale - 1.0).abs() < 0.001);

        doc["tracks"][0]["clips"][0]["effect"] = json!({
            "kind": "fade",
            "duration_ms": 500
        });
        assert!(clip_effect_at(&doc, "c1", 0).opacity < 0.01);
        assert_eq!(clip_effect_at(&doc, "c1", 750).opacity, 1.0);
        assert!(clip_effect_at(&doc, "c1", 2900).opacity < 0.25);

        doc["tracks"][0]["clips"][0]["effect"] = json!({
            "kind": "fade",
            "duration_ms": 500,
            "params": {"in": "fade", "out": "none"}
        });
        assert!(clip_effect_at(&doc, "c1", 0).opacity < 0.01);
        assert_eq!(clip_effect_at(&doc, "c1", 2900).opacity, 1.0);

        let params = json!({
            "direction": "right_to_left",
            "blur_px": 24,
            "duration_ms": 300
        });
        assert!(set_effect_with_template(
            &mut doc,
            "c1",
            "whip_pan",
            Some("whip-pan"),
            &params
        ));
        let clip = clip_value(&doc, "c1").unwrap();
        assert_eq!(clip["effect"]["template_id"], "whip-pan");
        assert_eq!(clip["effect"]["duration_ms"], 300);
        assert_eq!(clip["effect"]["params"]["blur_px"], 24);
        assert!(clip_effect_at(&doc, "c1", 0).translate_x > 0.0);
    }
}
