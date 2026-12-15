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
    doc.get("tracks").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

pub fn duration_ms(doc: &Value) -> i64 {
    tracks(doc)
        .iter()
        .flat_map(|t| t.get("clips").and_then(Value::as_array).into_iter().flatten())
        .map(|c| clip_start(c) + clip_duration(c))
        .max()
        .unwrap_or(0)
}

pub fn clip_count(doc: &Value) -> usize {
    tracks(doc)
        .iter()
        .map(|t| t.get("clips").and_then(Value::as_array).map(Vec::len).unwrap_or(0))
        .sum()
}

pub fn clip_start(clip: &Value) -> i64 {
    clip.get("start_ms").and_then(Value::as_i64).unwrap_or(0).max(0)
}

pub fn clip_duration(clip: &Value) -> i64 {
    clip.get("duration_ms").and_then(Value::as_i64).unwrap_or(0).max(0)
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
        if !list.iter().any(|t| t.get("id").and_then(Value::as_str) == Some(candidate.as_str())) {
            break candidate;
        }
        n += 1;
    };
    if let Some(arr) = doc.get_mut("tracks").and_then(Value::as_array_mut) {
        arr.push(json!({ "id": id, "kind": kind, "clips": [] }));
    }
    id
}

fn ensure_track<'a>(doc: &'a mut Value, kind: &str) -> usize {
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
    let track_kind = if asset_kind == "audio" { "audio" } else { "video" };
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

/// 拖动移动片段；会限制在轨道内且不与其它片段重叠。返回实际是否移动。
pub fn move_clip(doc: &mut Value, clip_id: &str, desired_start: i64) -> bool {
    let Some((ti, ci)) = find_clip(doc, clip_id) else {
        return false;
    };
    let track = &doc["tracks"][ti];
    let clip = &track["clips"][ci];
    let duration = clip_duration(clip);
    let current = clip_start(clip);
    let (prev, next) = neighbor_bounds(track, clip_id);
    let min_start = prev.unwrap_or(0);
    let max_start = next.map(|n| n - duration).unwrap_or(MAX_CLIP_MS - duration);
    let mut target = desired_start.max(min_start).min(max_start.max(min_start));
    if target < 0 {
        target = 0;
    }
    // 如果因为邻接片段约束无法移动到期望位置（并且与原位置冲突），保持原位。
    if target == current {
        return false;
    }
    if overlaps(track, target, duration, Some(clip_id)) {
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
    let clip = &track["clips"][ci];
    let start = clip_start(clip);
    let end = start + clip_duration(clip);
    let (prev, _) = neighbor_bounds(track, clip_id);
    let min_start = prev.unwrap_or(0);
    let max_start = end - MIN_CLIP_MS;
    let target = desired_start.max(min_start).min(max_start).max(0);
    if target == start {
        return false;
    }
    if let Some(c) = find_clip_mut(doc, clip_id) {
        c["start_ms"] = json!(target);
        c["duration_ms"] = json!(end - target);
        // 转场时长不超过片段时长
        if let Some(tr) = c.get_mut("transition").and_then(Value::as_object_mut) {
            if tr.get("duration_ms").and_then(Value::as_i64).unwrap_or(0) > end - target {
                tr.insert("duration_ms".into(), json!(end - target));
            }
        }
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
        if let Some(tr) = c.get_mut("transition").and_then(Value::as_object_mut) {
            if tr.get("duration_ms").and_then(Value::as_i64).unwrap_or(0) > target {
                tr.insert("duration_ms".into(), json!(target));
            }
        }
        true
    } else {
        false
    }
}

/// 在 `at_ms` 处把片段一分为二；播放头必须离两端至少 100ms。返回新右侧片段 id。
pub fn split_clip(doc: &mut Value, clip_id: &str, at_ms: i64) -> Option<String> {
    let (ti, ci) = find_clip(doc, clip_id)?;
    let clip = doc["tracks"][ti]["clips"][ci].clone();
    let start = clip_start(&clip);
    let end = start + clip_duration(&clip);
    if at_ms <= start + MIN_CLIP_MS || at_ms >= end - MIN_CLIP_MS {
        return None;
    }
    let right_id = new_clip_id();
    let mut left = clip.clone();
    left["duration_ms"] = json!(at_ms - start);
    let mut right = clip;
    right["id"] = json!(right_id);
    right["start_ms"] = json!(at_ms);
    right["duration_ms"] = json!(end - at_ms);
    if let Some(obj) = right.as_object_mut() {
        obj.remove("transition");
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
    let Some(c) = find_clip_mut(doc, clip_id) else {
        return false;
    };
    c["text"] = json!(text);
    if c.get("label").is_none() || c.get("kind").is_none() || c.get("asset_id").is_none() {
        c["label"] = json!(text);
    } else if c.get("asset_id").map(Value::is_null).unwrap_or(false) {
        c["label"] = json!(text);
    }
    true
}

pub fn set_transition(doc: &mut Value, clip_id: &str, kind: &str) -> bool {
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
        assert_eq!(set_text(&mut doc, &text_id, "新字幕"), true);
    }
}
